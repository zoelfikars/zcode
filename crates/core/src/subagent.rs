//! Subagent (tool `task`): model menyerahkan riset ke agen terpisah dengan context kosong. Hanya
//! laporan akhirnya yang masuk ke percakapan, jadi hasil baca file yang banyak tidak memenuhi context.
//!
//! Subagent hanya boleh membaca (read, glob, grep, skill): tidak ada izin, tidak ada perubahan file.

use crate::chat::TurnEvent;
use crate::provider::{ChatMessage, Part};
use crate::retry::Request;
use crate::skills::{self, Skill};
use crate::tools::{self, ToolDef};
use crate::types::Kind;
use crate::Core;
use serde_json::{Value, json};
use std::path::Path;
use tokio::sync::Notify;

const WRAP_UP: &str = "\n\n[Budget almost exhausted: stop using tools and report what you found now.]";

pub(crate) fn definition() -> ToolDef {
    ToolDef {
        name: "task".into(),
        description: "Hand a research task to a subagent that works in its own fresh context and returns only a \
report. Use it for broad searches or questions that need reading many files. It can only read (read, glob, grep); \
it cannot edit files or run commands, and it does not see this conversation, so put everything it needs in `prompt`."
            .into(),
        schema: json!({
            "type": "object",
            "properties": {
                "description": {"type": "string", "description": "Short label, 3-6 words"},
                "prompt": {"type": "string", "description": "The full task, including what the report should contain"}
            },
            "required": ["prompt"]
        }),
    }
}

pub(crate) struct Job<'a> {
    pub kind: Kind,
    pub base: &'a str,
    pub key: &'a str,
    pub model: &'a str,
    pub window: u32,
    pub folder: &'a Path,
    pub skills: &'a [Skill],
}

impl Core {
    /// `(laporan, is_error, dibatalkan)`.
    pub(crate) async fn run_subagent(
        &self,
        job: Job<'_>,
        args: &Value,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> (String, bool, bool) {
        let prompt = args["prompt"].as_str().unwrap_or("").trim();
        if prompt.is_empty() {
            return ("Error: prompt is empty".into(), true, false);
        }
        let label = args["description"].as_str().unwrap_or("research");
        let system = format!(
            "You are a research subagent of zcode. Working directory: {}. You can only read (read, glob, grep); never \
claim to have changed or run anything. Investigate, then reply with a concise, factual report that answers the task, \
citing file paths and line numbers. Your reply is all the caller sees.\n{}",
            job.folder.display(),
            skills::prompt(job.skills)
        );
        let mut defs: Vec<ToolDef> =
            tools::definitions().into_iter().filter(|d| !tools::needs_permission(&d.name) && d.name != "update_plan").collect();
        if !job.skills.is_empty() {
            defs.push(skills::definition());
        }
        let mut history = vec![ChatMessage::text("user", prompt)];

        let max_steps = self.max_steps();
        for step in 0..max_steps {
            emit(TurnEvent::Status { text: format!("Subagent: {label} (step {})…", step + 1) });
            let request = Request {
                kind: job.kind,
                base: job.base,
                key: job.key,
                model: job.model,
                system: &system,
                messages: &history,
                tools: &defs,
            };
            let attempt = self.stream_retry(&request, cancel, false, emit).await;
            let calls = match attempt.result {
                Ok(r) if r.cancelled => return ("Cancelled by user.".into(), true, true),
                Ok(r) => r.calls,
                Err(e) => return (format!("Error: subagent failed: {e}"), true, false),
            };
            if calls.is_empty() {
                let report = attempt.answer.trim().to_string();
                return if report.is_empty() {
                    ("Error: subagent returned an empty report".into(), true, false)
                } else {
                    (report, false, false)
                };
            }

            let mut parts = vec![];
            if !attempt.answer.is_empty() {
                parts.push(Part::Text { text: attempt.answer });
            }
            for c in &calls {
                parts.push(Part::ToolCall { id: c.id.clone(), name: c.name.clone(), args: c.args.clone() });
            }
            history.push(ChatMessage { role: "assistant".into(), parts });

            let nearly_full = attempt.usage.is_some_and(|(input, _)| input > job.window / 4 * 3);
            let (mut results, mut images) = (vec![], vec![]);
            for (i, call) in calls.iter().enumerate() {
                // Dicek di sini, bukan cuma lewat daftar tool: model bisa saja memanggil tool lain.
                let (mut content, is_error) = if call.name == "skill" {
                    match skills::run(job.skills, &call.args) {
                        Ok(text) => (text, false),
                        Err(e) => (format!("Error: {e}"), true),
                    }
                } else if matches!(call.name.as_str(), "read" | "glob" | "grep") {
                    let (out, is_error, cancelled) = crate::chat::exec_tool(job.folder, call, cancel).await;
                    if cancelled {
                        return (out, true, true);
                    }
                    (out, is_error)
                } else {
                    (format!("Error: {} is not available to a subagent", call.name), true)
                };
                if i + 1 == calls.len() && (nearly_full || step + 2 >= max_steps) {
                    content.push_str(WRAP_UP);
                }
                if !is_error {
                    images.extend(tools::image_of(job.folder, &call.name, &call.args));
                }
                results.push(Part::ToolResult { id: call.id.clone(), content, is_error, duration_ms: None });
            }
            results.append(&mut images);
            history.push(ChatMessage { role: "tool".into(), parts: results });
            crate::chat::limit_images(&mut history, self.max_images());
        }
        ("Error: subagent reached its step limit without a report".into(), true, false)
    }
}
