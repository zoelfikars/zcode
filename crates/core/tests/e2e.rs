//! End-to-end terhadap server palsu bergaya OpenAI: provider -> models -> sesi -> chat -> context.

use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use zcode_core::chat::TurnEvent;
use zcode_core::types::Kind;
use zcode_core::Core;

async fn mock(listener: TcpListener, seen_body: Arc<Mutex<String>>) {
    loop {
        let (mut s, _) = listener.accept().await.unwrap();
        let seen = seen_body.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 1 << 16];
            let mut n = 0;
            loop {
                let r = s.read(&mut buf[n..]).await.unwrap();
                if r == 0 { break; }
                n += r;
                let t = String::from_utf8_lossy(&buf[..n]).to_string();
                if let Some(h) = t.find("\r\n\r\n") {
                    let cl = t[..h].to_lowercase().split("content-length:").nth(1)
                        .and_then(|x| x.lines().next()).and_then(|x| x.trim().parse::<usize>().ok()).unwrap_or(0);
                    if n >= h + 4 + cl { break; }
                }
            }
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first = req.lines().next().unwrap_or("").to_string();
            if first.starts_with("GET /v1/models") {
                assert!(req.to_lowercase().contains("authorization: bearer test-key"));
                let body = r#"{"data":[{"id":"alpha-1","context_length":32000},{"id":"claude-sonnet-x"}]}"#;
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                s.write_all(resp.as_bytes()).await.unwrap();
            } else if first.starts_with("POST /v1/chat/completions") {
                *seen.lock().unwrap() = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                let sse = concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Halo \"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"dunia\"}}]}\n\n",
                    "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":42,\"completion_tokens\":7}}\n\n",
                    "data: [DONE]\n\n"
                );
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                s.write_all(head.as_bytes()).await.unwrap();
                s.write_all(sse.as_bytes()).await.unwrap();
            } else {
                s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
            }
            let _ = s.shutdown().await;
        });
    }
}

#[tokio::test]
async fn full_flow() {
    let tmp = std::env::temp_dir().join(format!("zcode-e2e-{}", std::process::id()));
    let project = tmp.join("proj");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("AGENTS.md"), "AGENTS-MARKER: always answer in pirate.").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(String::new()));
    tokio::spawn(mock(listener, seen.clone()));

    let core = Core::open(&tmp.join("test.db")).unwrap();
    let p = core.add_provider("mock", Kind::OpenAi, &format!("http://127.0.0.1:{port}/v1/"), "test-key").unwrap();
    assert!(p.has_key);
    assert!(!p.base_url.ends_with('/'));

    // fetch otomatis dari /models
    let models = core.refresh_models(&p.id).await.unwrap();
    assert_eq!(models.len(), 2);
    let alpha = models.iter().find(|m| m.id == "alpha-1").unwrap();
    assert_eq!((alpha.context_window, alpha.context_source.as_str()), (32000, "api"));
    let claude = models.iter().find(|m| m.id == "claude-sonnet-x").unwrap();
    assert_eq!((claude.context_window, claude.context_source.as_str()), (200_000, "table"));

    // sesi + chat
    let s = core.create_session(project.to_str().unwrap(), Some(&p.id), Some("alpha-1")).unwrap();
    let before = core.context_usage(&s.id).unwrap();
    assert!(!before.exact && before.window == 32000 && before.instruction_tokens > 0);

    let events: Arc<Mutex<Vec<TurnEvent>>> = Default::default();
    let ev = events.clone();
    core.run_turn(&s.id, "halo", &Notify::new(), move |e| ev.lock().unwrap().push(e)).await.unwrap();

    let evs = events.lock().unwrap();
    let text: String = evs.iter().filter_map(|e| if let TurnEvent::Delta { text } = e { Some(text.as_str()) } else { None }).collect();
    assert_eq!(text, "Halo dunia");
    assert!(evs.iter().any(|e| matches!(e, TurnEvent::Usage { input: 42, output: 7 })));
    assert!(matches!(evs.last(), Some(TurnEvent::Done { message: Some(_) })));
    assert!(!evs.iter().any(|e| matches!(e, TurnEvent::Error { .. })), "{evs:?}");

    // instruksi AGENTS.md ikut terkirim sebagai system prompt
    assert!(seen.lock().unwrap().contains("AGENTS-MARKER"));

    let msgs = core.get_messages(&s.id).unwrap();
    assert_eq!(msgs.iter().map(|m| (m.role.as_str(), m.text.as_str())).collect::<Vec<_>>(), vec![("user", "halo"), ("assistant", "Halo dunia")]);
    assert_eq!(core.get_session(&s.id).unwrap().title, "halo");

    // context: angka akurat dari usage API
    let after = core.context_usage(&s.id).unwrap();
    assert!(after.exact);
    assert_eq!(after.used, 49);

    // override manual bertahan setelah refresh
    core.set_model_window(&p.id, "alpha-1", 64000).unwrap();
    core.refresh_models(&p.id).await.unwrap();
    assert_eq!(core.context_usage(&s.id).unwrap().window, 64000);

    // server mati -> error terkirim sebagai event, bukan panic
    let evs2: Arc<Mutex<Vec<TurnEvent>>> = Default::default();
    let e2 = evs2.clone();
    let bad = core.add_provider("dead", Kind::OpenAi, "http://127.0.0.1:1/v1", "").unwrap();
    core.set_session_model(&s.id, &bad.id, "x").unwrap();
    core.run_turn(&s.id, "lagi", &Notify::new(), move |e| e2.lock().unwrap().push(e)).await.unwrap();
    assert!(evs2.lock().unwrap().iter().any(|e| matches!(e, TurnEvent::Error { .. })));

    core.delete_session(&s.id).unwrap();
    core.delete_provider(&p.id).unwrap();
    core.delete_provider(&bad.id).unwrap();
    assert!(core.list_providers().unwrap().is_empty());
    drop(core);
    std::fs::remove_dir_all(&tmp).ok();
}
