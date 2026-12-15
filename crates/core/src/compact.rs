//! Kompaksi context: riwayat dirangkum model menjadi satu pesan `Summary`.
//! Pesan lama tetap tersimpan (dan tampil di UI), tapi tidak lagi dikirim ke model.

use crate::chat::TurnEvent;
use crate::context::estimate_tokens;
use crate::db::Core;
use crate::error::{Error, Result};
use crate::provider::{self, ChatMessage, Event, Part};
use tokio::sync::Notify;

const SUMMARY_SYSTEM: &str = "You write precise handoff summaries of software-engineering conversations so work can \
continue in a fresh context. Be specific and factual; never invent details.";

const SUMMARY_PROMPT: &str = "Summarize the conversation below so that work can continue seamlessly in a new context. \
Cover: the user's goals and constraints; decisions made and why; files read, created or modified and their relevant \
state; commands run and their outcomes; open problems, errors and next steps; the user's preferences. \
If the user's latest request is unfinished, restate it explicitly. Use concise Markdown with short bullet points. \
Output only the summary.";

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

    /// `Ok(true)` = ringkasan tersimpan, `Ok(false)` = dibatalkan.
    pub(crate) async fn compact_inner(
        &self,
        session_id: &str,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<bool> {
        let session = self.get_session(session_id)?;
        let c = self.conn_info(&session)?;
        let history = self.history(session_id, true)?;
        if history.len() < 2 {
            return Err(Error::msg("belum ada yang perlu dikompaksi"));
        }
        let window = self.window_for(&c.provider_id, &c.model);
        let budget = ((window as f64) * 0.7) as u32;
        let body = transcript(&history, budget);
        let prompt = format!("{SUMMARY_PROMPT}\n\n<conversation>\n{body}\n</conversation>");

        let mut summary = String::new();
        let res = provider::stream_chat(
            &self.http,
            c.kind,
            &c.base,
            &c.key,
            &c.model,
            SUMMARY_SYSTEM,
            &[ChatMessage::text("user", &prompt)],
            &[],
            cancel,
            &mut |ev| {
                if let Event::Delta(t) = ev {
                    summary.push_str(&t);
                }
            },
        )
        .await?;
        if res.cancelled {
            return Ok(false);
        }
        let summary = summary.trim().to_string();
        if summary.is_empty() {
            return Err(Error::msg("model tidak menghasilkan ringkasan"));
        }
        self.save(session_id, "user", &[Part::Summary { text: summary }], emit)?;
        // Usage lama sudah tidak berlaku; bar context kembali ke estimasi sampai respons berikutnya.
        self.conn().execute("UPDATE sessions SET last_input=0, last_output=0 WHERE id=?1", [session_id])?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn transcript_clips_results_and_drops_oldest_when_over_budget() {
        let mut h = vec![ChatMessage::text("user", "pertama-tua")];
        h.push(ChatMessage {
            role: "assistant".into(),
            parts: vec![Part::ToolCall { id: "1".into(), name: "read".into(), args: json!({"path": "a"}) }],
        });
        h.push(ChatMessage {
            role: "tool".into(),
            parts: vec![Part::ToolResult { id: "1".into(), content: "x".repeat(10_000), is_error: false }],
        });
        h.push(ChatMessage::text("user", "terakhir-baru"));
        let t = transcript(&h, 100_000);
        assert!(t.contains("ASSISTANT CALLED read") && t.len() < 3000, "tool result harus dipotong");
        let small = transcript(&h, 50);
        assert!(small.contains("terakhir-baru") && !small.contains("pertama-tua") && small.contains("omitted"));
    }
}
