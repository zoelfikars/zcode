//! Satu giliran chat = loop agent: stream jawaban, kalau model memanggil tool maka jalankan,
//! kirim hasilnya balik, ulangi sampai model selesai (atau dibatalkan / kena batas langkah).

use crate::context::estimate_tokens;
use crate::db::Core;
use crate::error::{Error, Result};
use crate::provider::{self, ChatMessage, Event, Part};
use crate::tools;
use crate::types::*;
use crate::{instructions, secrets};
use rusqlite::params;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tokio::sync::Notify;

/// Batas putaran model↔tool dalam satu giliran, supaya loop tidak liar.
const MAX_STEPS: usize = 25;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TurnEvent {
    /// Sebuah pesan (user, assistant, atau tool) sudah tersimpan.
    Saved { message: Message },
    /// Potongan teks jawaban yang sedang mengalir.
    Delta { text: String },
    Usage { input: u32, output: u32 },
    Done,
    Error { message: String },
}

const BASE_PROMPT: &str = "You are zcode, a helpful AI assistant for software projects. \
Answer concisely and use Markdown for formatting. Follow the project instructions below when present.";

const TOOLS_PROMPT: &str = "You can explore the project with the read, glob and grep tools. \
Paths are relative to the working directory. Prefer grep/glob to find things instead of guessing paths, \
and read a file before making claims about its contents. You cannot modify files yet.";

pub fn build_system(folder: &str, files: &[InstructionFile], tools_on: bool) -> String {
    let mut s = format!("{BASE_PROMPT}\n\nWorking directory: {folder}\nPlatform: {}\n", std::env::consts::OS);
    if tools_on {
        s.push('\n');
        s.push_str(TOOLS_PROMPT);
        s.push('\n');
    }
    for f in files {
        s.push_str(&format!("\n--- Instructions from {} ---\n{}\n", f.path, f.content.trim()));
    }
    s
}

fn message_tokens(m: &ChatMessage) -> u32 {
    4 + m
        .parts
        .iter()
        .map(|p| match p {
            Part::Text { text } => estimate_tokens(text),
            Part::ToolCall { name, args, .. } => estimate_tokens(name) + estimate_tokens(&args.to_string()),
            Part::ToolResult { content, .. } => estimate_tokens(content),
        })
        .sum::<u32>()
}

fn tools_tokens() -> u32 {
    tools::definitions()
        .iter()
        .map(|t| estimate_tokens(t.name) + estimate_tokens(t.description) + estimate_tokens(&t.schema.to_string()))
        .sum()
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
            Ok(()) => emit(TurnEvent::Done),
            Err(e) => emit(TurnEvent::Error { message: e.to_string() }),
        }
        Ok(())
    }

    fn save(&self, session_id: &str, role: &str, parts: &[Part], emit: &mut (impl FnMut(TurnEvent) + Send)) -> Result<()> {
        let message = self.insert_message(session_id, role, parts)?;
        emit(TurnEvent::Saved { message });
        Ok(())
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

        self.save(session_id, "user", &[Part::Text { text: text.into() }], emit)?;
        if session.title == "New chat" {
            let t: String = text.lines().next().unwrap_or(text).chars().take(48).collect();
            self.rename_session(session_id, &t)?;
        }

        let tools_on = session.tools;
        let defs = if tools_on { tools::definitions() } else { vec![] };
        let files = instructions::load(Path::new(&session.folder));
        let system = build_system(&session.folder, &files, tools_on);
        let folder = PathBuf::from(&session.folder);

        for step in 0..MAX_STEPS {
            let history = self.history(session_id, tools_on)?;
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
                &defs,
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

            // Simpan apa pun yang sudah diterima, juga saat error di tengah stream atau dibatalkan.
            let (calls, cancelled, err) = match result {
                Ok(r) => (r.calls, r.cancelled, None),
                Err(e) => (vec![], false, Some(e)),
            };
            let mut parts: Vec<Part> = Vec::new();
            if !answer.is_empty() {
                parts.push(Part::Text { text: answer });
            }
            for c in &calls {
                parts.push(Part::ToolCall { id: c.id.clone(), name: c.name.clone(), args: c.args.clone() });
            }
            if !parts.is_empty() {
                self.save(session_id, "assistant", &parts, emit)?;
            }
            if let Some((i, o)) = usage {
                self.conn().execute(
                    "UPDATE sessions SET last_input=?2, last_output=?3 WHERE id=?1",
                    params![session_id, i, o],
                )?;
            }
            if let Some(e) = err {
                return Err(e);
            }
            if cancelled || calls.is_empty() {
                return Ok(());
            }

            // Jalankan tool satu per satu. Kalau dibatalkan di tengah, sisanya diberi hasil "Cancelled".
            let mut results: Vec<Part> = Vec::with_capacity(calls.len());
            let mut stopped = false;
            for c in calls {
                let (content, is_error) = if stopped {
                    ("Cancelled by user.".to_string(), true)
                } else {
                    let (f, n, a) = (folder.clone(), c.name.clone(), c.args.clone());
                    let job = tokio::task::spawn_blocking(move || tools::execute(&f, &n, &a).map_err(|e| e.to_string()));
                    tokio::select! {
                        r = job => match r {
                            Ok(Ok(out)) => (out, false),
                            Ok(Err(e)) => (format!("Error: {e}"), true),
                            Err(e) => (format!("Error: tool crashed: {e}"), true),
                        },
                        _ = cancel.notified() => { stopped = true; ("Cancelled by user.".to_string(), true) }
                    }
                };
                results.push(Part::ToolResult { id: c.id, content, is_error });
            }
            self.save(session_id, "tool", &results, emit)?;
            if stopped {
                return Ok(());
            }
            if step + 1 == MAX_STEPS {
                return Err(Error::msg(format!("berhenti: mencapai batas {MAX_STEPS} langkah tool dalam satu giliran")));
            }
        }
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
        let system_tokens = estimate_tokens(&build_system(&s.folder, &[], s.tools));
        let tool_tokens = if s.tools { tools_tokens() } else { 0 };
        let message_tokens: u32 = self.history(session_id, s.tools)?.iter().map(message_tokens).sum();
        let estimated = system_tokens + instruction_tokens + tool_tokens + message_tokens;
        let window = match (&s.provider_id, &s.model) {
            (Some(p), Some(m)) => self.window_for(p, m),
            _ => crate::context::DEFAULT_WINDOW,
        };
        // Setelah satu giliran selesai, usage API = isi context saat ini (input + jawaban).
        let (used, exact) = if last_in > 0 { (last_in + last_out, true) } else { (estimated, false) };
        Ok(ContextUsage {
            window,
            used,
            exact,
            system_tokens,
            instruction_tokens,
            tool_tokens,
            message_tokens,
            instructions: info,
        })
    }
}
