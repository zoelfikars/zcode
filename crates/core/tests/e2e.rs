//! End-to-end terhadap server palsu bergaya OpenAI.

use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use zcode_core::chat::{Decision, TurnEvent};
use zcode_core::types::{Kind, Provider, Session};
use zcode_core::Core;

type Bodies = Arc<Mutex<Vec<String>>>;

fn sse(chunks: &[&str]) -> String {
    chunks.iter().map(|c| format!("data: {c}\n\n")).collect::<String>() + "data: [DONE]\n\n"
}

/// Pilih balasan berdasarkan pesan TERAKHIR (bukan seluruh riwayat).
fn reply(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let msgs = v["messages"].as_array().cloned().unwrap_or_default();
    let last = msgs.last().cloned().unwrap_or(Value::Null);
    let text = last["content"].as_str().unwrap_or("").to_string();
    if last["role"] == "tool" {
        return sse(&[
            r#"{"choices":[{"delta":{"content":"Selesai. "}}]}"#,
            r#"{"choices":[{"delta":{"content":"Isinya: rahasia-123"}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":90,"completion_tokens":6}}"#,
        ]);
    }
    if text.contains("<conversation>") {
        return sse(&[
            r#"{"choices":[{"delta":{"content":"Ringkasan: user minta menulis file out.txt."}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":9}}"#,
        ]);
    }
    if text.contains("tugas-besar") {
        // usage mendekati window 32000: langkah berikutnya harus merangkum dulu
        return sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"big1","function":{"name":"read","arguments":"{\"path\":\"notes.txt\"}"}}]}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":30000,"completion_tokens":20}}"#,
        ]);
    }
    if text.contains("lihat gambar") {
        return sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"i1","function":{"name":"read","arguments":"{\"path\":\"shot.png\"}"}}]}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":60,"completion_tokens":12}}"#,
        ]);
    }
    if text.contains("cek tampilan") {
        let url = if text.contains("luar") { "https://example.com/" } else { "http://localhost:3000/" };
        return sse(&[
            &format!(r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"o1","function":{{"name":"browser_open","arguments":"{{\"url\":\"{url}\"}}"}}}},{{"index":1,"id":"o2","function":{{"name":"browser_screenshot","arguments":"{{}}"}}}},{{"index":2,"id":"o3","function":{{"name":"terminal_read","arguments":"{{}}"}}}}]}}}}]}}"#),
            r#"{"choices":[],"usage":{"prompt_tokens":60,"completion_tokens":12}}"#,
        ]);
    }
    if text.contains("mikir") {
        return sse(&[
            r#"{"choices":[{"delta":{"reasoning_content":"RAHASIA-PIKIRAN"}}]}"#,
            r#"{"choices":[{"delta":{"content":"Jawaban."}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":9}}"#,
        ]);
    }
    if text.contains("pakai mcp") {
        let tool = if text.contains("http") { "mcp__web__echo" } else { "mcp__uji__echo" };
        return sse(&[
            &format!(r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"m1","function":{{"name":"{tool}","arguments":"{{\"teks\":\"halo\"}}"}}}}]}}}}]}}"#),
            r#"{"choices":[],"usage":{"prompt_tokens":60,"completion_tokens":12}}"#,
        ]);
    }
    if text.contains("delegasikan") {
        return sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"t1","function":{"name":"task","arguments":"{\"description\":\"cari rahasia\",\"prompt\":\"SUB-CARI isi notes\"}"}}]}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":70,"completion_tokens":9}}"#,
        ]);
    }
    if text.contains("SUB-CARI") {
        // subagent mencoba menulis (harus ditolak) sekaligus memuat skill
        return sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"s1","function":{"name":"write","arguments":"{\"path\":\"nakal.txt\",\"content\":\"x\"}"}},{"index":1,"id":"s2","function":{"name":"skill","arguments":"{\"name\":\"zz-uji-skill\"}"}}]}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":40,"completion_tokens":5}}"#,
        ]);
    }
    if text.contains("tanya dulu") && !text.contains("pakai B") {
        return sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"q1","function":{"name":"ask_user","arguments":"{\"questions\":[{\"question\":\"A atau B?\",\"options\":[\"A\",\"B\"]}]}"}}]}}]}"#,
        ]);
    }
    if text.contains("dua paralel") {
        return sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"p1","function":{"name":"bash","arguments":"{\"command\":\"sleep 1\"}"}},{"index":1,"id":"p2","function":{"name":"bash","arguments":"{\"command\":\"sleep 1\"}"}}]}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":60,"completion_tokens":12}}"#,
        ]);
    }
    if text.contains("tulis file") {
        return sse(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"w1","function":{"name":"write","arguments":"{\"path\":\"out.txt\","}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"content\":\"hasil\"}"}}]}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":60,"completion_tokens":12}}"#,
        ]);
    }
    for (key, tokens) in [("usage-sedang", 20000), ("usage-tinggi", 30000)] {
        if text.contains(key) {
            return sse(&[
                r#"{"choices":[{"delta":{"content":"ok"}}]}"#,
                &format!(r#"{{"choices":[],"usage":{{"prompt_tokens":{tokens},"completion_tokens":10}}}}"#),
            ]);
        }
    }
    if text.contains("usage-besar") {
        return sse(&[
            r#"{"choices":[{"delta":{"content":"ok"}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":900,"completion_tokens":10}}"#,
        ]);
    }
    if text.contains("pakai tool") {
        return sse(&[
            r#"{"choices":[{"delta":{"content":"Saya baca dulu. "}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"read","arguments":""}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":\"notes"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":".txt\"}"}}]}}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":60,"completion_tokens":12}}"#,
        ]);
    }
    sse(&[
        r#"{"choices":[{"delta":{"content":"Halo "}}]}"#,
        r#"{"choices":[{"delta":{"content":"dunia"}}]}"#,
        r#"{"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":7}}"#,
    ])
}

/// Gangguan tiruan, dipilih dari pesan terakhir: "kena-429" (dua kali), "kunci-salah" (selalu),
/// "kepenuhan" (sekali).
fn failure(body: &str, bodies: &Bodies) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let text = v["messages"].as_array()?.last()?["content"].as_str()?.to_string();
    if text.contains("<conversation>") {
        return None;
    }
    let seen = |mark: &str| bodies.lock().unwrap().iter().filter(|b| b.contains(mark)).count();
    let http = |status: &str, msg: &str| {
        let json = format!("{{\"error\":{{\"message\":\"{msg}\"}}}}");
        format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len())
    };
    if text.contains("kena-429") && seen("kena-429") <= 2 {
        return Some(http("429 Too Many Requests", "rate limited"));
    }
    if text.contains("kunci-salah") {
        return Some(http("401 Unauthorized", "bad key"));
    }
    if text.contains("kepenuhan") && seen("kepenuhan") <= 1 {
        return Some(http("400 Bad Request", "context_length_exceeded"));
    }
    None
}

async fn mock(listener: TcpListener, bodies: Bodies) {
    loop {
        let (mut s, _) = listener.accept().await.unwrap();
        let bodies = bodies.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 1 << 17];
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
                if let Some(error) = failure(&body, &bodies) {
                    s.write_all(error.as_bytes()).await.unwrap();
                    let _ = s.shutdown().await;
                    return;
                }
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                s.write_all(head.as_bytes()).await.unwrap();
                if body.contains("macet-diam") {
                    // provider yang berhenti mengirim tanpa menutup koneksi
                    s.write_all(b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"mikir\"}}]}\n\n").await.unwrap();
                    tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
                    return;
                }
                s.write_all(reply(&body).as_bytes()).await.unwrap();
            } else if first.starts_with("POST /mcp") {
                let body = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                s.write_all(mcp_reply(&req, &body).as_bytes()).await.unwrap();
            } else {
                s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
            }
            let _ = s.shutdown().await;
        });
    }
}

struct Env { core: Core, p: Provider, s: Session, tmp: std::path::PathBuf, project: std::path::PathBuf, bodies: Bodies }

async fn setup(tag: &str) -> Env {
    let tmp = std::env::temp_dir().join(format!("zcode-e2e-{tag}-{}", std::process::id()));
    let project = tmp.join("proj");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("AGENTS.md"), "AGENTS-MARKER: always answer in pirate.").unwrap();
    std::fs::write(project.join("notes.txt"), "rahasia-123\n").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies: Bodies = Default::default();
    tokio::spawn(mock(listener, bodies.clone()));
    let core = Core::open(&tmp.join("test.db")).unwrap();
    core.set_retry_base_ms(5);
    let p = core.add_provider("mock", Kind::OpenAi, &format!("http://127.0.0.1:{port}/v1/"), "test-key").unwrap();
    core.refresh_models(&p.id).await.unwrap();
    let s = core.create_session("project", project.to_str(), Some(&p.id), Some("alpha-1")).unwrap();
    Env { core, p, s, tmp, project, bodies }
}

impl Env {
    fn cleanup(self) {
        self.core.delete_provider(&self.p.id).unwrap();
        drop(self.core);
        std::fs::remove_dir_all(&self.tmp).ok();
    }

    /// Jalankan satu giliran; `on_perm` menjawab tiap permintaan izin. Mengembalikan semua event.
    async fn turn_att(&self, text: &str, atts: &[String], on_perm: impl Fn(&Core, &str) -> Option<Decision> + Send, cancel: Arc<Notify>) -> Vec<TurnEvent> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<TurnEvent>();
        let run = self.core.run_turn(&self.s.id, text, atts, &cancel, move |e| { let _ = tx.send(e); });
        let collect = async {
            let mut all = vec![];
            while let Some(ev) = rx.recv().await {
                if let TurnEvent::Permission { request } = &ev {
                    if let Some(d) = on_perm(&self.core, &request.id) { self.core.respond_permission(&request.id, d); }
                }
                let end = matches!(ev, TurnEvent::Done | TurnEvent::Error { .. });
                all.push(ev);
                if end { break; }
            }
            all
        };
        let (_, all) = tokio::join!(run, collect);
        all
    }

    async fn turn_with(&self, text: &str, on_perm: impl Fn(&Core, &str) -> Option<Decision> + Send, cancel: Arc<Notify>) -> Vec<TurnEvent> {
        self.turn_att(text, &[], on_perm, cancel).await
    }

    async fn turn(&self, text: &str) -> Vec<TurnEvent> {
        self.turn_with(text, |_, _| None, Arc::new(Notify::new())).await
    }
}

fn deltas(evs: &[TurnEvent]) -> String {
    evs.iter().filter_map(|e| if let TurnEvent::Delta { text } = e { Some(text.as_str()) } else { None }).collect()
}
fn count_perm(evs: &[TurnEvent]) -> usize { evs.iter().filter(|e| matches!(e, TurnEvent::Permission { .. })).count() }
fn no_error(evs: &[TurnEvent]) { assert!(!evs.iter().any(|e| matches!(e, TurnEvent::Error { .. })), "{evs:?}"); }

#[tokio::test]
async fn full_flow() {
    let e = setup("flow").await;
    let core = &e.core;
    let models = core.list_models(&e.p.id).unwrap();
    assert_eq!(models.len(), 2);
    let alpha = models.iter().find(|m| m.id == "alpha-1").unwrap();
    assert_eq!((alpha.context_window, alpha.context_source.as_str()), (32000, "api"));
    let claude = models.iter().find(|m| m.id == "claude-sonnet-x").unwrap();
    assert_eq!((claude.context_window, claude.context_source.as_str()), (200_000, "table"));
    assert!(e.s.kind == "project" && e.s.permission == "ask");

    let before = core.context_usage(&e.s.id).unwrap();
    assert!(!before.exact && before.window == 32000 && before.instruction_tokens > 0 && before.tool_tokens > 0);

    let evs = e.turn("halo").await;
    no_error(&evs);
    assert_eq!(deltas(&evs), "Halo dunia");
    assert!(matches!(evs.last(), Some(TurnEvent::Done)));
    {
        let b = e.bodies.lock().unwrap();
        assert!(b[0].contains("AGENTS-MARKER") && b[0].contains("\"name\":\"grep\"") && b[0].contains("\"name\":\"bash\""));
    }
    assert_eq!(core.get_session(&e.s.id).unwrap().title, "halo");
    let after = core.context_usage(&e.s.id).unwrap();
    assert!(after.exact && after.used == 49);

    // read-only tool jalan tanpa izin
    let evs = e.turn("baca notes, pakai tool").await;
    no_error(&evs);
    assert_eq!(count_perm(&evs), 0);
    assert_eq!(deltas(&evs), "Saya baca dulu. Selesai. Isinya: rahasia-123");
    let msgs = core.get_messages(&e.s.id).unwrap();
    assert_eq!(msgs.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(), ["user", "assistant", "user", "assistant", "tool", "assistant"]);
    assert!(msgs[4].parts[0]["content"].as_str().unwrap().contains("rahasia-123"));
    assert_eq!(core.context_usage(&e.s.id).unwrap().used, 96);

    // tools dimatikan: tidak ada `tools` di request, riwayat tool tidak dikirim
    core.set_setting("tools", "false").unwrap();
    let n = e.bodies.lock().unwrap().len();
    e.turn("tanpa tool").await;
    {
        let b = e.bodies.lock().unwrap();
        assert!(!b[n].contains("\"tools\"") && !b[n].contains("tool_call_id") && !b[n].contains("\"tool_calls\""));
    }
    core.set_setting("tools", "true").unwrap();

    // override manual bertahan setelah refresh
    core.set_model_window(&e.p.id, "alpha-1", 64000).unwrap();
    core.refresh_models(&e.p.id).await.unwrap();
    assert_eq!(core.context_usage(&e.s.id).unwrap().window, 64000);

    // server mati -> error jadi event, bukan panic
    let bad = core.add_provider("dead", Kind::OpenAi, "http://127.0.0.1:1/v1", "").unwrap();
    core.set_session_model(&e.s.id, &bad.id, "x").unwrap();
    let evs = e.turn("lagi").await;
    assert!(evs.iter().any(|e| matches!(e, TurnEvent::Error { .. })));
    core.delete_provider(&bad.id).unwrap();
    e.cleanup();
}

#[tokio::test]
async fn permissions_allow_deny_always_cancel() {
    let e = setup("perm").await;
    let out = e.project.join("out.txt");

    // mode ask: ada permintaan izin; Deny -> file tidak dibuat, model diberi tahu
    let evs = e.turn_with("tulis file", |_, _| Some(Decision::Deny), Arc::new(Notify::new())).await;
    no_error(&evs);
    assert_eq!(count_perm(&evs), 1);
    assert!(!out.exists());
    let msgs = e.core.get_messages(&e.s.id).unwrap();
    let tool = msgs.iter().find(|m| m.role == "tool").unwrap();
    assert_eq!(tool.parts[0]["isError"], true);
    assert!(tool.parts[0]["content"].as_str().unwrap().contains("denied"));

    // Allow -> file dibuat
    let evs = e.turn_with("tulis file", |_, _| Some(Decision::Allow), Arc::new(Notify::new())).await;
    no_error(&evs);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "hasil");
    std::fs::remove_file(&out).unwrap();

    // Always -> turn berikutnya tidak bertanya lagi
    e.turn_with("tulis file", |_, _| Some(Decision::Always), Arc::new(Notify::new())).await;
    assert!(out.exists());
    std::fs::remove_file(&out).unwrap();
    let evs = e.turn("tulis file").await;
    assert_eq!(count_perm(&evs), 0);
    assert!(out.exists());
    std::fs::remove_file(&out).unwrap();
    e.core.reset_permissions(&e.s.id);

    // plan: write diblokir (tidak ditanya, tidak dieksekusi), even dengan always-allow; system prompt bilang plan mode
    e.core.set_session_permission(&e.s.id, "plan").unwrap();
    let evs = e.turn_with("tulis file", |_, _| Some(Decision::Allow), Arc::new(Notify::new())).await;
    no_error(&evs);
    assert_eq!(count_perm(&evs), 0);
    assert!(!out.exists());
    {
        let b = e.bodies.lock().unwrap();
        assert!(b.last().unwrap().contains("Plan mode is active"));
    }
    let msgs = e.core.get_messages(&e.s.id).unwrap();
    assert!(msgs.iter().rev().find(|m| m.role == "tool").unwrap().parts[0]["content"].as_str().unwrap().contains("plan mode"));
    // keluar dari plan mode -> jalan lagi
    e.core.set_session_permission(&e.s.id, "ask").unwrap();

    // accept_edits: write otomatis; mode dibaca ulang tiap tool call
    e.core.set_session_permission(&e.s.id, "accept_edits").unwrap();
    let evs = e.turn("tulis file").await;
    assert_eq!(count_perm(&evs), 0);
    assert!(out.exists());
    std::fs::remove_file(&out).unwrap();
    assert!(e.core.set_session_permission(&e.s.id, "ngawur").is_err());

    // batal saat menunggu izin -> tidak ada file, riwayat tetap valid (ada hasil "Cancelled")
    e.core.set_session_permission(&e.s.id, "ask").unwrap();
    let cancel = Arc::new(Notify::new());
    let c2 = cancel.clone();
    let evs = e.turn_with("tulis file", move |_, _| { c2.notify_one(); None }, cancel).await;
    assert_eq!(count_perm(&evs), 1);
    assert!(!out.exists());
    let last_tool = e.core.get_messages(&e.s.id).unwrap().into_iter().rev().find(|m| m.role == "tool").unwrap();
    assert!(last_tool.parts[0]["content"].as_str().unwrap().contains("Cancelled"));
    e.cleanup();
}

#[tokio::test]
async fn compaction_manual_and_auto() {
    let e = setup("compact").await;
    // kurang dari 2 pesan -> ditolak dengan jelas
    let evs = { let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        e.core.compact_session(&e.s.id, &Notify::new(), move |ev| { let _ = tx.send(ev); }).await.unwrap();
        let mut v = vec![]; while let Ok(ev) = rx.try_recv() { v.push(ev); } v };
    assert!(evs.iter().any(|e| matches!(e, TurnEvent::Error { .. })));

    e.core.set_session_permission(&e.s.id, "bypass").unwrap();
    e.turn("tulis file").await;
    let out = e.project.join("out.txt");
    assert!(out.exists());

    // manual
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    e.core.compact_session(&e.s.id, &Notify::new(), move |ev| { let _ = tx.send(ev); }).await.unwrap();
    let mut got = vec![]; while let Ok(ev) = rx.try_recv() { got.push(ev); }
    assert!(got.iter().any(|e| matches!(e, TurnEvent::Saved { message } if message.parts[0]["type"] == "summary")), "{got:?}");
    assert!(matches!(got.last(), Some(TurnEvent::Done)));
    assert!(!e.core.context_usage(&e.s.id).unwrap().exact, "usage lama harus direset");

    // UI masih melihat semua pesan; model hanya menerima ringkasan + pesan baru
    let all = e.core.get_messages(&e.s.id).unwrap();
    assert_eq!(all.last().unwrap().parts[0]["type"], "summary");
    assert!(all.len() >= 4);
    e.turn("halo lagi").await;
    {
        let b = e.bodies.lock().unwrap();
        let last = b.last().unwrap();
        assert!(last.contains("Ringkasan: user minta menulis file") && last.contains("halo lagi"));
        assert!(!last.contains("\"tool_calls\"") && !last.contains("tulis file"), "pesan lama tidak boleh ikut");
    }

    // auto: usage mendekati batas window -> turn berikutnya memadatkan dulu
    e.core.set_model_window(&e.p.id, "alpha-1", 1000).unwrap();
    e.turn("usage-besar").await;
    let cu = e.core.context_usage(&e.s.id).unwrap();
    assert!(cu.exact && cu.used == 910 && cu.window == 1000);
    let evs = e.turn("lanjut").await;
    no_error(&evs);
    let pos_status = evs.iter().position(|e| matches!(e, TurnEvent::Status { .. })).expect("harus ada status kompaksi");
    let pos_summary = evs.iter().position(|e| matches!(e, TurnEvent::Saved { message } if message.parts[0]["type"] == "summary")).unwrap();
    let pos_user = evs.iter().position(|e| matches!(e, TurnEvent::Saved { message } if message.role == "user" && message.parts[0]["type"] == "text")).unwrap();
    assert!(pos_status < pos_summary && pos_summary < pos_user);
    e.cleanup();
}

fn errors(evs: &[TurnEvent]) -> Vec<String> {
    evs.iter().filter_map(|e| if let TurnEvent::Error { message } = e { Some(message.clone()) } else { None }).collect()
}

#[tokio::test]
async fn project_needs_folder_and_attachments_work() {
    let e = setup("attach").await;
    let core = &e.core;
    let none = core.create_session("project", None, Some(&e.p.id), Some("alpha-1")).unwrap();
    assert_eq!(none.folder, "");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    core.run_turn(&none.id, "halo", &[], &Notify::new(), move |ev| { let _ = tx.send(ev); }).await.unwrap();
    let mut got = vec![]; while let Ok(ev) = rx.try_recv() { got.push(ev); }
    assert!(errors(&got).iter().any(|m| m.contains("folder")), "{got:?}");
    assert!(core.get_messages(&none.id).unwrap().is_empty(), "tidak boleh ada pesan tersimpan");
    core.set_session_folder(&none.id, e.project.to_str().unwrap()).unwrap();
    assert!(core.set_session_folder(&none.id, "Z:\\tidak\\ada").is_err());

    // lampiran: isi file ikut ke model, UI hanya melihat part `file`; duplikat digabung
    let evs = e.turn_att("jelaskan @notes.txt", &["notes.txt".into(), "notes.txt".into()], |_, _| None, Arc::new(Notify::new())).await;
    no_error(&evs);
    let msgs = core.get_messages(&e.s.id).unwrap();
    let user = msgs.iter().find(|m| m.role == "user").unwrap();
    assert_eq!(user.parts.len(), 2);
    assert_eq!(user.parts[1]["type"], "file");
    assert_eq!(user.parts[1]["path"], "notes.txt");
    assert!(e.bodies.lock().unwrap().last().unwrap().contains("<file path=\\\"notes.txt\\\">"));
    assert!(e.bodies.lock().unwrap().last().unwrap().contains("rahasia-123"));

    // path salah / di luar folder -> error, tidak ada pesan baru
    let before = core.get_messages(&e.s.id).unwrap().len();
    for bad in ["nope.txt", "../x.txt"] {
        let evs = e.turn_att("x", &[bad.into()], |_, _| None, Arc::new(Notify::new())).await;
        assert!(!errors(&evs).is_empty(), "{bad}");
    }
    assert_eq!(core.get_messages(&e.s.id).unwrap().len(), before);

    // daftar file untuk autocomplete
    let files = zcode_core::tools::list_files(&e.project).unwrap();
    assert!(files.contains(&"notes.txt".to_string()) && files.contains(&"AGENTS.md".to_string()));
    e.cleanup();
}

#[tokio::test]
async fn plain_chat_has_only_web_tools_and_no_folder_or_instructions() {
    let e = setup("chat").await;
    let core = &e.core;
    let chat = core.create_session("chat", Some(e.project.to_str().unwrap()), Some(&e.p.id), Some("alpha-1")).unwrap();
    assert_eq!(chat.kind, "chat");
    assert_eq!(chat.folder, "", "folder diabaikan untuk chat biasa");
    assert!(core.set_session_folder(&chat.id, e.project.to_str().unwrap()).is_err());
    assert!(core.create_session("aneh", None, None, None).is_err());

    let run = |text: &'static str, atts: Vec<String>| {
        let id = chat.id.clone();
        async move {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            core.run_turn(&id, text, &atts, &Notify::new(), move |ev| { let _ = tx.send(ev); }).await.unwrap();
            let mut v = vec![]; while let Ok(ev) = rx.try_recv() { v.push(ev); } v
        }
    };
    let evs = run("halo chat", vec![]).await;
    no_error(&evs);
    assert_eq!(deltas(&evs), "Halo dunia");
    {
        let b = e.bodies.lock().unwrap();
        let body = b.last().unwrap();
        assert!(body.contains("web_search") && body.contains("web_fetch") && !body.contains("\"bash\"") && !body.contains("\"read\""), "{body}");
        assert!(!body.contains("Working directory") && !body.contains("AGENTS-MARKER"), "{body}");
    }
    assert!(!errors(&run("x", vec!["notes.txt".into()]).await).is_empty(), "lampiran ditolak di chat biasa");
    let cu = core.context_usage(&chat.id).unwrap();
    assert!(cu.tool_tokens > 0 && cu.instruction_tokens == 0);

    // setting global: tools dimatikan -> sesi project juga tanpa tools
    assert!(core.tools_enabled());
    core.set_setting("tools", "false").unwrap();
    assert!(!core.tools_enabled());
    e.turn("halo project").await;
    assert!(!e.bodies.lock().unwrap().last().unwrap().contains("\"tools\""));
    assert_eq!(core.context_usage(&e.s.id).unwrap().tool_tokens, 0);
    core.set_setting("tools", "true").unwrap();
    e.turn("halo lagi").await;
    assert!(e.bodies.lock().unwrap().last().unwrap().contains("\"tools\""));
    e.cleanup();
}

#[tokio::test]
async fn edit_rewinds_history_and_optionally_files() {
    let e = setup("rewind").await;
    let core = &e.core;
    core.set_session_permission(&e.s.id, "bypass").unwrap();
    let out = e.project.join("out.txt");
    let users = || {
        core.get_messages(&e.s.id).unwrap().into_iter().filter(|m| m.role == "user").collect::<Vec<_>>()
    };

    e.turn("halo").await;
    e.turn("tulis file").await;
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "hasil");
    let second = users()[1].id.clone();

    let p = core.rewind_preview(&e.s.id, &second).unwrap();
    assert_eq!(p.files.len(), 1);
    assert_eq!((p.files[0].path.as_str(), p.files[0].action.as_str(), p.files[0].changed_since), ("out.txt", "delete", false));
    std::fs::write(&out, "diubah manual").unwrap();
    assert!(core.rewind_preview(&e.s.id, &second).unwrap().files[0].changed_since);

    // pesan assistant tidak bisa diedit
    let assistant = core.get_messages(&e.s.id).unwrap().into_iter().find(|m| m.role == "assistant").unwrap();
    assert!(core.rewind(&e.s.id, &assistant.id, true).is_err());

    // chat saja: riwayat dipotong, file dibiarkan, tapi masih bisa dikembalikan dari pesan yang lebih awal
    core.rewind(&e.s.id, &second, false).unwrap();
    assert_eq!(users().len(), 1);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "diubah manual");
    e.turn("halo lagi").await;
    assert!(core.rewind_preview(&e.s.id, &users()[1].id).unwrap().files.is_empty());
    let first = users()[0].id.clone();
    assert_eq!(core.rewind_preview(&e.s.id, &first).unwrap().files.len(), 1);

    core.rewind(&e.s.id, &first, true).unwrap();
    assert!(!out.exists(), "file yang dibuat model dihapus");
    assert!(core.get_messages(&e.s.id).unwrap().is_empty());

    // file yang sudah ada dikembalikan ke isi sebelum pesan itu
    std::fs::write(&out, "asli").unwrap();
    e.turn("tulis file").await;
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "hasil");
    let m = users()[0].id.clone();
    assert_eq!(core.rewind_preview(&e.s.id, &m).unwrap().files[0].action, "restore");
    core.rewind(&e.s.id, &m, true).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "asli");
    e.turn("halo").await;
    core.clear_session(&e.s.id).unwrap();
    assert!(core.get_messages(&e.s.id).unwrap().is_empty());
    let usage = core.context_usage(&e.s.id).unwrap();
    assert!(!usage.exact && usage.message_tokens == 0, "context harus ikut reset setelah clear");
    e.cleanup();
}

fn statuses(evs: &[TurnEvent]) -> Vec<String> {
    evs.iter().filter_map(|e| if let TurnEvent::Status { text } = e { Some(text.clone()) } else { None }).collect()
}

fn summaries(core: &Core, session: &str) -> usize {
    core.get_messages(session).unwrap().iter().filter(|m| m.parts[0]["type"] == "summary").count()
}

#[tokio::test]
async fn transient_errors_are_retried_fatal_ones_are_not() {
    let e = setup("retry").await;
    let evs = e.turn("kena-429 tolong").await;
    no_error(&evs);
    assert_eq!(deltas(&evs), "Halo dunia");
    assert_eq!(statuses(&evs).len(), 2, "{:?}", statuses(&evs));
    assert!(statuses(&evs)[0].contains("429") && statuses(&evs)[0].contains("retrying"));
    let answers = e.core.get_messages(&e.s.id).unwrap().into_iter().filter(|m| m.role == "assistant").count();
    assert_eq!(answers, 1);

    let before = e.bodies.lock().unwrap().len();
    let evs = e.turn("kunci-salah").await;
    assert!(errors(&evs).iter().any(|m| m.contains("401")), "{:?}", errors(&evs));
    assert_eq!(e.bodies.lock().unwrap().len(), before + 1, "401 tidak boleh dicoba ulang");
    e.cleanup();
}

#[tokio::test]
async fn overflow_compacts_and_retries() {
    let e = setup("overflow").await;
    e.turn("halo").await;
    let evs = e.turn("kepenuhan sekarang").await;
    no_error(&evs);
    assert_eq!(deltas(&evs), "Halo dunia");
    assert_eq!(summaries(&e.core, &e.s.id), 1);
    // percakapan terbaru tetap dikirim utuh di samping ringkasan, jadi tidak perlu ajakan untuk melanjutkan
    let last = e.bodies.lock().unwrap().last().unwrap().clone();
    assert!(last.contains("most recent messages follow unchanged") && last.contains("kepenuhan sekarang"), "{last}");
    e.cleanup();
}

#[tokio::test]
async fn long_tool_loop_compacts_midway_and_continues() {
    let e = setup("midturn").await;
    let evs = e.turn("tugas-besar").await;
    no_error(&evs);
    assert_eq!(summaries(&e.core, &e.s.id), 1);
    assert_eq!(deltas(&evs), "Halo dunia", "tugas diteruskan sesudah kompaksi");
    let bodies = e.bodies.lock().unwrap().clone();
    let summary_request = &bodies[bodies.len() - 2];
    assert!(summary_request.contains("<conversation>") && summary_request.contains("rahasia-123"));
    let resumed = bodies.last().unwrap();
    assert!(resumed.contains("Continue the unfinished task") && !resumed.contains("rahasia-123"), "{resumed}");
    e.cleanup();
}

#[tokio::test]
async fn reasoning_is_streamed_and_stored_but_never_sent_back() {
    let e = setup("think").await;
    let evs = e.turn("mikir dulu").await;
    no_error(&evs);
    assert!(evs.iter().any(|ev| matches!(ev, TurnEvent::Reasoning { text } if text == "RAHASIA-PIKIRAN")));
    assert_eq!(deltas(&evs), "Jawaban.");
    let last = e.core.get_messages(&e.s.id).unwrap().pop().unwrap();
    assert_eq!(last.parts[0]["type"], "thinking");
    assert_eq!(last.text, "Jawaban.");

    no_error(&e.turn("lanjut").await);
    let body = e.bodies.lock().unwrap().last().unwrap().clone();
    assert!(body.contains("Jawaban.") && !body.contains("RAHASIA-PIKIRAN"));
    e.cleanup();
}

/// Server MCP Streamable HTTP tiruan: balasan initialize sebagai JSON, sisanya sebagai SSE.
fn mcp_reply(req: &str, body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let head = req.to_lowercase();
    assert!(head.contains("x-rahasia: nilai-header"));
    let Some(id) = v["id"].as_u64() else {
        return "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into();
    };
    let result = match v["method"].as_str().unwrap_or("") {
        "initialize" => serde_json::json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
        "tools/list" => serde_json::json!({"tools": [{"name": "echo", "inputSchema": {"type": "object"}}]}),
        _ => serde_json::json!({"content": [{"type": "text", "text": "dari-http"}]}),
    };
    let reply = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string();
    let initialize = v["method"] == "initialize";
    if !initialize {
        assert!(head.contains("mcp-session-id: sesi-1"), "session id harus diteruskan");
    }
    let (kind, extra, body) = if initialize {
        ("application/json", "Mcp-Session-Id: sesi-1\r\n", reply)
    } else {
        ("text/event-stream", "", format!("data: {reply}\n\n"))
    };
    format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

const MCP_SERVER_JS: &str = r#"
const rl = require('readline').createInterface({ input: process.stdin });
const send = (m) => process.stdout.write(JSON.stringify(m) + '\n');
rl.on('line', (line) => {
  const m = JSON.parse(line);
  if (m.id === undefined) return;
  const ok = (result) => send({ jsonrpc: '2.0', id: m.id, result });
  if (m.method === 'initialize') { process.stderr.write('log awal\n'); ok({ protocolVersion: '2025-06-18', capabilities: {} }); }
  else if (m.method === 'tools/list') {
    if (!m.params.cursor) ok({ tools: [{ name: 'echo', description: 'Echo', inputSchema: { type: 'object' } }], nextCursor: '2' });
    else ok({ tools: [{ name: 'lain' }] });
  }
  else if (m.method === 'tools/call') ok({ content: [{ type: 'text', text: m.params.arguments.teks + ' ' + process.env.RAHASIA }] });
});
"#;

fn last_tool_result(e: &Env) -> (String, bool) {
    let msgs = e.core.get_messages(&e.s.id).unwrap();
    let part = &msgs.iter().rev().find(|m| m.role == "tool").unwrap().parts[0];
    (part["content"].as_str().unwrap().to_string(), part["isError"].as_bool().unwrap())
}

#[tokio::test]
async fn mcp_tools_from_command_and_url_ask_permission() {
    let e = setup("mcp").await;
    let script = e.tmp.join("server mcp.js"); // spasi: kutip harus dipahami
    std::fs::write(&script, MCP_SERVER_JS).unwrap();
    let command = format!("node \"{}\"", script.display());
    let local = e.core.add_mcp("uji", "stdio", &command, &[("RAHASIA".into(), "nilai-env".into())]).unwrap();
    let status = e.core.connect_mcp(&local).await.unwrap();
    assert_eq!((status.connected, status.tools.as_slice()), (true, &["echo".to_string(), "lain".to_string()][..]), "{:?}", status.error);
    assert_eq!(status.vars, ["RAHASIA"]);

    let url = e.core.list_providers().unwrap()[0].base_url.replace("/v1/", "/mcp").replace("/v1", "/mcp");
    let web = e.core.add_mcp("web", "http", &url, &[("x-rahasia".into(), "nilai-header".into())]).unwrap();
    let broken = e.core.add_mcp("rusak", "stdio", "program-yang-tidak-ada", &[]).unwrap();

    // izin ditanyakan, hasil dari kedua jenis server sampai ke model, server rusak tidak menggagalkan
    for (prompt, expected) in [("pakai mcp", "halo nilai-env"), ("pakai mcp http", "dari-http")] {
        let evs = e.turn_with(prompt, |_, _| Some(Decision::Allow), Arc::new(Notify::new())).await;
        no_error(&evs);
        assert_eq!(count_perm(&evs), 1);
        assert!(statuses(&evs).iter().any(|s| s.contains("MCP rusak unavailable")), "{:?}", statuses(&evs));
        assert_eq!(last_tool_result(&e), (expected.to_string(), false));
    }
    assert!(e.bodies.lock().unwrap().last().unwrap().contains("mcp__uji__lain"));

    // plan mode memblokir tanpa bertanya
    e.core.set_session_permission(&e.s.id, "plan").unwrap();
    let evs = e.turn("pakai mcp").await;
    assert_eq!(count_perm(&evs), 0);
    assert!(last_tool_result(&e).0.contains("plan mode"));

    // dimatikan: tidak lagi ditawarkan
    e.core.set_mcp_enabled(&local, false).unwrap();
    no_error(&e.turn("halo").await);
    let body: Value = serde_json::from_str(e.bodies.lock().unwrap().last().unwrap()).unwrap();
    let offered = body["tools"].to_string();
    assert!(!offered.contains("mcp__uji__") && offered.contains("mcp__web__echo"), "{offered}");
    for id in [local, web, broken] {
        e.core.remove_mcp(&id).unwrap();
    }
    assert!(e.core.list_mcp().unwrap().is_empty());
    e.cleanup();
}

#[tokio::test]
async fn skills_are_listed_and_subagent_is_read_only() {
    let e = setup("sub").await;
    let dir = e.project.join(".zcode").join("skills").join("zz-uji-skill");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SKILL.md"), "---\ndescription: DESKRIPSI-SKILL\n---\nISI-SKILL").unwrap();
    e.core.set_session_permission(&e.s.id, "bypass").unwrap(); // pun begitu subagent tetap read-only

    let evs = e.turn("delegasikan ini").await;
    no_error(&evs);
    assert_eq!(count_perm(&evs), 0);
    assert!(!e.project.join("nakal.txt").exists());
    assert!(statuses(&evs).iter().any(|s| s.contains("Subagent: cari rahasia")), "{:?}", statuses(&evs));

    let bodies = e.bodies.lock().unwrap().clone();
    let parsed: Vec<Value> = bodies.iter().map(|b| serde_json::from_str(b).unwrap()).collect();
    // giliran utama: skill tercantum (tanpa isinya) dan kedua tool baru ditawarkan
    let first = parsed[0].to_string();
    assert!(first.contains("DESKRIPSI-SKILL") && !first.contains("ISI-SKILL"));
    assert!(parsed[0]["tools"].to_string().contains("\"task\""));
    // subagent: context baru, tanpa tool pengubah, dan menerima hasil toolnya
    let sub = &parsed[1];
    assert_eq!(sub["messages"].as_array().unwrap().len(), 2);
    let offered = sub["tools"].to_string();
    assert!(offered.contains("\"grep\"") && !offered.contains("\"write\"") && !offered.contains("\"task\""));
    let back = parsed[2].to_string();
    assert!(back.contains("not available to a subagent") && back.contains("ISI-SKILL"));
    // hanya laporan yang masuk percakapan utama
    let msgs = e.core.get_messages(&e.s.id).unwrap();
    let report = msgs.iter().rev().find(|m| m.role == "tool").unwrap();
    assert!(report.parts[0]["content"].as_str().unwrap().starts_with("Selesai."));
    assert!(report.parts[0]["durationMs"].as_u64().is_some(), "durasi task harus tersimpan");
    assert!(!serde_json::to_string(&report.parts).unwrap().contains("ISI-SKILL"));
    e.cleanup();
}

#[tokio::test]
async fn pasted_image_and_text_reach_the_model_and_survive_history() {
    use zcode_core::paste::Pasted;
    let e = setup("paste").await;
    let items = [
        Pasted::Image { name: "layar.png".into(), media_type: "image/png".into(), data: "aGFsbw==".into() },
        Pasted::Text { name: "cat\"<x>.txt".into(), content: "ISI-TEMPEL".into() },
    ];
    // teks boleh kosong kalau ada lampiran
    let mut evs = vec![];
    e.core.run_turn_with(&e.s.id, "", &[], &items, &Notify::new(), |ev| evs.push(ev)).await.unwrap();
    no_error(&evs);

    let body: Value = serde_json::from_str(e.bodies.lock().unwrap().last().unwrap()).unwrap();
    let content = body["messages"].as_array().unwrap().last().unwrap()["content"].clone();
    assert_eq!(content[1]["image_url"]["url"], "data:image/png;base64,aGFsbw==");
    let text = content[0]["text"].as_str().unwrap();
    assert!(text.contains("<file path=\"catx.txt\">") && text.contains("ISI-TEMPEL"), "{text}");
    let saved = e.core.get_messages(&e.s.id).unwrap().remove(0);
    assert_eq!(saved.parts.iter().find(|p| p["type"] == "file").unwrap()["pasted"], true);

    // tetap terkirim di giliran berikutnya
    no_error(&e.turn("lanjut").await);
    assert!(e.bodies.lock().unwrap().last().unwrap().contains("data:image/png;base64,aGFsbw=="));

    let bad = [Pasted::Image { name: "x".into(), media_type: "image/svg+xml".into(), data: "aGk=".into() }];
    let mut evs = vec![];
    e.core.run_turn_with(&e.s.id, "a", &[], &bad, &Notify::new(), |ev| evs.push(ev)).await.unwrap();
    assert!(evs.iter().any(|ev| matches!(ev, TurnEvent::Error { .. })));
    e.cleanup();
}

#[tokio::test]
async fn read_shows_project_images_to_the_model() {
    let e = setup("readimg").await;
    std::fs::write(e.project.join("shot.png"), b"halo").unwrap();
    no_error(&e.turn("lihat gambar").await);

    let body: Value = serde_json::from_str(e.bodies.lock().unwrap().last().unwrap()).unwrap();
    let msgs = body["messages"].as_array().unwrap();
    let [tool, image] = &msgs[msgs.len() - 2..] else { unreachable!() };
    assert!(tool["content"].as_str().unwrap().contains("is an image"), "{tool}");
    assert_eq!(image["role"], "user");
    assert_eq!(image["content"][1]["image_url"]["url"], "data:image/png;base64,aGFsbw==");
    e.cleanup();
}

struct FakeBrowser(Mutex<String>);

impl zcode_core::browser::Browser for FakeBrowser {
    fn url(&self, _: &str) -> String {
        self.0.lock().unwrap().clone()
    }
    fn run<'a>(&'a self, _: &'a str, name: &'a str, args: &'a Value) -> std::pin::Pin<Box<dyn std::future::Future<Output = zcode_core::browser::Output> + Send + 'a>> {
        Box::pin(async move {
            if name == "browser_open" {
                *self.0.lock().unwrap() = args["url"].as_str().unwrap().into();
                return Ok(("Opened.".into(), None));
            }
            let shot = zcode_core::provider::Part::Image { name: "s.jpg".into(), media_type: "image/jpeg".into(), data: "aGFsbw==".into() };
            Ok(("Screenshot.".into(), Some(shot)))
        })
    }
}

#[tokio::test]
async fn browser_is_free_on_localhost_and_asks_elsewhere() {
    let e = setup("browser").await;
    e.core.set_browser(Arc::new(FakeBrowser(Default::default())));
    let asked = |evs: &[TurnEvent]| evs.iter().filter(|ev| matches!(ev, TurnEvent::Permission { .. })).count();

    let evs = e.turn("cek tampilan").await;
    no_error(&evs);
    assert_eq!(asked(&evs), 0);
    assert!(e.bodies.lock().unwrap().last().unwrap().contains("data:image/jpeg;base64,aGFsbw=="));

    let mut evs = vec![];
    e.core
        .run_turn(&e.s.id, "cek tampilan luar", &[], &Notify::new(), |ev| {
            if let TurnEvent::Permission { request } = &ev {
                e.core.respond_permission(&request.id, Decision::Allow);
            }
            evs.push(ev);
        })
        .await
        .unwrap();
    no_error(&evs);
    assert_eq!(asked(&evs), 2); // membuka, lalu memotret halaman luar
    e.cleanup();
}

#[test]
fn only_this_machine_counts_as_local() {
    use zcode_core::browser::is_local;
    assert!(is_local("http://localhost:3000/a") && is_local("http://127.0.0.1") && is_local("http://[::1]:5173"));
    assert!(!is_local("https://example.com") && !is_local("http://localhost.evil.com"));
    assert!(!is_local("http://evil.com\\.localhost") && !is_local("http://localhost@evil.com"));
}

#[tokio::test]
async fn ask_user_waits_for_the_answer_even_in_bypass() {
    let e = setup("project").await;
    e.core.set_session_permission(&e.s.id, "bypass").unwrap();
    let evs = e.turn_with("tanya dulu", |_, _| Some(Decision::Answer("pakai B".into())), Arc::new(Notify::new())).await;
    no_error(&evs);
    let bodies = e.bodies.lock().unwrap();
    assert!(bodies.last().unwrap().contains("pakai B"), "{}", bodies.last().unwrap());
}

#[tokio::test]
async fn tool_calls_in_one_response_run_at_the_same_time() {
    let e = setup("parallel").await;
    e.core.set_session_permission(&e.s.id, "bypass").unwrap();
    let t = std::time::Instant::now();
    let evs = e.turn("dua paralel").await;
    no_error(&evs);
    assert!(t.elapsed() < std::time::Duration::from_millis(1800), "dua sleep 1 detik harus berjalan bersamaan: {:?}", t.elapsed());
    let msgs = e.core.get_messages(&e.s.id).unwrap();
    let tool = msgs.iter().find(|m| m.role == "tool").unwrap();
    assert_eq!(tool.parts.len(), 2);
    assert_eq!((tool.parts[0]["id"].as_str(), tool.parts[1]["id"].as_str()), (Some("p1"), Some("p2")), "urutan hasil mengikuti urutan panggilan");
    assert!(tool.parts[0]["durationMs"].as_u64().is_some(), "durasi tool harus tersimpan");
    e.cleanup();
}

#[tokio::test]
async fn background_summary_is_swapped_in_when_compaction_is_due() {
    let e = setup("background").await;
    e.core.set_model_window(&e.p.id, "alpha-1", 40000).unwrap();
    e.core.refresh_models(&e.p.id).await.unwrap();
    e.turn("usage-sedang satu").await; // 20000 token: dekat batas kompaksi (27200), ringkasan background dimulai di giliran berikut
    e.turn("usage-sedang dua").await;
    e.turn("usage-tinggi tiga").await; // 30000 token: kompaksi dibutuhkan di giliran berikut
    let evs = e.turn("empat").await;
    no_error(&evs);
    assert_eq!(summaries(&e.core, &e.s.id), 1);
    let bodies = e.bodies.lock().unwrap().clone();
    let summary_requests = bodies.iter().filter(|b| b.contains("<conversation>")).count();
    assert_eq!(summary_requests, 1, "ringkasan sudah dibuat di background, tidak diminta lagi saat kompaksi");
    let last = bodies.last().unwrap();
    assert!(last.contains("most recent messages follow unchanged") && last.contains("empat"), "{last}");
    e.cleanup();
}

#[tokio::test]
async fn stop_ends_a_turn_whose_stream_has_gone_silent() {
    let e = setup("stall").await;
    let cancel = Arc::new(Notify::new());
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        c2.notify_waiters(); // sama seperti tombol Stop di aplikasi
        c2.notify_one();
    });
    let evs = tokio::time::timeout(std::time::Duration::from_secs(5), e.turn_with("macet-diam", |_, _| None, cancel))
        .await
        .expect("Stop harus mengakhiri giliran yang stream-nya diam");
    no_error(&evs);
    e.cleanup();
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_stalls_ends_the_turn_with_an_error_and_keeps_the_partial_thinking() {
    let e = setup("stall-timeout").await;
    let evs = tokio::time::timeout(std::time::Duration::from_secs(600), e.turn("macet-diam")).await.expect("giliran harus berakhir");
    assert!(evs.iter().any(|ev| matches!(ev, TurnEvent::Saved { message } if message.role == "assistant")), "pesan parsial harus sampai ke UI: {evs:?}");
    assert!(errors(&evs).iter().any(|m| m.contains("stalled")), "{evs:?}");
    e.cleanup();
}

#[tokio::test]
async fn suggests_the_next_message_from_the_last_exchange_only() {
    let e = setup("suggest").await;
    e.turn("halo").await;
    e.turn("kabar baru").await;
    let before = e.bodies.lock().unwrap().len();
    let text = e.core.suggest_next(&e.s.id).await.unwrap();
    assert_eq!(text, "Halo dunia", "balasan model dipakai apa adanya sebagai saran");
    let bodies = e.bodies.lock().unwrap().clone();
    assert_eq!(bodies.len(), before + 1);
    let body = bodies.last().unwrap();
    assert!(body.contains("<user>") && body.contains("kabar baru") && !body.contains("\"halo\""), "hanya pertukaran terakhir yang dikirim: {body}");
    e.cleanup();
}
