//! Satu giliran chat = loop agent: stream jawaban, kalau model memanggil tool maka (minta izin lalu)
//! jalankan, kirim hasilnya balik, ulangi sampai model selesai, dibatalkan, atau kena batas langkah.

use crate::ask;
use crate::browser;
use crate::skills;
use crate::subagent::{self, Job};
use crate::paste::{self, Pasted};
use crate::retry::{self, Attempt, Failure, Request};
use crate::context::{estimate_tokens, DEFAULT_WINDOW};
use crate::db::{new_id, Core};
use crate::error::{Error, Result};
use crate::provider::{ChatMessage, Part, ToolCall};
use crate::tools;
use crate::types::*;
use crate::{instructions, secrets, web};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::sync::{oneshot, Notify};

/// Batas putaran model↔tool dalam satu giliran, supaya loop tidak liar.
/// Kompaksi otomatis dijalankan sebelum giliran baru kalau context sudah segini penuh.
const MAX_TURN_COMPACTIONS: u32 = 3;
pub const AUTO_COMPACT_RATIO: f64 = 0.85;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Izinkan tool ini untuk sisa sesi (hanya di memori).
    Always,
    Deny,
    Cancelled,
    /// Jawaban untuk `ask_user`.
    Answer(String),
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    pub id: String,
    pub tool_call_id: String,
    pub tool: String,
    pub args: Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum TurnEvent {
    /// Sebuah pesan (user, assistant, tool, atau ringkasan) sudah tersimpan.
    Saved { message: Message },
    /// Potongan teks jawaban yang sedang mengalir.
    Delta { text: String },
    /// Potongan penalaran model (ditampilkan terpisah dari jawaban).
    Reasoning { text: String },
    Usage { input: u32, output: u32 },
    /// Menunggu keputusan user (jawab lewat `Core::respond_permission`).
    Permission { request: PermissionRequest },
    /// Info proses singkat untuk ditampilkan, mis. "Compacting…".
    Status { text: String },
    Done,
    Error { message: String },
}

const BASE_PROMPT: &str = "You are zcode, a helpful AI assistant for software projects. \
Answer concisely and use Markdown for formatting. Follow the project instructions below when present.";

const TOOLS_PROMPT: &str = "You can work on the project with these tools: read, glob, grep (read-only) and \
edit, write, bash (they change things and may require the user's permission). Paths are relative to the working directory. \
Prefer grep/glob to find things instead of guessing paths, and read a file before editing it. \
Prefer edit over rewriting a whole file with write. If the user denies an action, do not retry it; \
explain what you wanted to do and ask how to proceed. Keep shell commands non-interactive. For work with several steps, keep a short checklist with update_plan.";

const CHAT_PROMPT: &str = "You are zcode, a helpful AI assistant. Answer concisely and use Markdown for formatting.";
const CHAT_WEB_PROMPT: &str = " You can search and read the web with web_search and web_fetch; use them for recent or \
uncertain facts and cite the URLs you used.";

/// Ditambahkan ke system prompt saat mode "plan": riset & rencanakan saja, jangan ubah apa pun.
const PLAN_PROMPT: &str = "\nPlan mode is active: you are in research and planning mode, NOT in execution mode. \
Do NOT modify anything: edit, write and bash are blocked (only read, glob and grep work). \
Explore the project, think through the problem step by step, then present a clear step-by-step plan with the \
files and changes involved. End by asking the user to review the plan and switch out of plan mode when they \
want you to execute it.";

/// `folder = None` untuk chat biasa: prompt polos tanpa folder, tools, atau instruksi project.
pub fn build_system(folder: Option<&str>, files: &[InstructionFile], tools_on: bool) -> String {
    build_system_with(folder, files, tools_on, false)
}

fn build_system_with(folder: Option<&str>, files: &[InstructionFile], tools_on: bool, plan: bool) -> String {
    // di chat biasa `tools_on` hanya berarti tool web
    let Some(folder) = folder else { return format!("{CHAT_PROMPT}{}", if tools_on { CHAT_WEB_PROMPT } else { "" }) };
    if let Some(r) = crate::ssh::Remote::parse(folder) {
        let mut s = format!(
            "{BASE_PROMPT}\n\nWorking directory: {} (on the remote server {}, reached over SSH)\n\
Platform: Unix\nShell for bash tool: sh\n",
            r.path, r.target
        );
        push_rules(&mut s, files, tools_on, plan);
        return s;
    }
    let shell = if cfg!(windows) { "PowerShell" } else { "sh" };
    let mut s = format!(
        "{BASE_PROMPT}\n\nWorking directory: {folder}\nPlatform: {}\nShell for bash tool: {shell}\n",
        std::env::consts::OS
    );
    push_rules(&mut s, files, tools_on, plan);
    s
}

fn push_rules(s: &mut String, files: &[InstructionFile], tools_on: bool, plan: bool) {
    if tools_on {
        s.push('\n');
        s.push_str(TOOLS_PROMPT);
        s.push('\n');
    }
    if plan {
        s.push('\n');
        s.push_str(PLAN_PROMPT);
        s.push('\n');
    }
    for f in files {
        s.push_str(&format!("\n--- Instructions from {} ---\n{}\n", f.path, f.content.trim()));
    }
}

/// Sebagian provider membatasi jumlah gambar per request: kiriman user didahulukan, lalu yang terbaru.
/// Hanya request yang dipangkas; riwayat tersimpan tetap utuh.
pub(crate) fn limit_images(history: &mut [ChatMessage], mut left: usize) {
    for own in [true, false] {
        for m in history.iter_mut().rev().filter(|m| (m.role == "user") == own) {
            for p in m.parts.iter_mut().rev() {
                if matches!(p, Part::Image { .. }) {
                    match left.checked_sub(1) {
                        Some(n) => left = n,
                        None => *p = Part::Text { text: "[image omitted]".into() },
                    }
                }
            }
        }
    }
}

pub(crate) fn message_tokens(m: &ChatMessage) -> u32 {
    4 + m
        .parts
        .iter()
        .map(|p| match p {
            Part::Text { text } | Part::Summary { text } => estimate_tokens(text),
            Part::File { path, content, .. } => estimate_tokens(path) + estimate_tokens(content),
            Part::Image { .. } => 1500, // perkiraan kasar; angka pastinya datang dari usage provider
            Part::ToolCall { name, args, .. } => estimate_tokens(name) + estimate_tokens(&args.to_string()),
            Part::ToolResult { content, .. } => estimate_tokens(content),
            Part::Thinking { .. } => 0,
        })
        .sum::<u32>()
}

fn tools_tokens() -> u32 {
    defs_tokens(tools::definitions().into_iter().chain(web::definitions()).chain([ask::definition(), subagent::definition(), skills::definition()]))
}

fn defs_tokens(defs: impl IntoIterator<Item = tools::ToolDef>) -> u32 {
    defs.into_iter().map(|t| estimate_tokens(&t.name) + estimate_tokens(&t.description) + estimate_tokens(&t.schema.to_string())).sum()
}

pub(crate) struct Conn {
    pub kind: Kind,
    pub base: String,
    pub key: String,
    pub model: String,
    pub provider_id: String,
}

pub(crate) async fn exec_tool(folder: &Path, c: &ToolCall, cancel: &Notify) -> (String, bool, bool) {
    if c.name == "bash" {
        let o = tools::run_bash(folder, &c.args, cancel).await;
        return (o.text, o.is_error, o.cancelled);
    }
    let (f, n, a) = (folder.to_path_buf(), c.name.clone(), c.args.clone());
    let job = tokio::task::spawn_blocking(move || tools::execute(&f, &n, &a).map_err(|e| e.to_string()));
    tokio::select! {
        r = job => match r {
            Ok(Ok(out)) => (out, false, false),
            Ok(Err(e)) => (format!("Error: {e}"), true, false),
            Err(e) => (format!("Error: tool crashed: {e}"), true, false),
        },
        _ = cancel.notified() => ("Cancelled by user.".to_string(), true, true),
    }
}

impl Core {
    /// Jawab permintaan izin dari UI. Id yang sudah tidak berlaku diabaikan.
    pub fn respond_permission(&self, request_id: &str, decision: Decision) {
        if let Some(tx) = self.pending.lock().expect("pending mutex").remove(request_id) {
            let _ = tx.send(decision);
        }
    }

    /// Cabut semua "always allow" untuk sesi ini.
    pub fn reset_permissions(&self, session_id: &str) {
        self.always.lock().expect("always mutex").remove(session_id);
    }

    fn auto_allowed(&self, session_id: &str, tool: &str) -> Result<bool> {
        let mode = self.get_session(session_id)?.permission;
        let by_mode = match mode.as_str() {
            // plan: tidak ada yang jalan otomatis; semua tool pengubah juga diblokir di bawah
            "bypass" => true,
            "accept_edits" => tools::is_edit(tool),
            _ => false,
        };
        let always = self.always.lock().expect("always mutex").get(session_id).is_some_and(|s| s.contains(tool));
        Ok(by_mode || always)
    }

    /// Mode "plan": tool pengubah file/perintah diblokir, bukan ditanyakan.
    fn plan_blocked(&self, session_id: &str, tool: &str) -> Result<bool> {
        Ok(self.get_session(session_id)?.permission == "plan" && tools::is_mutating(tool))
    }

    async fn ask(
        &self,
        session_id: &str,
        call: &ToolCall,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Decision {
        let id = new_id();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().expect("pending mutex").insert(id.clone(), tx);
        emit(TurnEvent::Permission {
            request: PermissionRequest {
                id: id.clone(),
                tool_call_id: call.id.clone(),
                tool: call.name.clone(),
                args: call.args.clone(),
            },
        });
        let d = tokio::select! {
            r = rx => r.unwrap_or(Decision::Deny),
            _ = cancel.notified() => Decision::Cancelled,
        };
        self.pending.lock().expect("pending mutex").remove(&id);
        if d == Decision::Always {
            self.always.lock().expect("always mutex").entry(session_id.into()).or_default().insert(call.name.clone());
        }
        d
    }

    pub(crate) fn conn_info(&self, s: &Session) -> Result<Conn> {
        let (Some(pid), Some(model)) = (s.provider_id.clone(), s.model.clone()) else {
            return Err(Error::msg("pilih provider dan model dulu"));
        };
        let (kind, base): (String, String) = self.conn().query_row(
            "SELECT kind, base_url FROM providers WHERE id=?1",
            [&pid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let key = secrets::get(&pid)?.unwrap_or_default();
        Ok(Conn { kind: Kind::parse(&kind)?, base, key, model, provider_id: pid })
    }

    pub(crate) fn save(
        &self,
        session_id: &str,
        role: &str,
        parts: &[Part],
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<()> {
        let message = self.insert_message(session_id, role, parts)?;
        emit(TurnEvent::Saved { message });
        Ok(())
    }

    pub async fn run_turn(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[String],
        cancel: &Notify,
        emit: impl FnMut(TurnEvent) + Send,
    ) -> Result<()> {
        self.run_turn_with(session_id, text, attachments, &[], cancel, emit).await
    }

    /// Seperti `run_turn`, plus gambar / file teks yang ditempel user.
    pub async fn run_turn_with(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[String],
        pasted: &[Pasted],
        cancel: &Notify,
        mut emit: impl FnMut(TurnEvent) + Send,
    ) -> Result<()> {
        match self.run_turn_inner(session_id, text, attachments, pasted, cancel, &mut emit).await {
            Ok(()) => emit(TurnEvent::Done),
            Err(e) => emit(TurnEvent::Error { message: e.to_string() }),
        }
        Ok(())
    }

    async fn run_turn_inner(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[String],
        pasted: &[Pasted],
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<()> {
        let text = text.trim();
        if text.is_empty() && pasted.is_empty() {
            return Err(Error::msg("pesan kosong"));
        }
        let pasted = paste::parts(pasted)?;
        let session = self.get_session(session_id)?;
        let plan = session.permission == "plan";
        let project = session.kind == "project";
        if project && session.folder.trim().is_empty() {
            return Err(Error::msg("pilih folder project dulu sebelum mengirim pesan"));
        }
        if !project && !attachments.is_empty() {
            return Err(Error::msg("lampiran file hanya tersedia di sesi project"));
        }
        let c = self.conn_info(&session)?;

        // Kompaksi otomatis sebelum pesan baru masuk, supaya request tidak melewati batas context.
        let window = self.window_for(&c.provider_id, &c.model);
        let limit = (window as f64 * AUTO_COMPACT_RATIO) as u32;
        if self.history(session_id, true)?.len() >= 2 && self.used_tokens(session_id, &[])? >= limit {
            emit(TurnEvent::Status { text: "Context almost full — compacting…".into() });
            if !self.compact_inner(session_id, cancel, emit).await? {
                // dibatalkan saat kompaksi
                return Ok(());
            }
        }

        // Lampiran dibaca sebelum apa pun disimpan, supaya path yang salah tidak meninggalkan pesan setengah jadi.
        let mut user_parts = vec![Part::Text { text: text.into() }];
        let mut seen = std::collections::HashSet::new();
        for a in attachments {
            let (path, content) = tools::read_attachment(Path::new(&session.folder), a)?;
            if seen.insert(path.clone()) {
                user_parts.push(Part::File { path, content, pasted: false });
            }
        }
        user_parts.extend(pasted);
        self.save(session_id, "user", &user_parts, emit)?;
        if session.title == "New chat" {
            let first = text.lines().next().filter(|l| !l.is_empty());
            let t: String = first.unwrap_or("Attachment").chars().take(48).collect();
            self.rename_session(session_id, &t)?;
        }

        let web_on = self.tools_enabled(); // tool web juga untuk chat biasa
        let tools_on = project && web_on;
        let mut defs = if tools_on { tools::definitions() } else { vec![] };
        if web_on {
            defs.extend(web::definitions());
            defs.push(ask::definition());
        }
        // Tool MCP mengikuti saklar tools yang sama (dan hanya di sesi project).
        let mcp = if tools_on {
            match self.mcp_toolbox(cancel, emit).await? {
                Some(toolbox) => toolbox,
                None => return Ok(()), // dibatalkan saat menyambung
            }
        } else {
            Default::default()
        };
        defs.extend(mcp.defs.iter().map(|d| tools::ToolDef {
            name: d.name.clone(),
            description: d.description.clone(),
            schema: d.schema.clone(),
        }));
        let files = if project { instructions::load(Path::new(&session.folder)) } else { vec![] };
        let skills = if tools_on { skills::list(Some(Path::new(&session.folder))) } else { vec![] };
        let mut system = build_system_with(project.then_some(session.folder.as_str()), &files, web_on, plan);
        system.push_str(&skills::prompt(&skills));
        if tools_on {
            defs.push(subagent::definition());
            if self.browser.get().is_some() {
                defs.extend(browser::definitions());
            }
            if !skills.is_empty() {
                defs.push(skills::definition());
            }
        }
        let folder = PathBuf::from(&session.folder);

        let mut compactions = 0;
        let mut overflow_retried = false;
        let mut last_results: Vec<Part> = Vec::new();
        let max_steps = self.max_steps();
        for step in 0..max_steps {
            // Di tengah loop tool context juga bisa penuh: rangkum dulu, lalu lanjutkan tugasnya.
            if step > 0 && compactions < MAX_TURN_COMPACTIONS && self.used_tokens(session_id, &last_results)? >= limit {
                compactions += 1;
                emit(TurnEvent::Status { text: "Context almost full — compacting…".into() });
                match self.compact_mid_turn(session_id, cancel, emit).await {
                    Ok(true) => {}
                    Ok(false) => return Ok(()),
                    // Gagal merangkum bukan alasan menghentikan tugas; coba lanjut apa adanya.
                    Err(e) => emit(TurnEvent::Status { text: format!("Compaction failed: {e}") }),
                }
            }
            last_results.clear();

            let mut history = self.history(session_id, web_on)?;
            limit_images(&mut history, self.max_images());
            let request = Request {
                kind: c.kind,
                base: &c.base,
                key: &c.key,
                model: &c.model,
                system: &system,
                messages: &history,
                tools: &defs,
            };
            let Attempt { result, answer, reasoning, usage } = self.stream_retry(&request, cancel, true, emit).await;

            // Provider menolak karena context penuh (perkiraan window meleset): rangkum lalu ulangi.
            if let Err(e) = &result {
                if !overflow_retried && answer.is_empty() && retry::classify(e) == Failure::Overflow {
                    overflow_retried = true;
                    emit(TurnEvent::Status { text: "Context limit reached — compacting and retrying…".into() });
                    if !self.compact_mid_turn(session_id, cancel, emit).await? {
                        return Ok(());
                    }
                    continue;
                }
            }

            // Simpan apa pun yang sudah diterima, juga saat error di tengah stream atau dibatalkan.
            let (calls, cancelled, err) = match result {
                Ok(r) => (r.calls, r.cancelled, None),
                Err(e) => (vec![], false, Some(e)),
            };
            let mut parts: Vec<Part> = Vec::new();
            if !reasoning.is_empty() {
                parts.push(Part::Thinking { text: reasoning });
            }
            if !answer.is_empty() {
                parts.push(Part::Text { text: answer });
            }
            for call in &calls {
                parts.push(Part::ToolCall { id: call.id.clone(), name: call.name.clone(), args: call.args.clone() });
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
            let mut images = vec![];
            let mut stopped = false;
            for call in calls {
                let (content, is_error) = if stopped {
                    ("Cancelled by user.".to_string(), true)
                } else if call.name == ask::NAME && web_on {
                    // pertanyaan selalu sampai ke user, apa pun mode izinnya
                    if !ask::valid(&call.args) {
                        ("Error: questions is empty or malformed".to_string(), true)
                    } else {
                        match self.ask(session_id, &call, cancel, emit).await {
                            Decision::Answer(a) => (a, false),
                            Decision::Cancelled => {
                                stopped = true;
                                ("Cancelled by user.".to_string(), true)
                            }
                            _ => ("The user skipped the question. Continue with your best judgement and say what you assumed.".to_string(), false),
                        }
                    }
                } else {
                    if self.plan_blocked(session_id, &call.name)? {
                        // Mode plan: jangan jalankan, jangan tanya — langsung laporkan ke model.
                        (
                            "Blocked: plan mode is active, so tools that change files or run commands are disabled. \
Present your plan and ask the user to approve it and switch out of plan mode to make changes."
                                .to_string(),
                            true,
                        )
                    } else {
                        let mut go = true;
                        let web = self.browser.get().filter(|_| tools_on && browser::handles(&call.name));
                        let needs = match web {
                            // localhost bebas; halaman lain (tujuan atau yang sedang terbuka) perlu izin
                            Some(_) if call.name == "terminal_read" => false,
                            Some(_) if call.name == "browser_open" => !browser::is_local(call.args["url"].as_str().unwrap_or("")),
                            Some(b) => {
                                let url = b.url(session_id);
                                !url.is_empty() && !browser::is_local(&url)
                            }
                            None => tools::needs_permission(&call.name) || web::needs_permission(&call.name, &call.args),
                        };
                        if needs && !self.auto_allowed(session_id, &call.name)? {
                            match self.ask(session_id, &call, cancel, emit).await {
                                Decision::Allow | Decision::Always => {}
                                Decision::Deny | Decision::Answer(_) => go = false,
                                Decision::Cancelled => {
                                    stopped = true;
                                    go = false;
                                }
                            }
                        }
                        if stopped {
                            ("Cancelled by user.".to_string(), true)
                        } else if !go {
                            (
                                "The user denied permission for this action. Do not retry it; explain what you wanted \
to do and ask how to proceed."
                                    .to_string(),
                                true,
                            )
                        } else {
                            let checkpoint = call
                                .args
                                .get("path")
                                .and_then(|p| p.as_str())
                                .filter(|_| tools::is_edit(&call.name))
                                .and_then(|p| self.begin_checkpoint(session_id, &folder, p));
                            let (out, is_error, was_cancelled) = if let Some(b) = web {
                                tokio::select! {
                                    r = b.run(session_id, &call.name, &call.args) => match r {
                                        Ok((text, image)) => {
                                            images.extend(image);
                                            (text, false, false)
                                        }
                                        Err(e) => (format!("Error: {e}"), true, false),
                                    },
                                    _ = cancel.notified() => ("Cancelled by user.".into(), true, true),
                                }
                            } else if web::handles(&call.name) && web_on {
                                tokio::select! {
                                    r = web::run(&self.http, &c.base, &c.key, &call.name, &call.args) => match r {
                                        Ok(text) => (text, false, false),
                                        Err(e) => (format!("Error: {e}"), true, false),
                                    },
                                    _ = cancel.notified() => ("Cancelled by user.".into(), true, true),
                                }
                            } else if !tools_on {
                                (format!("Error: tool {} is not available here", call.name), true, false)
                            } else if call.name.starts_with("mcp__") {
                                mcp.call(&call.name, &call.args, cancel).await
                            } else if call.name == "skill" && tools_on {
                                match skills::run(&skills, &call.args) {
                                    Ok(text) => (text, false, false),
                                    Err(e) => (format!("Error: {e}"), true, false),
                                }
                            } else if call.name == "task" && tools_on {
                                let job = Job {
                                    kind: c.kind,
                                    base: &c.base,
                                    key: &c.key,
                                    model: &c.model,
                                    window,
                                    folder: &folder,
                                    skills: &skills,
                                };
                                self.run_subagent(job, &call.args, cancel, emit).await
                            } else {
                                exec_tool(&folder, &call, cancel).await
                            };
                            if let Some(id) = checkpoint.filter(|_| !was_cancelled) {
                                self.finish_checkpoint(id, is_error);
                            }
                            stopped = was_cancelled;
                            (out, is_error)
                        }
                    }
                };
                if !is_error {
                    images.extend(tools::image_of(&folder, &call.name, &call.args));
                }
                results.push(Part::ToolResult { id: call.id, content, is_error });
            }
            results.append(&mut images); // gambar ikut pesan "tool" yang sama, setelah semua hasil
            self.save(session_id, "tool", &results, emit)?;
            last_results = results;
            if stopped {
                return Ok(());
            }
            if step + 1 == max_steps {
                return Err(Error::msg(format!("berhenti: mencapai batas {max_steps} langkah tool dalam satu giliran")));
            }
        }
        Ok(())
    }

    /// Perkiraan isi context untuk request berikutnya: usage terakhir dari API ditambah hasil tool
    /// yang belum terhitung; tanpa data API dipakai perkiraan dari seluruh riwayat.
    fn used_tokens(&self, session_id: &str, pending: &[Part]) -> Result<u32> {
        let (input, output): (u32, u32) = self.conn().query_row(
            "SELECT last_input, last_output FROM sessions WHERE id=?1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if input == 0 {
            return Ok(self.context_usage(session_id)?.used);
        }
        let extra: u32 = pending
            .iter()
            .map(|p| match p {
                Part::ToolResult { content, .. } => estimate_tokens(content),
                Part::Image { .. } => 1500,
                _ => 0,
            })
            .sum();
        Ok(input + output + extra)
    }

    pub fn context_usage(&self, session_id: &str) -> Result<ContextUsage> {
        let s = self.get_session(session_id)?;
        let (last_in, last_out): (u32, u32) = self.conn().query_row(
            "SELECT last_input, last_output FROM sessions WHERE id=?1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let project = s.kind == "project";
        let tools_on = project && self.tools_enabled();
        let files = if project { instructions::peek(Path::new(&s.folder)) } else { vec![] };
        let info: Vec<InstructionInfo> = files
            .iter()
            .map(|f| InstructionInfo { path: f.path.clone(), scope: f.scope.clone(), tokens: estimate_tokens(&f.content) })
            .collect();
        let instruction_tokens: u32 = info.iter().map(|i| i.tokens).sum();
        let web_on = self.tools_enabled();
        let system_tokens = estimate_tokens(&build_system_with(project.then_some(s.folder.as_str()), &[], web_on, s.permission == "plan"));
        let skills = if tools_on { skills::list(Some(Path::new(&s.folder))) } else { vec![] };
        let system_tokens = system_tokens + if skills.is_empty() { 0 } else { estimate_tokens(&skills::prompt(&skills)) };
        let tool_tokens = match (tools_on, web_on) {
            (true, _) => tools_tokens() + self.mcp_tool_tokens(),
            (false, true) => defs_tokens(web::definitions().into_iter().chain([ask::definition()])),
            _ => 0,
        };
        let message_tokens: u32 = self.history(session_id, web_on)?.iter().map(message_tokens).sum();
        let estimated = system_tokens + instruction_tokens + tool_tokens + message_tokens;
        let window = match (&s.provider_id, &s.model) {
            (Some(p), Some(m)) => self.window_for(p, m),
            _ => DEFAULT_WINDOW,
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

#[cfg(test)]
mod image_limit_tests {
    use super::*;

    #[test]
    fn keeps_user_images_first_then_newest() {
        let img = |n: &str| Part::Image { name: n.into(), media_type: "image/png".into(), data: n.into() };
        let msg = |role: &str, parts| ChatMessage { role: role.into(), parts };
        let mut h = vec![msg("user", vec![img("mine")]), msg("tool", vec![img("old"), img("mid")]), msg("tool", vec![img("new")])];
        limit_images(&mut h, 2);
        let kept: Vec<_> = h.iter().flat_map(|m| &m.parts).filter_map(|p| match p {
            Part::Image { name, .. } => Some(name.as_str()),
            _ => None,
        }).collect();
        assert_eq!(kept, ["mine", "new"]);
    }
}
