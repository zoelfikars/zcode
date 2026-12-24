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
const MAX_CONTINUATIONS: u32 = 2;
const LAST_STEP_PROMPT: &str = "This is your last step: tools are disabled. Do not call any tool. Answer with a summary of what you did, what is left, and what the user should do next.";
const CONTINUE_AFTER_CUT: &str = "Your previous response was cut off by the output token limit. Continue exactly where you stopped. If you were writing a large file, write it in smaller pieces (create it first, then add the rest with edits).";
pub const AUTO_COMPACT_RATIO: f64 = 0.85;
/// Ruang yang disisakan di window untuk jawaban model berikutnya.
const OUTPUT_RESERVE: u32 = 8000;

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
    /// Potongan output tool bash yang sedang berjalan (`id` = id tool call).
    Output { id: String, text: String },
    Done,
    Error { message: String },
}

const BASE_PROMPT: &str = "You are zcode, a helpful AI assistant for software projects. \
Answer concisely and use Markdown for formatting. Follow the project instructions below when present.";

const TOOLS_PROMPT: &str = "You can work on the project with these tools: read, glob, grep (read-only) and \
edit, patch, write, bash (they change things and may require the user's permission), and wait. Paths are relative to the working directory. \
Prefer grep/glob to find things instead of guessing paths, and read a file before editing it. \
Prefer edit (or patch for several changes at once) over rewriting a whole file with write. If the user denies an action, do not retry it; \
explain what you wanted to do and ask how to proceed. Keep shell commands non-interactive. \
Run independent tool calls in parallel by sending them in one response; they run at the same time, so they cannot depend on each other. \
Prefer the dedicated tools (read, glob, grep, edit) over bash, and do not chain shell commands with echo separators. For work with several steps, keep a short checklist with update_plan.";

const CHAT_PROMPT: &str = "You are zcode, a helpful AI assistant. Answer concisely and use Markdown for formatting.";
const CHAT_WEB_PROMPT: &str = " You can search and read the web with web_search and web_fetch; use them for recent or \
uncertain facts and cite the URLs you used. Run independent searches in parallel.";

/// Ditambahkan ke system prompt saat mode "plan": riset & rencanakan saja, jangan ubah apa pun.
const PLAN_PROMPT: &str = "\nPlan mode is active: you are in research and planning mode, NOT in execution mode. \
Do NOT modify anything: edit, patch, write and bash are blocked (only read, glob and grep work). \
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
            Part::Text { text } | Part::Summary { text, .. } => estimate_tokens(text),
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

#[derive(Clone)]
pub(crate) struct Conn {
    pub kind: Kind,
    pub base: String,
    pub key: String,
    pub model: String,
    pub provider_id: String,
}

impl Drop for Conn {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.key);
    }
}

/// Emit yang dipakai bersama oleh stream dan semua tool yang berjalan bersamaan.
type Emitter<'a> = std::sync::Mutex<&'a mut (dyn FnMut(TurnEvent) + Send)>;

/// Bahan yang dibutuhkan satu panggilan tool, dipinjam dari langkah yang sedang berjalan.
struct Cx<'a> {
    session_id: &'a str,
    folder: &'a Path,
    tools_on: bool,
    web_on: bool,
    last: bool,
    window: u32,
    c: &'a Conn,
    skills: &'a [skills::Skill],
    mcp: &'a crate::mcp::Toolbox,
    cancel: &'a Notify,
    /// true begitu user menghentikan giliran atau menolak izin: panggilan yang belum mulai dibatalkan
    stop: &'a std::sync::atomic::AtomicBool,
    em: &'a Emitter<'a>,
}

struct Out {
    content: String,
    is_error: bool,
    images: Vec<Part>,
    duration_ms: Option<u64>,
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
    /// Panggilan baca yang aman dijalankan selagi model masih menulis (tanpa izin, tanpa efek samping).
    fn reads_early(t: &ToolCall, tools_on: bool, web_on: bool) -> bool {
        let local = tools_on && matches!(t.name.as_str(), "read" | "glob" | "grep");
        let web = web_on && web::handles(&t.name) && !web::needs_permission(&t.name, &t.args);
        t.args.is_object() && (local || web)
    }

    /// Satu panggilan tool sebagai future yang bisa dijalankan bersama yang lain.
    fn start<'a>(&'a self, cx: &'a Cx<'a>, call: ToolCall) -> impl std::future::Future<Output = (String, Out)> + 'a {
        async move {
            let started = std::time::Instant::now();
            let mut emit = |ev: TurnEvent| (cx.em.lock().expect("emit mutex"))(ev);
            let mut images = vec![];
            let (content, is_error) = match self.exec_call(cx, &call, &mut images, &mut emit).await {
                Ok(r) => r,
                Err(e) => (format!("Error: {e}"), true),
            };
            if !is_error {
                images.extend(tools::image_of(cx.folder, &call.name, &call.args));
            }
            (call.id, Out { content, is_error, images, duration_ms: Some(started.elapsed().as_millis() as u64) })
        }
    }

    /// Kunci per file untuk tool yang mengubah file, supaya dua perubahan ke file yang sama tidak saling menimpa.
    async fn lock_files(&self, folder: &Path, call: &ToolCall) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
        let mut keys: Vec<PathBuf> = tools::edit_paths(&call.name, &call.args)
            .iter()
            .map(|p| tools::resolve_for_write(folder, p).unwrap_or_else(|_| folder.join(p)))
            .collect();
        keys.sort();
        keys.dedup();
        let mut held = vec![];
        for k in keys {
            let lock = self.file_locks.lock().expect("file locks mutex").entry(k).or_default().clone();
            held.push(lock.lock_owned().await);
        }
        held
    }

    async fn exec_call(
        &self,
        cx: &Cx<'_>,
        call: &ToolCall,
        images: &mut Vec<Part>,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<(String, bool)> {
        use std::sync::atomic::Ordering::Relaxed;
        let Cx { session_id, folder, tools_on, web_on, c, cancel, .. } = *cx;
        let cancelled = || {
            cx.stop.store(true, Relaxed);
            Ok(("Cancelled by user.".to_string(), true))
        };
        if cx.stop.load(Relaxed) {
            return cancelled();
        }
        if cx.last {
            return Ok(("Error: tools are disabled on the last step. Reply with a summary of what was done and what remains.".into(), true));
        }
        if let Value::String(raw) = &call.args {
            // argumen bukan JSON valid (mis. terpotong): jangan jalankan, jelaskan ke model
            let shown: String = raw.chars().take(200).collect();
            return Ok((format!("Error: the tool input was not valid JSON, so nothing ran. Received: {shown}. Send the arguments again as a JSON object."), true));
        }
        if call.name == ask::NAME && web_on {
            // pertanyaan selalu sampai ke user, apa pun mode izinnya
            if !ask::valid(&call.args) {
                return Ok(("Error: questions is empty or malformed".into(), true));
            }
            return match self.ask(session_id, call, cancel, emit).await {
                Decision::Answer(a) => Ok((a, false)),
                Decision::Cancelled => cancelled(),
                _ => Ok(("The user skipped the question. Continue with your best judgement and say what you assumed.".into(), false)),
            };
        }
        if self.plan_blocked(session_id, &call.name)? {
            // Mode plan: jangan jalankan, jangan tanya — langsung laporkan ke model.
            return Ok((
                "Blocked: plan mode is active, so tools that change files or run commands are disabled. \
Present your plan and ask the user to approve it and switch out of plan mode to make changes."
                    .into(),
                true,
            ));
        }
        let web = self.browser.get().filter(|_| tools_on && browser::handles(&call.name));
        let needs = match web {
            // localhost bebas; halaman lain (tujuan atau yang sedang terbuka) perlu izin
            Some(_) if call.name == "terminal_read" => self.terminal_read_ask(),
            Some(_) if call.name == "browser_open" => !browser::is_local(call.args["url"].as_str().unwrap_or("")),
            Some(b) => {
                let url = b.url(session_id);
                !url.is_empty() && !browser::is_local(&url)
            }
            None => tools::needs_permission(&call.name) || web::needs_permission(&call.name, &call.args),
        };
        if needs && !self.auto_allowed(session_id, &call.name)? {
            match self.ask(session_id, call, cancel, emit).await {
                Decision::Allow | Decision::Always => {}
                Decision::Cancelled => return cancelled(),
                // menolak menghentikan giliran (seperti opencode): model tidak lanjut sendiri setelah ditolak
                Decision::Deny | Decision::Answer(_) => {
                    cx.stop.store(true, Relaxed);
                    return Ok((
                        "The user denied permission for this action. Do not retry it; explain what you wanted to do and ask how to proceed.".into(),
                        true,
                    ));
                }
            }
            if cx.stop.load(Relaxed) {
                return cancelled();
            }
        }
        let _held = self.lock_files(folder, call).await;
        let checkpoints: Vec<i64> = tools::edit_paths(&call.name, &call.args)
            .iter()
            .filter_map(|p| self.begin_checkpoint(session_id, folder, p))
            .collect();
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
            cx.mcp.call(&call.name, &call.args, cancel).await
        } else if call.name == "skill" {
            match skills::run(cx.skills, &call.args) {
                Ok(text) => (text, false, false),
                Err(e) => (format!("Error: {e}"), true, false),
            }
        } else if call.name == "task" {
            let job = Job { kind: c.kind, base: &c.base, key: &c.key, model: &c.model, window: cx.window, folder, skills: cx.skills };
            self.run_subagent(job, &call.args, cancel, emit).await
        } else if call.name == "wait" {
            let o = tools::run_wait(folder, &call.args, cancel, &mut |text| emit(TurnEvent::Output { id: call.id.clone(), text })).await;
            (o.text, o.is_error, o.cancelled)
        } else if call.name == "bash" {
            let o = tools::run_bash_live(folder, &call.args, cancel, &mut |text| emit(TurnEvent::Output { id: call.id.clone(), text })).await;
            (o.text, o.is_error, o.cancelled)
        } else {
            exec_tool(folder, call, cancel).await
        };
        for id in checkpoints.into_iter().filter(|_| !was_cancelled) {
            self.finish_checkpoint(id, is_error);
        }
        if was_cancelled {
            cx.stop.store(true, Relaxed);
        }
        Ok((out, is_error))
    }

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
        let mut res = self.run_turn_inner(session_id, text, attachments, pasted, cancel, &mut emit).await;
        // Pesan yang masuk tepat setelah langkah terakhir dijalankan sebagai giliran lanjutan.
        while res.is_ok() {
            let rest = self.take_steers(session_id);
            if rest.is_empty() {
                break;
            }
            res = self.run_turn_inner(session_id, &rest.join("\n\n"), &[], &[], cancel, &mut emit).await;
        }
        match res {
            Ok(()) => emit(TurnEvent::Done),
            Err(e) => emit(TurnEvent::Error { message: e.to_string() }),
        }
        Ok(())
    }

    /// Pesan user saat agent masih bekerja: masuk di batas langkah berikutnya, tanpa menghentikan giliran.
    pub fn steer(&self, session_id: &str, text: &str) {
        self.steers.lock().expect("steers mutex").entry(session_id.into()).or_default().push(text.trim().into());
    }

    pub fn clear_steers(&self, session_id: &str) {
        self.steers.lock().expect("steers mutex").remove(session_id);
    }

    fn take_steers(&self, session_id: &str) -> Vec<String> {
        self.steers.lock().expect("steers mutex").remove(session_id).unwrap_or_default()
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
        let limit = (window.saturating_sub(OUTPUT_RESERVE) as f64 * AUTO_COMPACT_RATIO) as u32;
        let incoming: Vec<Part> = pasted.iter().cloned().chain([Part::Text { text: text.into() }]).collect();
        if self.history(session_id, true)?.len() >= 2 {
            let used = self.used_tokens(session_id, &incoming)?;
            if used >= limit {
                emit(TurnEvent::Status { text: "Context almost full — compacting…".into() });
                if !self.compact_inner(session_id, cancel, emit).await? {
                    // dibatalkan saat kompaksi
                    return Ok(());
                }
            } else {
                self.precompute(session_id, &c, window, limit, used);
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
        let mut cut_streak = 0;
        let mut last_results: Vec<Part> = Vec::new();
        let max_steps = self.max_steps();
        for step in 0..max_steps {
            for t in self.take_steers(session_id) {
                self.save(session_id, "user", &[Part::Text { text: t }], emit)?;
            }
            // Langkah terakhir: model diminta menutup dengan jawaban, tool tidak dijalankan lagi.
            let last = step + 1 == max_steps;
            let sys = if last { format!("{system}\n\n{LAST_STEP_PROMPT}") } else { String::new() };
            // Di tengah loop tool context juga bisa penuh: rangkum dulu, lalu lanjutkan tugasnya.
            if step > 0 {
                let used = self.used_tokens(session_id, &last_results)?;
                if compactions < MAX_TURN_COMPACTIONS && used >= limit {
                    compactions += 1;
                    emit(TurnEvent::Status { text: "Context almost full — compacting…".into() });
                    match self.compact_mid_turn(session_id, cancel, emit).await {
                        Ok(true) => {}
                        Ok(false) => return Ok(()),
                        // Gagal merangkum bukan alasan menghentikan tugas; coba lanjut apa adanya.
                        Err(e) => emit(TurnEvent::Status { text: format!("Compaction failed: {e}") }),
                    }
                } else {
                    self.precompute(session_id, &c, window, limit, used);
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
                system: if last { &sys } else { &system },
                messages: &history,
                tools: &defs,
            };
            // Semua tool dijalankan bersamaan (seperti opencode). Tool baca yang sudah lengkap dimulai selagi
            // model masih menulis; sisanya (yang mungkin minta izin atau mengubah file) setelah jawabannya tersimpan.
            let shared: Emitter = std::sync::Mutex::new(&mut *emit);
            let mut e2 = |ev: TurnEvent| (shared.lock().expect("emit mutex"))(ev);
            let stop = std::sync::atomic::AtomicBool::new(false);
            let cx = Cx { session_id, folder: &folder, tools_on, web_on, last, window, c: &c, skills: &skills, mcp: &mcp, cancel, stop: &stop, em: &shared };
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ToolCall>();
            let mut running = futures_util::stream::FuturesUnordered::new();
            let mut done: std::collections::HashMap<String, Out> = Default::default();
            let mut started: std::collections::HashSet<String> = Default::default();
            let mut stream = std::pin::pin!(async {
                let r = self
                    .stream_retry_with(&request, cancel, true, &mut |ev| (shared.lock().expect("emit mutex"))(ev), &mut |call| {
                        let _ = tx.send(call.clone());
                    })
                    .await;
                drop(tx);
                r
            });
            let Attempt { result, answer, reasoning, usage } = loop {
                tokio::select! {
                    a = &mut stream => break a,
                    Some(call) = rx.recv() => {
                        if !last && Self::reads_early(&call, tools_on, web_on) && started.insert(call.id.clone()) {
                            running.push(self.start(&cx, call));
                        }
                    }
                    Some((id, out)) = futures_util::StreamExt::next(&mut running), if !running.is_empty() => {
                        done.insert(id, out);
                    }
                }
            };

            // Provider menolak karena context penuh (perkiraan window meleset): rangkum lalu ulangi.
            if let Err(e) = &result {
                if !overflow_retried && answer.is_empty() && retry::classify(e) == Failure::Overflow {
                    overflow_retried = true;
                    e2(TurnEvent::Status { text: "Context limit reached — compacting and retrying…".into() });
                    if !self.compact_mid_turn(session_id, cancel, &mut e2).await? {
                        return Ok(());
                    }
                    continue;
                }
            }

            // Simpan apa pun yang sudah diterima, juga saat error di tengah stream atau dibatalkan.
            let (calls, cancelled, truncated, err) = match result {
                Ok(r) => (r.calls, r.cancelled, r.truncated, None),
                Err(e) => (vec![], false, false, Some(e)),
            };
            // Respons terpotong batas output: tool call-nya bisa setengah jadi, jadi tidak dijalankan.
            let calls = if truncated { vec![] } else { calls };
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
            if truncated && parts.is_empty() {
                parts.push(Part::Text { text: "(response cut off)".into() });
            }
            if !parts.is_empty() {
                self.save(session_id, "assistant", &parts, &mut e2)?;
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
            if truncated && !cancelled {
                cut_streak += 1;
                if cut_streak > MAX_CONTINUATIONS {
                    return Err(Error::msg("Response still truncated after two output token limit continuations"));
                }
                self.save(session_id, "user", &[Part::Text { text: CONTINUE_AFTER_CUT.into() }], &mut e2)?;
                continue;
            }
            cut_streak = 0;
            if cancelled {
                return Ok(());
            }
            if calls.is_empty() {
                if self.steers.lock().expect("steers mutex").contains_key(session_id) {
                    continue; // ada pesan baru dari user: lanjut menjawabnya
                }
                return Ok(());
            }

            // Sisa tool dimulai sekarang; semuanya berjalan bersamaan, hasilnya dikumpulkan sesuai urutan panggilan.
            while let Ok(call) = rx.try_recv() {
                if !last && Self::reads_early(&call, tools_on, web_on) && started.insert(call.id.clone()) {
                    running.push(self.start(&cx, call));
                }
            }
            for call in &calls {
                if started.insert(call.id.clone()) {
                    running.push(self.start(&cx, call.clone()));
                }
            }
            while let Some((id, out)) = futures_util::StreamExt::next(&mut running).await {
                done.insert(id, out);
            }
            let mut results: Vec<Part> = Vec::with_capacity(calls.len());
            let mut images = vec![];
            for call in calls {
                let out = done.remove(&call.id).unwrap_or_else(|| Out { content: "Error: tool did not run".into(), is_error: true, images: vec![], duration_ms: None });
                images.extend(out.images);
                results.push(Part::ToolResult { id: call.id, content: out.content, is_error: out.is_error, duration_ms: out.duration_ms });
            }
            let stopped = stop.load(std::sync::atomic::Ordering::Relaxed);
            results.append(&mut images); // gambar ikut pesan "tool" yang sama, setelah semua hasil
            self.save(session_id, "tool", &results, &mut e2)?;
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
        let extra: u32 = pending
            .iter()
            .map(|p| match p {
                Part::ToolResult { content, .. } => estimate_tokens(content),
                Part::Text { text } => estimate_tokens(text),
                Part::Image { .. } => 1500,
                _ => 0,
            })
            .sum();
        let base = if input == 0 { self.context_usage(session_id)?.used } else { input + output };
        Ok(base + extra)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn edits_to_the_same_file_wait_for_each_other() {
        let d = std::env::temp_dir().join(format!("zcode-lock-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let core = Core::open(&d.join("t.db")).unwrap();
        let call = |id: &str, path: &str| ToolCall { id: id.into(), name: "edit".into(), args: serde_json::json!({"path": path}) };
        let held = core.lock_files(&d, &call("1", "a.txt")).await;
        assert!(tokio::time::timeout(Duration::from_millis(100), core.lock_files(&d, &call("2", "a.txt"))).await.is_err());
        assert!(tokio::time::timeout(Duration::from_millis(100), core.lock_files(&d, &call("3", "b.txt"))).await.is_ok(), "file lain tidak menunggu");
        drop(held);
        assert!(tokio::time::timeout(Duration::from_millis(100), core.lock_files(&d, &call("4", "a.txt"))).await.is_ok());
        std::fs::remove_dir_all(&d).ok();
    }
}
