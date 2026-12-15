//! Satu giliran chat: simpan pesan user, stream jawaban, simpan hasil + usage.

use crate::context::estimate_tokens;
use crate::db::Core;
use crate::error::{Error, Result};
use crate::provider::{self, ChatMessage, Event};
use crate::types::*;
use crate::{instructions, secrets};
use rusqlite::params;
use serde::Serialize;
use std::path::Path;
use tokio::sync::Notify;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TurnEvent {
    /// Pesan user sudah tersimpan.
    UserMessage { message: Message },
    Delta { text: String },
    Usage { input: u32, output: u32 },
    Done { message: Option<Message> },
    Error { message: String },
}

const BASE_PROMPT: &str = "You are zcode, a helpful AI assistant for software projects. \
Answer concisely and use Markdown for formatting. Follow the project instructions below when present.";

pub fn build_system(folder: &str, files: &[InstructionFile]) -> String {
    let mut s = format!("{BASE_PROMPT}\n\nWorking directory: {folder}\nPlatform: {}\n", std::env::consts::OS);
    for f in files {
        s.push_str(&format!("\n--- Instructions from {} ---\n{}\n", f.path, f.content.trim()));
    }
    s
}

impl Core {
    pub async fn run_turn(
        &self,
        session_id: &str,
        text: &str,
        cancel: &Notify,
        mut emit: impl FnMut(TurnEvent) + Send,
    ) -> Result<()> {
        match self.run_turn_inner(session_id, text, cancel, &mut emit).await {
            Ok(()) => Ok(()),
            Err(e) => {
                emit(TurnEvent::Error { message: e.to_string() });
                Ok(())
            }
        }
    }

    async fn run_turn_inner(
        &self,
        session_id: &str,
        text: &str,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::msg("pesan kosong"));
        }
        let session = self.get_session(session_id)?;
        let (Some(pid), Some(model)) = (session.provider_id.clone(), session.model.clone()) else {
            return Err(Error::msg("pilih provider dan model dulu"));
        };
        let (kind, base): (String, String) = self.conn().query_row(
            "SELECT kind, base_url FROM providers WHERE id=?1",
            [&pid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let kind = Kind::parse(&kind)?;
        let key = secrets::get(&pid)?.unwrap_or_default();

        let user_msg = self.insert_message(session_id, "user", text)?;
        emit(TurnEvent::UserMessage { message: user_msg });
        if session.title == "New chat" {
            let t: String = text.lines().next().unwrap_or(text).chars().take(48).collect();
            self.rename_session(session_id, &t)?;
        }

        let history: Vec<ChatMessage> = self
            .get_messages(session_id)?
            .into_iter()
            .map(|m| ChatMessage { role: m.role, content: m.text })
            .collect();
        let files = instructions::load(Path::new(&session.folder));
        let system = build_system(&session.folder, &files);

        let mut answer = String::new();
        let mut usage: Option<(u32, u32)> = None;
        let result = provider::stream_chat(
            &self.http,
            kind,
            &base,
            &key,
            &model,
            &system,
            &history,
            cancel,
            &mut |ev| match ev {
                Event::Delta(t) => {
                    answer.push_str(&t);
                    emit(TurnEvent::Delta { text: t });
                }
                Event::Usage { input, output } => {
                    usage = Some((input, output));
                    emit(TurnEvent::Usage { input, output });
                }
            },
        )
        .await;

        // Simpan apa pun yang sudah diterima, termasuk saat error di tengah atau dibatalkan.
        let saved = if answer.is_empty() { None } else { Some(self.insert_message(session_id, "assistant", &answer)?) };
        if let Some((i, o)) = usage {
            self.conn().execute(
                "UPDATE sessions SET last_input=?2, last_output=?3 WHERE id=?1",
                params![session_id, i, o],
            )?;
        }
        result?;
        emit(TurnEvent::Done { message: saved });
        Ok(())
    }

    pub fn context_usage(&self, session_id: &str) -> Result<ContextUsage> {
        let s = self.get_session(session_id)?;
        let (last_in, last_out): (u32, u32) = self.conn().query_row(
            "SELECT last_input, last_output FROM sessions WHERE id=?1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let files = instructions::load(Path::new(&s.folder));
        let info: Vec<InstructionInfo> = files
            .iter()
            .map(|f| InstructionInfo { path: f.path.clone(), scope: f.scope.clone(), tokens: estimate_tokens(&f.content) })
            .collect();
        let instruction_tokens: u32 = info.iter().map(|i| i.tokens).sum();
        let system_tokens = estimate_tokens(&build_system(&s.folder, &[]));
        let message_tokens: u32 = self.get_messages(session_id)?.iter().map(|m| estimate_tokens(&m.text) + 4).sum();
        let estimated = system_tokens + instruction_tokens + message_tokens;
        let window = match (&s.provider_id, &s.model) {
            (Some(p), Some(m)) => self.window_for(p, m),
            _ => crate::context::DEFAULT_WINDOW,
        };
        // Setelah satu giliran selesai, usage API = isi context saat ini (input + jawaban).
        let (used, exact) = if last_in > 0 { (last_in + last_out, true) } else { (estimated, false) };
        Ok(ContextUsage { window, used, exact, system_tokens, instruction_tokens, message_tokens, instructions: info })
    }
}
