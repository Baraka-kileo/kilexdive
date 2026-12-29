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

struct Ran {
    out: AgentRunOutcome,
    /// Size of each whole request, and its newest message.
    requests: Vec<(usize, String)>,
    /// The instructions sent with each request.
    system: usize,
}

/// Runs `goal`. `answer` gets the number of the request and its text. `say` is said after that many answers.
async fn run(goal: &str, say: Option<(usize, &str)>, answer: impl Fn(usize, &str) -> Value + Send + 'static) -> Ran {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new((0, Vec::new())));
    let hub = SteeringHub::new();
    let (seen, steer) = (Arc::clone(&requests), hub.clone());
    let say = say.map(|(at, text)| (at, SteerEvent::voice_final(text, text.split_whitespace().count()).in_session(7).in_utterance(2)));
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
            let body = json!({"choices": [{"message": {"content": answer(n, &prompt).to_string()}}]}).to_string();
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
    providers.for_account(cfg.account_id(&cfg.provider)).mark_ready(&cfg.provider, cfg.api(), &cfg.model, cfg.reasoning_effort, 15);
    let mut rx = hub.subscribe();
    let goal = SteerEvent::voice_final(goal, goal.split_whitespace().count()).in_session(7).in_utterance(1);
    let out = tokio::time::timeout(Duration::from_secs(90), harness.run_with_events(goal, cfg, None, None, &mut rx)).await.unwrap().unwrap();
    server.abort();
    let (system, requests) = std::mem::take(&mut *requests.lock());
    Ran { out, requests, system }
}

#[tokio::test(flavor = "multi_thread")]
async fn size_of_a_job_with_five_parts() {
    let (ferry, hotel, bus) = (page("ferry.txt", "Ferry 07:00 $35\nFerry 09:30 $50"), page("hotel.txt", "Palm $95\nReef $72"), page("bus.txt", "Bus 05:40 $4"));
    let ran = run("Plan my trip: a ferry to Zanzibar, a hotel under $80, a bus to the port, a calendar line and a note for Ana", None, move |n, _| match n {
        0 => json!({"todo": ["Find a ferry", "Find a hotel under $80", "Find a bus", "Copy a calendar line", "Copy a note for Ana"], "steps": [read(&ferry)]}),
        1 => json!({"finished": [1], "steps": [read(&hotel)]}),
        2 => json!({"finished": [2], "steps": [read(&bus)]}),
        3 => json!({"finished": [3], "steps": [copy("Ferry 07:00")]}),
        4 => json!({"finished": [4], "steps": [copy("Dear Ana")]}),
        _ => json!({"finished": [5], "done": "Ferry 07:00 for $35, hotel Reef for $72, bus 05:40 for $4. The notes are ready."}),
    }).await;
    let sizes: Vec<_> = ran.requests.iter().map(|(all, new)| (*all, new.len())).collect();
    panic!("BEFORE instructions {} | (whole request, newest message) {sizes:?} | {} | {}", ran.system, ran.out.summary, ran.requests.last().unwrap().1);
}
