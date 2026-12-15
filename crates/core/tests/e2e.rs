//! End-to-end terhadap server palsu bergaya OpenAI:
//! provider -> models -> sesi -> chat -> loop tool -> context.

use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use zcode_core::chat::TurnEvent;
use zcode_core::types::Kind;
use zcode_core::Core;

type Bodies = Arc<Mutex<Vec<String>>>;

fn sse(chunks: &[&str]) -> String {
    chunks.iter().map(|c| format!("data: {c}\n\n")).collect::<String>() + "data: [DONE]\n\n"
}

async fn mock(listener: TcpListener, bodies: Bodies) {
    loop {
        let (mut s, _) = listener.accept().await.unwrap();
        let bodies = bodies.clone();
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
                let body = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                bodies.lock().unwrap().push(body.clone());
                let payload = if body.contains("\"role\":\"tool\"") {
                    // putaran 2 setelah tool dijalankan
                    sse(&[
                        r#"{"choices":[{"delta":{"content":"Isinya: "}}]}"#,
                        r#"{"choices":[{"delta":{"content":"rahasia-123"}}]}"#,
                        r#"{"choices":[],"usage":{"prompt_tokens":90,"completion_tokens":6}}"#,
                    ])
                } else if body.contains("pakai tool") {
                    sse(&[
                        r#"{"choices":[{"delta":{"content":"Saya baca dulu. "}}]}"#,
                        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"read","arguments":""}}]}}]}"#,
                        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":\"notes"}}]}}]}"#,
                        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":".txt\"}"}}]}}]}"#,
                        r#"{"choices":[],"usage":{"prompt_tokens":60,"completion_tokens":12}}"#,
                    ])
                } else {
                    sse(&[
                        r#"{"choices":[{"delta":{"content":"Halo "}}]}"#,
                        r#"{"choices":[{"delta":{"content":"dunia"}}]}"#,
                        r#"{"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":7}}"#,
                    ])
                };
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                s.write_all(head.as_bytes()).await.unwrap();
                s.write_all(payload.as_bytes()).await.unwrap();
            } else {
                s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
            }
            let _ = s.shutdown().await;
        });
    }
}

type Events = Arc<Mutex<Vec<TurnEvent>>>;

async fn turn(core: &Core, session: &str, text: &str) -> Vec<TurnEvent> {
    let events: Events = Default::default();
    let ev = events.clone();
    core.run_turn(session, text, &Notify::new(), move |e| ev.lock().unwrap().push(e)).await.unwrap();
    let v = events.lock().unwrap().clone();
    v
}

fn deltas(evs: &[TurnEvent]) -> String {
    evs.iter().filter_map(|e| if let TurnEvent::Delta { text } = e { Some(text.as_str()) } else { None }).collect()
}

#[tokio::test]
async fn full_flow() {
    let tmp = std::env::temp_dir().join(format!("zcode-e2e-{}", std::process::id()));
    let project = tmp.join("proj");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("AGENTS.md"), "AGENTS-MARKER: always answer in pirate.").unwrap();
    std::fs::write(project.join("notes.txt"), "rahasia-123\n").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies: Bodies = Default::default();
    tokio::spawn(mock(listener, bodies.clone()));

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

    // ---- chat biasa ----
    let s = core.create_session(project.to_str().unwrap(), Some(&p.id), Some("alpha-1")).unwrap();
    assert!(s.tools);
    let before = core.context_usage(&s.id).unwrap();
    assert!(!before.exact && before.window == 32000 && before.instruction_tokens > 0 && before.tool_tokens > 0);

    let evs = turn(&core, &s.id, "halo").await;
    assert_eq!(deltas(&evs), "Halo dunia");
    assert!(evs.iter().any(|e| matches!(e, TurnEvent::Usage { input: 42, output: 7 })));
    assert!(matches!(evs.last(), Some(TurnEvent::Done)));
    assert!(!evs.iter().any(|e| matches!(e, TurnEvent::Error { .. })), "{evs:?}");
    {
        let b = bodies.lock().unwrap();
        assert!(b[0].contains("AGENTS-MARKER"), "instruksi harus ikut di system prompt");
        assert!(b[0].contains("\"tools\"") && b[0].contains("\"name\":\"grep\""));
    }
    assert_eq!(core.get_session(&s.id).unwrap().title, "halo");
    let after = core.context_usage(&s.id).unwrap();
    assert!(after.exact && after.used == 49);

    // ---- loop tool: model minta read -> hasil dikirim balik -> jawaban akhir ----
    let evs = turn(&core, &s.id, "baca notes, pakai tool").await;
    assert!(!evs.iter().any(|e| matches!(e, TurnEvent::Error { .. })), "{evs:?}");
    assert_eq!(deltas(&evs), "Saya baca dulu. Isinya: rahasia-123");
    let msgs = core.get_messages(&s.id).unwrap();
    let roles: Vec<&str> = msgs.iter().map(|m| m.role.as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant", "tool", "assistant"]);
    let result = &msgs[4].parts[0];
    assert_eq!(result["type"], "tool_result");
    assert_eq!(result["id"], "call_1");
    assert!(result["content"].as_str().unwrap().contains("rahasia-123"));
    assert_eq!(msgs[3].parts[1]["type"], "tool_call");
    assert_eq!(msgs[3].parts[1]["args"]["path"], "notes.txt");
    {
        // request kedua memuat assistant tool_calls + pesan role=tool
        let b = bodies.lock().unwrap();
        let last = b.last().unwrap();
        assert!(last.contains("\"tool_call_id\":\"call_1\"") && last.contains("\"tool_calls\""));
    }
    assert_eq!(core.context_usage(&s.id).unwrap().used, 96); // usage putaran terakhir: 90 + 6

    // ---- tools dimatikan: tidak ada `tools` di request, riwayat tool tidak dikirim ----
    core.set_session_tools(&s.id, false).unwrap();
    let n = bodies.lock().unwrap().len();
    turn(&core, &s.id, "tanpa tool").await;
    let b = bodies.lock().unwrap();
    assert!(!b[n].contains("\"tools\"") && !b[n].contains("tool_call_id") && !b[n].contains("\"tool_calls\""));
    drop(b);
    core.set_session_tools(&s.id, true).unwrap();

    // ---- override manual bertahan setelah refresh ----
    core.set_model_window(&p.id, "alpha-1", 64000).unwrap();
    core.refresh_models(&p.id).await.unwrap();
    assert_eq!(core.context_usage(&s.id).unwrap().window, 64000);

    // ---- server mati -> error jadi event, bukan panic ----
    let bad = core.add_provider("dead", Kind::OpenAi, "http://127.0.0.1:1/v1", "").unwrap();
    core.set_session_model(&s.id, &bad.id, "x").unwrap();
    let evs = turn(&core, &s.id, "lagi").await;
    assert!(evs.iter().any(|e| matches!(e, TurnEvent::Error { .. })));

    core.delete_session(&s.id).unwrap();
    core.delete_provider(&p.id).unwrap();
    core.delete_provider(&bad.id).unwrap();
    assert!(core.list_providers().unwrap().is_empty());
    drop(core);
    std::fs::remove_dir_all(&tmp).ok();
}
