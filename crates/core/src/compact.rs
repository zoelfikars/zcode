//! Kompaksi context: riwayat dirangkum model menjadi satu pesan `Summary`.
//! Pesan lama tetap tersimpan (dan tampil di UI), tapi tidak lagi dikirim ke model.

use crate::chat::TurnEvent;
use crate::context::estimate_tokens;
use crate::db::Core;
use crate::error::{Error, Result};
use crate::chat::{message_tokens, Conn};
use crate::provider::{self, ChatMessage, Event, Part};
use std::sync::{Arc, Mutex};
use crate::retry::{self, Failure, Request};
use tokio::sync::Notify;

const SUMMARY_SYSTEM: &str = "You write precise handoff summaries of software-engineering conversations so work can \
continue in a fresh context. Be specific and factual; never invent details.";

const SUMMARY_PROMPT: &str = "Summarize the conversation below so that work can continue seamlessly in a new context. \
Cover: the user's goals and constraints; decisions made and why; files read, created or modified and their relevant \
state; commands run and their outcomes; open problems, errors and next steps; the user's preferences. \
If the user's latest request is unfinished, restate it explicitly. Use concise Markdown with short bullet points. \
Output only the summary.";

/// Percakapan terbaru (token) yang dikirim utuh di samping ringkasan.
const KEEP_TOKENS: u32 = 15_000;
/// Ringkasan background mulai sebanyak ini (token) sebelum batas kompaksi, atau setengah jarak ke batas kalau lebih dekat.
const PRECOMPUTE_LEAD: u32 = 60_000;
/// Ekor percakapan sejak titik ringkasan background yang masih diterima, sebagai bagian dari batas kompaksi.
const TAIL_SHARE: f64 = 0.4;
/// Setelah sekian kali gagal, tidak ada ringkasan background baru sampai kompaksi berikutnya.
const MAX_BG_FAILURES: u32 = 2;

/// Ringkasan yang dibuat di background selagi percakapan jalan terus, ditahan sampai kompaksi dibutuhkan.
/// Isinya merangkum semua pesan sebelum `anchor`; pesan sejak `anchor` dikirim utuh di sampingnya.
pub(crate) struct Precomputed {
    anchor: i64,
    model: String,
    slot: Arc<Mutex<Option<std::result::Result<String, String>>>>,
    abort: tokio::task::AbortHandle,
    failures: u32,
}

const SUGGEST_SYSTEM: &str = "You predict the user's next message in a coding-assistant chat. Output ONLY that message: a short, natural \
follow-up request (at most 8 words) in the same language as the user's last message, such as the obvious next step. \
No quotes and no explanation. If there is no clear next step, output nothing.";

const TOOL_RESULT_CAP: usize = 1500;
const ARGS_CAP: usize = 400;

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

/// Ubah riwayat jadi transkrip teks; tool result dipotong, dan bagian tertua dibuang bila melebihi anggaran token.
pub(crate) fn transcript(history: &[ChatMessage], budget_tokens: u32) -> String {
    let mut lines: Vec<String> = Vec::new();
    for m in history {
        match m.role.as_str() {
            "tool" => {
                for p in &m.parts {
                    if let Part::ToolResult { content, is_error, .. } = p {
                        let tag = if *is_error { "TOOL ERROR" } else { "TOOL RESULT" };
                        lines.push(format!("{tag}: {}", clip(content, TOOL_RESULT_CAP)));
                    }
                }
            }
            role => {
                let text = m.joined_text();
                if !text.trim().is_empty() {
                    lines.push(format!("{}: {}", role.to_uppercase(), text.trim()));
                }
                for p in &m.parts {
                    if let Part::ToolCall { name, args, .. } = p {
                        lines.push(format!("ASSISTANT CALLED {name}: {}", clip(&args.to_string(), ARGS_CAP)));
                    }
                }
            }
        }
    }
    let mut dropped = false;
    while lines.len() > 1 && estimate_tokens(&lines.join("\n")) > budget_tokens {
        lines.remove(0);
        dropped = true;
    }
    let body = lines.join("\n\n");
    if dropped {
        format!("[…earlier messages omitted to fit…]\n\n{body}")
    } else {
        body
    }
}

impl Core {
    /// Kompaksi manual (tombol / `/compact`).
    pub async fn compact_session(
        &self,
        session_id: &str,
        cancel: &Notify,
        mut emit: impl FnMut(TurnEvent) + Send,
    ) -> Result<()> {
        emit(TurnEvent::Status { text: "Compacting conversation…".into() });
        match self.compact_inner(session_id, cancel, &mut emit).await {
            Ok(true) => emit(TurnEvent::Done),
            Ok(false) => emit(TurnEvent::Done), // dibatalkan user
            Err(e) => emit(TurnEvent::Error { message: e.to_string() }),
        }
        Ok(())
    }

    /// Kompaksi di tengah giliran, saat model masih mengerjakan sesuatu.
    pub(crate) async fn compact_mid_turn(
        &self,
        session_id: &str,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<bool> {
        self.compact_with(session_id, true, cancel, emit).await
    }

    /// `Ok(true)` = ringkasan tersimpan, `Ok(false)` = dibatalkan.
    pub(crate) async fn compact_inner(
        &self,
        session_id: &str,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<bool> {
        self.compact_with(session_id, false, cancel, emit).await
    }

    /// Perkiraan pesan berikutnya dari user, untuk saran di kotak pesan. Satu panggilan singkat yang hanya melihat
    /// pertukaran terakhir (bukan seluruh riwayat), supaya murah. Kosong kalau tidak ada langkah lanjut yang jelas.
    pub async fn suggest_next(&self, session_id: &str) -> Result<String> {
        let c = self.conn_info(&self.get_session(session_id)?)?;
        let rows = self.history_rows(session_id)?;
        let text_of = |m: &ChatMessage| -> String {
            m.parts.iter().filter_map(|p| if let Part::Text { text } = p { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join("\n")
        };
        let answered = rows.iter().rposition(|(_, m)| m.role == "assistant" && !text_of(m).trim().is_empty()).ok_or_else(|| Error::msg("belum ada jawaban"))?;
        let ask = rows[..answered].iter().rev().find(|(_, m)| m.role == "user" && !text_of(m).trim().is_empty()).map(|(_, m)| text_of(m)).unwrap_or_default();
        let answer: Vec<char> = text_of(&rows[answered].1).chars().collect();
        let prompt = [ChatMessage::text(
            "user",
            &format!("<user>\n{}\n</user>\n<assistant>\n{}\n</assistant>", ask.chars().take(600).collect::<String>(), answer[answer.len().saturating_sub(1500)..].iter().collect::<String>()),
        )];
        let (mut text, never) = (String::new(), Notify::new());
        let mut on = |ev: Event| {
            if let Event::Delta(t) = ev {
                text.push_str(&t);
            }
        };
        let call = provider::stream_chat(&self.http, c.kind, &c.base, &c.key, &c.model, SUGGEST_SYSTEM, &prompt, &[], &never, &mut on);
        tokio::time::timeout(std::time::Duration::from_secs(25), call).await.map_err(|_| Error::msg("saran terlalu lama"))??;
        let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        let line = line.trim_matches(|ch: char| matches!(ch, '"' | '\'' | '`' | '“' | '”')).trim_start_matches("- ");
        Ok(if line.chars().count() > 100 { String::new() } else { line.to_string() })
    }

    /// Pesan commit dari diff, memakai model sesi ini. Tidak masuk riwayat chat.
    pub async fn commit_message(&self, session_id: &str) -> Result<String> {
        let session = self.get_session(session_id)?;
        let c = self.conn_info(&session)?;
        let folder = std::path::PathBuf::from(&session.folder);
        let body = tokio::task::spawn_blocking(move || crate::gitview::pending(&folder)).await.map_err(|e| Error::msg(e.to_string()))??;
        let prompt = [ChatMessage::text("user", &body)];
        let request = Request {
            kind: c.kind,
            base: &c.base,
            key: &c.key,
            model: &c.model,
            system: "Write a git commit message for these changes, in the style of the recent subjects. \
Reply with the message only: a subject line under 72 characters, then an optional short body. No code fences.",
            messages: &prompt,
            tools: &[],
        };
        let attempt = self.stream_retry(&request, &Notify::new(), false, &mut |_| {}).await;
        attempt.result?;
        Ok(attempt.answer.trim().to_string())
    }

    async fn compact_with(
        &self,
        session_id: &str,
        resume: bool,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<bool> {
        let session = self.get_session(session_id)?;
        let c = self.conn_info(&session)?;
        let rows = self.history_rows(session_id)?;
        if rows.len() < 2 {
            return Err(Error::msg("belum ada yang perlu dikompaksi"));
        }
        let window = self.window_for(&c.provider_id, &c.model);
        let held = self.precomputed.lock().expect("precomputed mutex").remove(session_id);
        let (summary, keep_from) = match self.use_precomputed(held, &c, &rows, window, cancel).await {
            Some(Ok(done)) => done,
            Some(Err(())) => return Ok(false), // dibatalkan saat menunggu ringkasan background
            None => {
                // Percakapan terbaru tetap utuh; sisanya dirangkum.
                let at = split_keep(&rows, KEEP_TOKENS);
                let covered: Vec<ChatMessage> = rows[..at.unwrap_or(rows.len())].iter().map(|(_, m)| m.clone()).collect();
                let Some(text) = self.summarize(&c, &covered, window, cancel, emit).await? else { return Ok(false) };
                (text, at.map(|i| rows[i].0))
            }
        };
        let mut parts = vec![Part::Summary { text: summary, keep_from }];
        if resume && keep_from.is_none() {
            // Tampilan hanya melihat ringkasan; model butuh ajakan untuk meneruskan pekerjaan.
            parts.push(Part::Text { text: "Continue the unfinished task from where you left off.".into() });
        }
        self.save(session_id, "user", &parts, emit)?;
        // Usage lama sudah tidak berlaku; bar context kembali ke estimasi sampai respons berikutnya.
        self.conn().execute("UPDATE sessions SET last_input=0, last_output=0 WHERE id=?1", [session_id])?;
        Ok(true)
    }

    /// Minta model merangkum `covered`. `None` kalau dibatalkan.
    async fn summarize(
        &self,
        c: &Conn,
        covered: &[ChatMessage],
        window: u32,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<Option<String>> {
        let mut budget = ((window as f64) * 0.7) as u32;
        // Kalau window ternyata lebih kecil dari perkiraan, permintaan ringkasan pun bisa ditolak:
        // perkecil transkripnya lalu coba lagi.
        let mut shrunk = 0;
        let (res, summary) = loop {
            let prompt = [ChatMessage::text("user", &summary_prompt(covered, budget))];
            let request = Request {
                kind: c.kind,
                base: &c.base,
                key: &c.key,
                model: &c.model,
                system: SUMMARY_SYSTEM,
                messages: &prompt,
                tools: &[],
            };
            let attempt = self.stream_retry(&request, cancel, false, emit).await;
            match attempt.result {
                Ok(res) => break (res, attempt.answer),
                Err(e) if shrunk < 3 && retry::classify(&e) == Failure::Overflow => {
                    shrunk += 1;
                    budget /= 2;
                }
                Err(e) => return Err(e),
            }
        };
        if res.cancelled {
            return Ok(None);
        }
        let summary = summary.trim().to_string();
        if summary.is_empty() {
            return Err(Error::msg("model tidak menghasilkan ringkasan"));
        }
        Ok(Some(summary))
    }

    /// Pakai ringkasan background kalau masih cocok dengan percakapan: titiknya masih ada, modelnya sama, dan
    /// ekornya tidak terlalu panjang. Menunggu kalau masih ditulis. `None` = tidak terpakai (kompaksi biasa),
    /// `Some(Err)` = dibatalkan user selagi menunggu.
    async fn use_precomputed(
        &self,
        held: Option<Precomputed>,
        c: &Conn,
        rows: &[(i64, ChatMessage)],
        window: u32,
        cancel: &Notify,
    ) -> Option<std::result::Result<(String, Option<i64>), ()>> {
        let held = held?;
        let at = rows.iter().position(|(seq, _)| *seq == held.anchor);
        let tail_limit = ((window as f64) * 0.85 * TAIL_SHARE) as u32;
        let usable = at.is_some_and(|i| i > 0 && tail_tokens(&rows[i..]) <= tail_limit) && held.model == format!("{}/{}", c.provider_id, c.model);
        if !usable {
            held.abort.abort();
            return None;
        }
        let wait = async {
            loop {
                if let Some(r) = held.slot.lock().expect("slot mutex").clone() {
                    return r;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        };
        tokio::select! {
            r = wait => r.ok().map(|text| Ok((text, Some(held.anchor)))),
            _ = cancel.notified() => {
                held.abort.abort();
                Some(Err(()))
            }
        }
    }

    /// Mulai merangkum di background begitu context mendekati batas kompaksi, selagi percakapan jalan terus.
    /// Tidak pernah menunggu; hasilnya dipakai `compact_with` kalau kompaksi memang dibutuhkan.
    pub(crate) fn precompute(&self, session_id: &str, c: &Conn, window: u32, limit: u32, used: u32) {
        if used < limit.saturating_sub(PRECOMPUTE_LEAD.min(limit / 2)) {
            return;
        }
        let Ok(rows) = self.history_rows(session_id) else { return };
        let Some(ai) = rows.iter().rposition(|(_, m)| m.role == "assistant").filter(|i| *i > 0) else { return };
        let (anchor, model) = (rows[ai].0, format!("{}/{}", c.provider_id, c.model));
        let tail_limit = ((window as f64) * 0.85 * TAIL_SHARE) as u32;
        let mut map = self.precomputed.lock().expect("precomputed mutex");
        let mut failures = 0;
        if let Some(mut held) = map.remove(session_id) {
            let failed = matches!(*held.slot.lock().expect("slot mutex"), Some(Err(_)));
            failures = held.failures + failed as u32;
            let at = rows.iter().position(|(seq, _)| *seq == held.anchor);
            if at.is_some_and(|i| tail_tokens(&rows[i..]) <= tail_limit) && held.model == model && !failed {
                map.insert(session_id.into(), held);
                return;
            }
            held.abort.abort();
            // Merangkum sampai titik yang sama lagi akan mengulang permintaan yang sama.
            if at.is_some() && (held.anchor == anchor || failures >= MAX_BG_FAILURES) {
                held.failures = failures;
                map.insert(session_id.into(), held);
                return;
            }
        }
        let covered: Vec<ChatMessage> = rows[..ai].iter().map(|(_, m)| m.clone()).collect();
        let slot: Arc<Mutex<Option<std::result::Result<String, String>>>> = Default::default();
        let (http, conn, done) = (self.http.clone(), c.clone(), slot.clone());
        let task = tokio::spawn(async move {
            let prompt = [ChatMessage::text("user", &summary_prompt(&covered, ((window as f64) * 0.7) as u32))];
            let mut text = String::new();
            let r = provider::stream_chat(&http, conn.kind, &conn.base, &conn.key, &conn.model, SUMMARY_SYSTEM, &prompt, &[], &Notify::new(), &mut |ev| {
                if let Event::Delta(t) = ev {
                    text.push_str(&t);
                }
            })
            .await;
            *done.lock().expect("slot mutex") = Some(match r {
                Ok(_) if !text.trim().is_empty() => Ok(text.trim().to_string()),
                Ok(_) => Err("model tidak menghasilkan ringkasan".to_string()),
                Err(e) => Err(e.to_string()),
            });
        });
        map.insert(session_id.into(), Precomputed { anchor, model, slot, abort: task.abort_handle(), failures });
    }
}

fn summary_prompt(covered: &[ChatMessage], budget: u32) -> String {
    format!("{SUMMARY_PROMPT}\n\n<conversation>\n{}\n</conversation>", transcript(covered, budget))
}

fn tail_tokens(rows: &[(i64, ChatMessage)]) -> u32 {
    rows.iter().map(|(_, m)| message_tokens(m)).sum()
}

/// Indeks pesan pertama yang dipertahankan utuh: awal pertukaran (pesan user) paling awal yang beserta semua
/// sesudahnya masih muat dalam `keep` token. `None` kalau pertukaran terbaru saja sudah lebih besar dari itu.
fn split_keep(rows: &[(i64, ChatMessage)], keep: u32) -> Option<usize> {
    let starts_exchange = |m: &ChatMessage| {
        m.role == "user" && m.parts.iter().any(|p| matches!(p, Part::Text { .. } | Part::File { .. } | Part::Image { .. }))
    };
    let (mut sum, mut at) = (0, None);
    for (i, (_, m)) in rows.iter().enumerate().rev() {
        sum += message_tokens(m);
        if sum > keep {
            break;
        }
        if i > 0 && starts_exchange(m) {
            at = Some(i);
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn msg(role: &str, text: &str) -> ChatMessage {
        ChatMessage::text(role, text)
    }

    #[test]
    fn split_keeps_the_newest_exchanges_that_fit() {
        let big = "x".repeat(40_000); // sekitar 10k token
        let rows: Vec<(i64, ChatMessage)> = vec![
            (1, msg("user", "lama")),
            (2, msg("assistant", &big)),
            (3, msg("user", "baru")),
            (4, msg("assistant", "jawab")),
        ];
        assert_eq!(split_keep(&rows, 15_000), Some(2), "dua pertukaran terbaru muat; yang paling tua dirangkum");
        assert_eq!(split_keep(&rows, 10), None, "pertukaran terbaru saja sudah lebih besar dari batas");
        let one: Vec<(i64, ChatMessage)> = vec![(1, msg("user", "a")), (2, msg("assistant", "b"))];
        assert_eq!(split_keep(&one, 15_000), None, "tidak ada yang tersisa untuk dirangkum");
    }

    #[test]
    fn transcript_clips_results_and_drops_oldest_when_over_budget() {
        let mut h = vec![ChatMessage::text("user", "pertama-tua")];
        h.push(ChatMessage {
            role: "assistant".into(),
            parts: vec![Part::ToolCall { id: "1".into(), name: "read".into(), args: json!({"path": "a"}) }],
        });
        h.push(ChatMessage {
            role: "tool".into(),
            parts: vec![Part::ToolResult { id: "1".into(), content: "x".repeat(10_000), is_error: false, duration_ms: None }],
        });
        h.push(ChatMessage::text("user", "terakhir-baru"));
        let t = transcript(&h, 100_000);
        assert!(t.contains("ASSISTANT CALLED read") && t.len() < 3000, "tool result harus dipotong");
        let small = transcript(&h, 50);
        assert!(small.contains("terakhir-baru") && !small.contains("pertama-tua") && small.contains("omitted"));
    }
}
