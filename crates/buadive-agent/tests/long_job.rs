//! Whole jobs with several parts, against an AI that follows a script. Files stand in for web pages.
#![cfg(windows)]
use buadive_agent::{AgentHarness, AgentRunOutcome, ToolExecutor};
use buadive_core::{AppConfig, ProviderKind, SteerEvent, SteeringHub, TraceStore};
use buadive_cursor::AppCatalog;
use buadive_providers::ProviderEngine;
use buadive_uia::UiaEngine;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

fn uia() -> UiaEngine {
    static UIA: OnceLock<UiaEngine> = OnceLock::new();
    UIA.get_or_init(|| UiaEngine::start().unwrap()).clone()
}

/// A page with these lines, and much that nobody asked about.
fn page(name: &str, lines: &str) -> String {
    let dir = std::env::temp_dir().join(format!("buadive-long-job-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, format!("{lines}\n{}", "Plain words about luggage, weather and opening times. ".repeat(24))).unwrap();
    path.to_string_lossy().into_owned()
}

fn read(path: &str) -> Value {
    json!({"tool": "read_file", "args": {"path": path}})
}

fn copy(text: &str) -> Value {
    json!({"tool": "clipboard_write", "args": {"text": text}})
}

const AFTER_DONE: usize = usize::MAX;

struct Ran {
    out: AgentRunOutcome,
    /// Size of each whole request, and its newest message.
    requests: Vec<(usize, String)>,
    /// The instructions sent with each request.
    system: usize,
}

/// Runs `goal`. `answer` gets the number of the request and its text. `say` is
/// said while that request is answered, or, with `AFTER_DONE`, a moment after the first "done".
async fn run(goal: &str, say: Option<(usize, &str)>, answer: impl Fn(usize, &str) -> Value + Send + 'static) -> Ran {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new((0, Vec::new())));
    let hub = SteeringHub::new();
    let (seen, steer) = (Arc::clone(&requests), hub.clone());
    let mut say = say.map(|(at, text)| (at, SteerEvent::voice_final(text, text.split_whitespace().count()).in_session(7).in_utterance(2)));
    let server = tokio::spawn(async move {
        for n in 0.. {
            let mut stream = BufReader::new(listener.accept().await.unwrap().0);
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if stream.read_line(&mut line).await.unwrap() == 0 || line.trim().is_empty() { break; }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") { length = v.trim().parse().unwrap(); }
            }
            let mut body = vec![0; length];
            stream.read_exact(&mut body).await.unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            let messages = body["messages"].as_array().unwrap();
            let text = |m: &Value| m["content"].as_str().or_else(|| m["content"][0]["text"].as_str()).unwrap_or("").to_string();
            let prompt = text(messages.last().unwrap());
            {
                let mut seen = seen.lock();
                seen.0 = text(&messages[0]).len();
                seen.1.push((length, prompt.clone()));
            }
            if let Some((_, words)) = say.as_ref().filter(|(at, _)| *at == n) {
                steer.send(words.clone());
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            let answer = answer(n, &prompt);
            if answer["done"].is_string() && answer["need"].is_null() && say.as_ref().is_some_and(|(at, _)| *at == AFTER_DONE) {
                let (steer, words) = (steer.clone(), say.take().unwrap().1);
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    steer.send(words);
                });
            }
            let body = json!({"choices": [{"message": {"content": answer.to_string()}}]}).to_string();
            let _ = stream.get_mut().write_all(format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}", body.len()
            ).as_bytes()).await;
        }
    });
    let providers = ProviderEngine::new();
    let harness = AgentHarness::new(providers.clone(), ToolExecutor::new(uia(), None, AppCatalog::new_indexed()), TraceStore::new(), hub.clone());
    let mut cfg = AppConfig::default();
    cfg.provider = ProviderKind::OpenAiByok;
    cfg.model = "long-job".into();
    cfg.byok.openai_base_url = format!("http://{addr}");
    cfg.byok.openai_api_key = "test-key".into();
    cfg.animate_cursor = false;
    cfg.network_health_monitoring = false;
    providers.for_account(cfg.account_id(&cfg.provider)).mark_ready(&cfg.provider, cfg.api(), &cfg.model, cfg.reasoning_effort, cfg.codex_fast_enabled(), 15);
    let mut rx = hub.subscribe();
    let goal = SteerEvent::voice_final(goal, goal.split_whitespace().count()).in_session(7).in_utterance(1);
    let out = tokio::time::timeout(Duration::from_secs(90), harness.run_with_events(goal, cfg, None, None, &mut rx)).await.unwrap().unwrap();
    server.abort();
    let (system, requests) = std::mem::take(&mut *requests.lock());
    Ran { out, requests, system }
}

/// The parts that the request calls open: "[LEFT]: 2. Find a hotel; 3. Find a bus".
fn left(prompt: &str) -> Vec<(usize, String)> {
    let Some(line) = prompt.lines().find_map(|l| l.strip_prefix("[LEFT]: ")) else { return vec![] };
    line.split("; ").filter_map(|part| part.split_once(". ")).filter_map(|(n, text)| Some((n.trim().parse().ok()?, text.to_string()))).collect()
}

const TRIP: &str = "Plan my trip: a ferry to Zanzibar, a hotel under $80, a bus to the port, a calendar line and a note for Ana";

#[tokio::test(flavor = "multi_thread")]
async fn a_change_halfway_and_a_false_done_do_not_start_the_job_again() {
    let pages = [("back", page("back.txt", "Back on Sunday 16:00 $35")), ("ferry", page("ferry.txt", "Ferry 07:00 $35\nFerry 09:30 $50")),
        ("hotel", page("hotel.txt", "Palm $95\nReef $72")), ("bus", page("bus.txt", "Bus 05:40 $4"))];
    let facts = [("back", "Back on Sunday", "Sunday 16:00, $35"), ("ferry", "Ferry 07:00", "07:00, $35"), ("hotel", "Palm $95", "Palm, $95"), ("bus", "Bus 05:40", "05:40, $4")];
    let ran = run(TRIP, Some((3, "And I come back on Sunday")), move |n, prompt| {
        if n == 0 {
            return json!({"todo": ["Find a ferry", "Find a hotel under $80", "Find a bus", "Copy a calendar line", "Copy a note for Ana"], "steps": [read(&pages[1].1)]});
        }
        let mut answer = json!({"finished": []});
        let mut open = left(prompt);
        if prompt.contains("[NEW WORDS]") {
            answer["todo"] = json!(["Find a ferry back on Sunday"]);
            open.push((6, "Find a ferry back on Sunday".into()));
        }
        let mut steps = vec![];
        for (number, text) in open {
            let kind = facts.iter().find(|(kind, ..)| text.contains(kind));
            // A small model takes the first hotel, and the app sends it back.
            let fact = if text.contains("hotel") && prompt.contains("outside \"under $80\"") { Some("Reef, $72") }
                else { kind.filter(|(_, seen, _)| prompt.contains(seen)).map(|(.., fact)| *fact) };
            let copied = text.contains("Copy") && prompt.contains("- clipboard_write");
            if let Some(fact) = fact {
                answer["finished"].as_array_mut().unwrap().push(json!(format!("{number}: {fact}")));
            } else if copied && steps.is_empty() && answer["finished"].as_array().unwrap().is_empty() {
                answer["finished"].as_array_mut().unwrap().push(json!(number));
            } else if steps.is_empty() {
                steps.push(match kind { Some((kind, ..)) => read(&pages.iter().find(|p| p.0 == *kind).unwrap().1), None => copy(&text) });
            }
        }
        if steps.is_empty() { answer["done"] = json!("All parts are done.") } else { answer["steps"] = json!(steps) }
        answer
    }).await;
    let log: Vec<&String> = ran.requests.iter().map(|(_, text)| text).collect();
    let todo = &ran.out.task_record.as_ref().unwrap().todo;
    assert!(ran.out.success && todo.len() == 6 && todo.iter().all(|t| t.done && t.doubt.is_none() && t.failed.is_none()), "{todo:?}\n{log:#?}");
    let end = &ran.out.summary;
    for told in ["07:00, $35", "Reef, $72", "05:40, $4", "Sunday 16:00, $35", "Total: $146.", "Nothing is paid."] {
        assert!(end.contains(told), "{told} is missing: {end}");
    }
    assert!(!end.contains("Palm") && !end.contains("Not "), "{end}");
    // The limit was checked by the app, and nobody looked for the first ferry twice.
    assert!(log.iter().any(|p| p.contains("Find a hotel under $80: outside \"under $80\"")), "{log:#?}");
    assert!(log.iter().filter(|p| p.contains("Ferry 07:00 $35")).count() <= 2, "{log:#?}");
    assert!(log.last().unwrap().contains("[FOUND]: 1. Find a ferry: 07:00, $35 (ferry.txt)"), "{log:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_and_a_loop_do_not_hold_up_the_other_parts() {
    let (bill, missing) = (page("bill.txt", "Bill $12"), std::env::temp_dir().join("no such folder/x.txt").to_string_lossy().into_owned());
    let ran = run("Get my bill, read the old list and copy a note for Ana", Some((AFTER_DONE, "I have signed in")), move |n, prompt| {
        if n == 0 {
            return json!({"todo": ["Get the bill", "Read the old list", "Copy a note for Ana"], "done": "Please sign in to see the bill", "need": "screen"});
        }
        let open = left(prompt);
        match open.first().map(|p| p.1.as_str()) {
            Some("Read the old list") => json!({"steps": [read(&missing)]}),
            Some("Copy a note for Ana") if prompt.contains("- clipboard_write") => json!({"finished": [3], "done": "The note is copied."}),
            Some("Copy a note for Ana") => json!({"steps": [copy("Dear Ana")]}),
            Some("Get the bill") if prompt.contains("Bill $12") => json!({"finished": ["1: $12"], "done": "Here is your bill."}),
            Some("Get the bill") => json!({"steps": [read(&bill)]}),
            _ => json!({"done": "The note is copied."}),
        }
    }).await;
    let log: Vec<&String> = ran.requests.iter().map(|(_, text)| text).collect();
    let todo = &ran.out.task_record.as_ref().unwrap().todo;
    assert!(todo[0].done && todo[2].done && todo[1].failed.is_some(), "{todo:?}\n{log:#?}");
    assert!(log.iter().any(|p| p.contains("Do it another way now")), "{log:#?}");
    assert!(log.len() <= 11, "{} requests: {log:#?}", log.len());
    let end = &ran.out.summary;
    assert!(end.contains("$12") && end.contains("Not done: Read the old list ("), "{end}");
}

/// Before the findings were kept: instructions 13671, whole requests 16386, 18552, 20622, 22694, 23427, 24147.
#[tokio::test(flavor = "multi_thread")]
async fn size_of_a_job_with_five_parts() {
    let (ferry, hotel, bus) = (page("ferry2.txt", "Ferry 07:00 $35\nFerry 09:30 $50"), page("hotel2.txt", "Palm $95\nReef $72"), page("bus2.txt", "Bus 05:40 $4"));
    let ran = run(TRIP, None, move |n, _| match n {
        0 => json!({"todo": ["Find a ferry", "Find a hotel under $80", "Find a bus", "Copy a calendar line", "Copy a note for Ana"], "steps": [read(&ferry)]}),
        1 => json!({"finished": ["1: 07:00, $35"], "steps": [read(&hotel)]}),
        2 => json!({"finished": ["2: Reef, $72"], "steps": [read(&bus)]}),
        3 => json!({"finished": ["3: 05:40, $4"], "steps": [copy("Ferry 07:00")]}),
        4 => json!({"finished": [4], "steps": [copy("Dear Ana")]}),
        _ => json!({"finished": [5], "done": "The notes are ready."}),
    }).await;
    let sizes: Vec<_> = ran.requests.iter().map(|(all, new)| (*all, new.len())).collect();
    // Written past the test runner, so that the numbers are in the log of a run that passes.
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("SIZES instructions {} | {sizes:?} | {}\n", ran.system, ran.out.summary).as_bytes());
    assert_eq!(sizes.len(), 6, "no request more than before: {:#?}", ran.requests);
    assert!(sizes[5].0 < 24147, "{sizes:?}");
    assert_eq!(ran.out.summary, "The notes are ready. Ferry: 07:00, $35. Hotel under $80: Reef, $72. Bus: 05:40, $4. Total: $111. Nothing is paid.");
}
