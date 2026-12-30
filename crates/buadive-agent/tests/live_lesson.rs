//! A whole lesson on a real page with real clicks, while somebody talks in the room. Run by hand on GitHub:
//! it opens a browser and moves the mouse. The AI is a script on this machine.
#![cfg(windows)]
use buadive_agent::{AgentHarness, ToolExecutor};
use buadive_core::{AppConfig, ProviderKind, SteerEvent, SteeringHub, TraceStore};
use buadive_cursor::AppCatalog;
use buadive_providers::ProviderEngine;
use buadive_uia::UiaEngine;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

const PAGE: &str = r#"<!doctype html><title>Lesson page</title><style>button{font-size:28px;margin:30px;display:block}</style>
<h1>Practice</h1><p>One</p><p>Two</p><p>Three</p><button onclick="go('b','A')">Alpha step</button>
<button id=b hidden onclick="go('c','B')">Beta step</button><button id=c hidden onclick="go('','C')">Gamma step</button>
<script>let t='';function go(id,x){t+=x;document.title='Lesson page '+t;if(id)setTimeout(()=>document.getElementById(id).hidden=false,250)}</script>"#;

fn said(n: u64, words: &str) -> SteerEvent {
    SteerEvent::voice_final(words, words.split_whitespace().count()).in_session(1).in_utterance(n)
}

#[derive(Default)]
struct Asked {
    main: Vec<String>,
    ear: Vec<String>,
}

async fn answer(stream: TcpStream, asked: Arc<Mutex<Asked>>) {
    let mut stream = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.unwrap_or(0) == 0 { return; }
        if line.trim().is_empty() { break; }
        if let Some(v) = line.to_lowercase().strip_prefix("content-length: ") { length = v.trim().parse().unwrap(); }
    }
    let mut body = vec![0; length];
    if stream.read_exact(&mut body).await.is_err() { return; }
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let text = |m: &Value| m["content"].as_str().or_else(|| m["content"][0]["text"].as_str()).unwrap_or_default().to_string();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let (first, last) = (messages.first().map(text).unwrap_or_default(), messages.last().map(text).unwrap_or_default());
    let step = |at: &str| json!({"at": at, "say": format!("Click {at}"), "why": "It opens the next one."});
    let lesson = |items: Vec<Value>| json!({"steps": [{"tool": "note", "args": {"mode": "lesson", "items": items}}]}).to_string();
    let content = if messages.is_empty() {
        String::new()
    } else if first.contains("hears everything") {
        asked.lock().ear.push(last.clone());
        if last.contains("brother") { "no" } else { "yes" }.to_string()
    } else {
        let point = json!({"steps": [{"tool": "note", "args": {"items": [{"at": "Alpha step", "say": "Here it is"}]}}, {"tool": "done", "args": {"summary": "I marked it."}}]}).to_string();
        let reply = if last.contains("GOAL: Point at") {
            point
        } else if last.contains("YOUR LESSON STOPPED AT STEP") {
            lesson(vec![step("Gamma step")])
        } else if last.contains("has done all") {
            json!({"done": "You did it."}).to_string()
        } else if last.contains("each me") {
            lesson(vec![step("Alpha step"), step("Beta step"), step("Gamma step")])
        } else {
            json!({"done": "I do not know."}).to_string()
        };
        asked.lock().main.push(last);
        reply
    };
    let body = json!({"choices": [{"message": {"content": content}}], "data": [{"id": "gpt-test"}]}).to_string();
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.get_mut().write_all((head + &body).as_bytes()).await;
}

/// A click as the user makes it, not one of the app.
async fn click(uia: &UiaEngine, name: &str) {
    let snap = uia.snapshot_foreground(90).await.unwrap();
    let (x, y) = snap.find_node(None, Some(name)).unwrap_or_else(|| panic!("{name} is not there")).rect.center();
    unsafe {
        let _ = SetCursorPos(x, y);
        for flag in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
            let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flag, ..Default::default() } } };
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a browser and clicks"]
async fn a_lesson_survives_talk_and_understands_do_that_for_me() {
    let page = std::env::temp_dir().join("buadive-lesson.html");
    std::fs::write(&page, PAGE).unwrap();
    let url = format!("file:///{}", page.to_string_lossy().replace('\\', "/"));
    std::process::Command::new("cmd").args(["/c", "start", "msedge", "--new-window", &format!("--app={url}")]).spawn().unwrap();

    let uia = UiaEngine::start().unwrap();
    let there = |name: &'static str, most: u64| {
        let uia = uia.clone();
        async move {
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(most) {
                if uia.snapshot_foreground(90).await.is_ok_and(|s| s.find_node(None, Some(name)).is_some()) { return true; }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            false
        }
    };
    assert!(there("Alpha step", 40).await, "the page did not open");

    let asked = Arc::new(Mutex::new(Asked::default()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut cfg = AppConfig::default();
    cfg.provider = ProviderKind::OpenAiByok;
    cfg.byok.openai_base_url = format!("http://{}", listener.local_addr().unwrap());
    cfg.byok.openai_api_key = "test".into();
    cfg.animate_cursor = false;
    cfg.voice.speak_answers = false;
    let log = Arc::clone(&asked);
    tokio::spawn(async move { while let Ok((stream, _)) = listener.accept().await { tokio::spawn(answer(stream, Arc::clone(&log))); } });

    let hub = SteeringHub::new();
    let mut rx = hub.subscribe();
    let harness = AgentHarness::new(ProviderEngine::new(), ToolExecutor::new(uia.clone(), None, AppCatalog::new_indexed()), TraceStore::new(), hub.clone());
    let live = Arc::clone(&harness.live_status);
    let shows = |line: &'static str| {
        let live = Arc::clone(&live);
        async move {
            let since = Instant::now();
            while live.read().thinking_text != line {
                assert!(since.elapsed() < Duration::from_secs(15), "waited for {line:?}, shows {:?}", live.read().thinking_text);
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            since.elapsed().as_millis()
        }
    };

    let user = async {
        println!("first mark after {} ms", shows("Your turn, 1 of 3").await);
        tokio::time::sleep(Duration::from_millis(600)).await;
        hub.send(said(2, "My brother came back yesterday."));
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(live.read().thinking_text, "Your turn, 1 of 3", "talk in the room moved the lesson");
        let requests = { let asked = asked.lock(); (asked.main.len(), asked.ear.len()) };
        assert_eq!(requests, (1, 1), "only the small question was asked");
        click(&uia, "Alpha step").await;
        println!("second mark {} ms after the click", shows("Your turn, 2 of 3").await);
        tokio::time::sleep(Duration::from_millis(400)).await;
        hub.send(said(3, "Okay, do that for me."));
        println!("done for them and third mark after {} ms", shows("Your turn, 3 of 3").await);
        assert_eq!(asked.lock().main.len(), 1, "that needs no AI");
        tokio::time::sleep(Duration::from_millis(400)).await;
        hub.send(said(4, "What does this one do?"));
        println!("question answered, lesson goes on after {} ms", shows("Your turn").await);
        tokio::time::sleep(Duration::from_millis(400)).await;
        click(&uia, "Gamma step").await;
    };
    let run = harness.run_with_events(said(1, "Teach me how to finish the practice"), cfg.clone(), None, None, &mut rx);
    let (first, ()) = tokio::time::timeout(Duration::from_secs(80), async { tokio::join!(run, user) }).await.unwrap();
    let first = first.unwrap();
    for (n, prompt) in asked.lock().main.iter().enumerate() {
        println!("--- request {n}: {}", prompt.lines().filter(|l| l.contains("LESSON") || l.contains("just said") || l.contains("GOAL")).collect::<Vec<_>>().join("\n"));
    }
    assert!(first.success, "{}", first.summary);
    let paused = asked.lock().main.iter().find(|p| p.contains("STOPPED AT STEP 3")).cloned().expect("the AI was told where the lesson stands");
    assert!(paused.contains("Gamma step") && paused.contains("What does this one do"));
    assert!(!asked.lock().main.iter().any(|p| p.contains("brother")), "talk in the room never reaches the job");
    assert!(uia.snapshot_foreground(90).await.unwrap().window.title.contains("ABC"), "each step was done once");

    // Later, with nothing running: "that" is what was shown.
    let second = tokio::time::timeout(Duration::from_secs(30), harness.run_with_events(said(5, "Point at the alpha step"), cfg.clone(), None, Some(&first), &mut rx)).await.unwrap().unwrap();
    println!("second job: {}", second.summary);
    assert_eq!(second.summary, "I marked it.");
    let before = asked.lock().main.len();
    let since = Instant::now();
    let third = tokio::time::timeout(Duration::from_secs(30), harness.run_with_events(said(6, "Okay, do that for me"), cfg.clone(), None, Some(&second), &mut rx)).await.unwrap().unwrap();
    println!("\"do that for me\" took {} ms: {}", since.elapsed().as_millis(), third.summary);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(uia.snapshot_foreground(90).await.unwrap().window.title.contains("ABCA"), "it pressed what it had shown");
    assert_eq!(asked.lock().main.len(), before, "that needs no AI");

    // Nothing runs, and somebody talks.
    assert!(harness.holds(&said(7, "My brother came back yesterday."), &cfg, Some(&third)));
    assert!(!harness.holds(&said(8, "Open YouTube"), &cfg, Some(&third)));
}
