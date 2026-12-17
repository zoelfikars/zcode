//! Tool read-only untuk agent: `read`, `glob`, `grep`.
//! Semua path di-sandbox ke folder sesi (symlink dan `..` yang keluar ditolak).

use crate::error::{Error, Result};
use crate::provider::Part;
use crate::ssh::{self, Remote};
use base64::{engine::general_purpose::STANDARD, Engine};
use globset::Glob;
use ignore::WalkBuilder;
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_OUTPUT: usize = 30_000; // karakter yang dikirim balik ke model
const MAX_READ_LINES: usize = 2000;
const MAX_LINE_CHARS: usize = 2000;
const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024; // batas API Anthropic
const MAX_GLOB: usize = 300;
const MAX_GREP: usize = 150;
const MAX_GREP_FILE: u64 = 2 * 1024 * 1024;

pub struct ToolDef {
    pub name: Cow<'static, str>,
    pub description: Cow<'static, str>,
    pub schema: Value,
}

pub fn definitions() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "update_plan".into(),
            description: "Show or update the checklist the user sees for a task with several steps. Send the whole \
list every time; keep exactly one item in_progress while working. Skip it for simple requests."
                .into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string", "description": "One short sentence: what this plan is for"},
                    "items": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": {"type": "string"},
                                "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}
                            },
                            "required": ["content", "status"]
                        }
                    }
                },
                "required": ["items"]
            }),
        },
        ToolDef {
            name: "read".into(),
            description: "Read a file from the project. Text comes back as lines prefixed with line numbers \
(use offset/limit for large files). PNG, JPEG, GIF and WebP files are shown to you as images, so use this to \
check screenshots and rendered frames.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the working directory"},
                    "offset": {"type": "integer", "description": "1-based line to start from (default 1)"},
                    "limit": {"type": "integer", "description": "Max lines to return (default 2000)"}
                },
                "required": ["path"]
            }),
        },
        ToolDef {
            name: "glob".into(),
            description: "Find files by glob pattern (e.g. \"**/*.rs\", \"src/**/*.svelte\"). \
Respects .gitignore. Returns paths relative to the working directory.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Glob pattern"},
                    "path": {"type": "string", "description": "Subdirectory to search in (default: working directory)"}
                },
                "required": ["pattern"]
            }),
        },
        ToolDef {
            name: "grep".into(),
            description: "Search file contents with a regular expression. Respects .gitignore. \
Returns matches as path:line: text.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Regular expression"},
                    "path": {"type": "string", "description": "Subdirectory to search in (default: working directory)"},
                    "glob": {"type": "string", "description": "Only search files matching this glob, e.g. \"*.ts\""},
                    "ignore_case": {"type": "boolean"}
                },
                "required": ["pattern"]
            }),
        },
        ToolDef {
            name: "edit".into(),
            description: "Replace text in an existing file. old_string must match exactly (including whitespace) and be \
unique in the file unless replace_all is true. Read the file first. Requires user permission.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the working directory"},
                    "old_string": {"type": "string", "description": "Exact text to replace"},
                    "new_string": {"type": "string", "description": "Replacement text"},
                    "replace_all": {"type": "boolean", "description": "Replace every occurrence (default false)"}
                },
                "required": ["path", "old_string", "new_string"]
            }),
        },
        ToolDef {
            name: "write".into(),
            description: "Create a file or overwrite it completely with the given content. Parent folders are created. \
Prefer edit for small changes to existing files. Requires user permission.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path, relative to the working directory"},
                    "content": {"type": "string", "description": "Full file content"}
                },
                "required": ["path", "content"]
            }),
        },
        ToolDef {
            name: "bash".into(),
            description: "Run a shell command in the working directory and return its output and exit code. \
On Windows the shell is PowerShell; elsewhere sh. Use for builds, tests, git and other commands. \
Requires user permission.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "Command to run"},
                    "timeout_ms": {"type": "integer", "description": "Timeout in milliseconds (default 120000, max 600000)"}
                },
                "required": ["command"]
            }),
        },
    ]
}

/// Ringkasan argumen untuk UI / log.
pub fn is_known(name: &str) -> bool {
    matches!(name, "read" | "glob" | "grep" | "edit" | "write" | "bash" | "update_plan")
}

/// Tool yang mengubah sesuatu dan karena itu butuh izin (kecuali mode mengizinkan).
pub fn needs_permission(name: &str) -> bool {
    matches!(name, "edit" | "write" | "bash") || name.starts_with("mcp__") // tool luar: selalu minta izin
}

/// Tool edit file (boleh otomatis di mode "accept_edits").
pub fn is_edit(name: &str) -> bool {
    matches!(name, "edit" | "write")
}

/// Tool yang mengubah apa pun (ditolak di mode "plan").
pub fn is_mutating(name: &str) -> bool {
    needs_permission(name) || matches!(name, "browser_click" | "browser_type")
}

fn image_type(p: &Path) -> Option<&'static str> {
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Gambar yang menyertai `read` yang berhasil; hasil teksnya sendiri tidak bisa memuat gambar.
pub fn image_of(folder: &Path, name: &str, args: &Value) -> Option<Part> {
    if name != "read" {
        return None;
    }
    let rel = args["path"].as_str()?;
    let (p, bytes) = match remote(folder) {
        Some(r) => {
            image_type(Path::new(rel))?;
            let ssh::Read::File(bytes) = r.read(rel, MAX_IMAGE_BYTES + 1).ok()? else { return None };
            (PathBuf::from(rel), bytes)
        }
        None => {
            let p = resolve(folder, rel).ok()?;
            image_type(&p)?;
            if fs::metadata(&p).ok()?.len() > MAX_IMAGE_BYTES {
                return None;
            }
            let bytes = fs::read(&p).ok()?;
            (p, bytes)
        }
    };
    let media_type = image_type(&p)?;
    (bytes.len() as u64 <= MAX_IMAGE_BYTES).then(|| Part::Image {
        name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        media_type: media_type.into(),
        data: STANDARD.encode(bytes),
    })
}

/// Folder sesi yang ada di server lain.
pub fn remote(folder: &Path) -> Option<Remote> {
    Remote::parse(folder.to_str()?)
}

pub fn execute(folder: &Path, name: &str, args: &Value) -> Result<String> {
    if let Some(r) = remote(folder).filter(|_| name != "update_plan") {
        return Ok(truncate(execute_remote(&r, name, args.clone())?));
    }
    let out = match name {
        "update_plan" => {
            // Daftarnya sendiri dibaca UI dari argumen tool call; di sini cukup dipastikan bentuknya benar.
            let items = args["items"].as_array().filter(|i| !i.is_empty()).ok_or_else(|| Error::msg("items is empty"))?;
            if items.iter().any(|i| !i["content"].is_string() || !i["status"].is_string()) {
                return Err(Error::msg("every item needs content and status"));
            }
            let done = items.iter().filter(|i| i["status"] == "completed").count();
            format!("Plan updated ({done} of {} done).", items.len())
        }
        "read" => read(folder, serde_json::from_value(args.clone())?)?,
        "glob" => glob(folder, serde_json::from_value(args.clone())?)?,
        "grep" => grep(folder, serde_json::from_value(args.clone())?)?,
        "edit" => edit(folder, serde_json::from_value(args.clone())?)?,
        "write" => write(folder, serde_json::from_value(args.clone())?)?,
        "bash" => return Err(Error::msg("bash dijalankan lewat run_bash (async)")),
        other => return Err(Error::msg(format!("tool tidak dikenal: {other}"))),
    };
    Ok(truncate(out))
}

fn execute_remote(r: &Remote, name: &str, args: Value) -> Result<String> {
    Ok(match name {
        "read" => {
            let a: ReadArgs = serde_json::from_value(args)?;
            match r.read(&a.path, 8 * 1024 * 1024)? {
                ssh::Read::Dir(names) => format!("{} is a directory:\n{}", a.path, names.join("\n")),
                ssh::Read::File(bytes) if image_type(Path::new(&a.path)).is_some() => {
                    if bytes.len() as u64 > MAX_IMAGE_BYTES {
                        return Err(Error::msg("image is larger than 5 MB; make a smaller copy first"));
                    }
                    format!("{} is an image ({} KB), shown below.", a.path, bytes.len().div_ceil(1024))
                }
                ssh::Read::File(bytes) => numbered(&bytes, a.offset, a.limit)?,
            }
        }
        "glob" => {
            let a: GlobArgs = serde_json::from_value(args)?;
            let base = a.path.as_deref().unwrap_or(".");
            let matcher = Glob::new(&a.pattern).map_err(|e| Error::msg(format!("glob tidak valid: {e}")))?.compile_matcher();
            let prefix = subdir(r, base)?;
            let mut hits: Vec<String> =
                r.files(base)?.into_iter().filter(|f| matcher.is_match(f)).take(MAX_GLOB + 1).map(|f| format!("{prefix}{f}")).collect();
            let more = hits.len() > MAX_GLOB;
            hits.truncate(MAX_GLOB);
            hits.sort();
            match (hits.is_empty(), more) {
                (true, _) => "no files matched".into(),
                (_, false) => hits.join("\n"),
                (_, true) => format!("{}\n…[more than {MAX_GLOB} matches, narrow the pattern]", hits.join("\n")),
            }
        }
        "grep" => {
            let a: GrepArgs = serde_json::from_value(args)?;
            let base = a.path.as_deref().unwrap_or(".");
            let file_glob = match &a.glob {
                Some(g) => Some(Glob::new(g).map_err(|e| Error::msg(format!("glob tidak valid: {e}")))?.compile_matcher()),
                None => None,
            };
            let prefix = subdir(r, base)?;
            let found = r.grep(base, &a.pattern, a.ignore_case.unwrap_or(false))?;
            let hits: Vec<String> = found
                .lines()
                .filter(|l| {
                    let file = l.split(':').next().unwrap_or("");
                    file_glob.as_ref().is_none_or(|m| m.is_match(file) || Path::new(file).file_name().is_some_and(|n| m.is_match(n)))
                })
                .take(MAX_GREP)
                .map(|l| format!("{prefix}{}", l.chars().take(300).collect::<String>()))
                .collect();
            if hits.is_empty() { "no matches".into() } else { hits.join("\n") }
        }
        "edit" => {
            let a: EditArgs = serde_json::from_value(args)?;
            let ssh::Read::File(bytes) = r.read(&a.path, 8 * 1024 * 1024)? else { return Err(Error::msg("path adalah folder")) };
            let (updated, count) = replaced(bytes, &a)?;
            r.write(&a.path, updated.as_bytes())?;
            format!("Edited {} ({count} replacement{})", a.path, if count == 1 { "" } else { "s" })
        }
        "write" => {
            let a: WriteArgs = serde_json::from_value(args)?;
            let created = r.write(&a.path, a.content.as_bytes())?;
            format!("{} {} ({} lines)", if created { "Created" } else { "Overwrote" }, a.path, a.content.lines().count())
        }
        other => return Err(Error::msg(format!("tool tidak dikenal: {other}"))),
    })
}

/// Awalan `sub/dir/` untuk hasil pencarian di dalam subfolder.
fn subdir(r: &Remote, rel: &str) -> Result<String> {
    let full = r.resolve(rel)?;
    Ok(if full == r.path { String::new() } else { format!("{}/", r.relative(&full)) })
}

pub(crate) fn truncate(mut s: String) -> String {
    if s.chars().count() > MAX_OUTPUT {
        s = s.chars().take(MAX_OUTPUT).collect();
        s.push_str("\n…[output truncated]");
    }
    s
}

/// Resolve `rel` di dalam `root`; tolak apa pun yang keluar dari root.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    let root = root.canonicalize().map_err(|e| Error::msg(format!("folder sesi tidak bisa dibuka: {e}")))?;
    let p = Path::new(rel);
    let joined = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
    let full = joined.canonicalize().map_err(|_| Error::msg(format!("path tidak ditemukan: {rel}")))?;
    if !full.starts_with(&root) {
        return Err(Error::msg(format!("path di luar folder project ditolak: {rel}")));
    }
    Ok(full)
}

fn display(root: &Path, p: &Path) -> String {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    p.strip_prefix(&root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

fn walker(base: &Path) -> ignore::Walk {
    WalkBuilder::new(base)
        .hidden(false) // .github, .env.example dll. tetap terlihat; .git disaring di bawah
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | "node_modules" | ".dart_tool")))
        .build()
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|&b| b == 0)
}

#[derive(Deserialize)]
struct ReadArgs {
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
}

fn read(root: &Path, a: ReadArgs) -> Result<String> {
    let p = resolve(root, &a.path)?;
    if p.is_dir() {
        let mut names: Vec<String> = fs::read_dir(&p)?
            .filter_map(|e| e.ok())
            .map(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                if e.path().is_dir() { format!("{n}/") } else { n }
            })
            .collect();
        names.sort();
        return Ok(format!("{} is a directory:\n{}", display(root, &p), names.join("\n")));
    }
    if image_type(&p).is_some() {
        let size = fs::metadata(&p)?.len();
        if size > MAX_IMAGE_BYTES {
            return Err(Error::msg("image is larger than 5 MB; make a smaller copy first"));
        }
        return Ok(format!("{} is an image ({} KB), shown below.", display(root, &p), size.div_ceil(1024)));
    }
    let mut buf = Vec::new();
    fs::File::open(&p)?.take(8 * 1024 * 1024).read_to_end(&mut buf)?;
    numbered(&buf, a.offset, a.limit)
}

fn numbered(buf: &[u8], offset: Option<usize>, limit: Option<usize>) -> Result<String> {
    if looks_binary(buf) {
        return Err(Error::msg("file biner, tidak bisa dibaca sebagai teks"));
    }
    let text = String::from_utf8_lossy(buf);
    let offset = offset.unwrap_or(1).max(1);
    let limit = limit.unwrap_or(MAX_READ_LINES).clamp(1, MAX_READ_LINES);
    let total = text.lines().count();
    let mut out = String::new();
    for (i, line) in text.lines().enumerate().skip(offset - 1).take(limit) {
        let line: String = if line.chars().count() > MAX_LINE_CHARS {
            line.chars().take(MAX_LINE_CHARS).chain("…".chars()).collect()
        } else {
            line.to_string()
        };
        out.push_str(&format!("{:>6}\t{}\n", i + 1, line));
    }
    if out.is_empty() {
        return Ok(format!("(no lines: file has {total} lines, offset {offset})"));
    }
    let shown_to = (offset - 1 + limit).min(total);
    if shown_to < total {
        out.push_str(&format!("…[showing lines {offset}-{shown_to} of {total}; use offset to continue]\n"));
    }
    Ok(out)
}

#[derive(Deserialize)]
struct GlobArgs {
    pattern: String,
    path: Option<String>,
}

fn glob(root: &Path, a: GlobArgs) -> Result<String> {
    let base = resolve(root, a.path.as_deref().unwrap_or("."))?;
    let matcher = Glob::new(&a.pattern).map_err(|e| Error::msg(format!("glob tidak valid: {e}")))?.compile_matcher();
    let mut hits: Vec<String> = Vec::new();
    let mut more = false;
    for entry in walker(&base).filter_map(|e| e.ok()) {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let rel = entry.path().strip_prefix(&base).unwrap_or(entry.path());
        if matcher.is_match(rel) {
            if hits.len() >= MAX_GLOB {
                more = true;
                break;
            }
            hits.push(display(root, entry.path()));
        }
    }
    hits.sort();
    if hits.is_empty() {
        return Ok("no files matched".into());
    }
    let mut out = hits.join("\n");
    if more {
        out.push_str(&format!("\n…[more than {MAX_GLOB} matches, narrow the pattern]"));
    }
    Ok(out)
}

#[derive(Deserialize)]
struct GrepArgs {
    pattern: String,
    path: Option<String>,
    glob: Option<String>,
    ignore_case: Option<bool>,
}

fn grep(root: &Path, a: GrepArgs) -> Result<String> {
    let base = resolve(root, a.path.as_deref().unwrap_or("."))?;
    let re = RegexBuilder::new(&a.pattern)
        .case_insensitive(a.ignore_case.unwrap_or(false))
        .build()
        .map_err(|e| Error::msg(format!("regex tidak valid: {e}")))?;
    let file_glob = match &a.glob {
        Some(g) => Some(Glob::new(g).map_err(|e| Error::msg(format!("glob tidak valid: {e}")))?.compile_matcher()),
        None => None,
    };
    let mut out: Vec<String> = Vec::new();
    let mut more = false;
    'files: for entry in walker(&base).filter_map(|e| e.ok()) {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        if let Some(m) = &file_glob {
            // cocokkan nama file atau path relatif, supaya "*.ts" dan "src/**/*.ts" sama-sama jalan
            let rel = entry.path().strip_prefix(&base).unwrap_or(entry.path());
            if !m.is_match(rel) && !m.is_match(entry.file_name()) {
                continue;
            }
        }
        if entry.metadata().map(|m| m.len() > MAX_GREP_FILE).unwrap_or(true) {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path()) else { continue };
        if looks_binary(&bytes) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let shown = display(root, entry.path());
        for (i, line) in text.lines().enumerate() {
            if re.is_match(line) {
                if out.len() >= MAX_GREP {
                    more = true;
                    break 'files;
                }
                let l: String = line.trim().chars().take(300).collect();
                out.push(format!("{shown}:{}: {l}", i + 1));
            }
        }
    }
    if out.is_empty() {
        return Ok("no matches".into());
    }
    let mut s = out.join("\n");
    if more {
        s.push_str(&format!("\n…[stopped at {MAX_GREP} matches, narrow the search]"));
    }
    Ok(s)
}

// ---------- lampiran & daftar file (untuk @tag di UI) ----------

const MAX_ATTACH_BYTES: u64 = 200 * 1024;
const MAX_LISTED_FILES: usize = 200_000;

/// Semua file project (relatif, pakai `/`), menghormati .gitignore. Untuk autocomplete `@file`.
pub fn list_files(root: &Path) -> Result<Vec<String>> {
    if let Some(r) = remote(root) {
        let mut out = r.files(".")?;
        out.sort();
        return Ok(out);
    }
    let base = resolve(root, ".")?;
    let mut out: Vec<String> = Vec::new();
    for entry in walker(&base).filter_map(|e| e.ok()) {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        out.push(display(&base, entry.path()));
        if out.len() >= MAX_LISTED_FILES {
            break;
        }
    }
    out.sort();
    Ok(out)
}

/// Baca file yang di-tag user. Mengembalikan (path relatif, isi). File besar dipotong.
pub fn read_attachment(root: &Path, rel: &str) -> Result<(String, String)> {
    if let Some(r) = remote(root) {
        let ssh::Read::File(mut buf) = r.read(rel, MAX_ATTACH_BYTES + 1)? else {
            return Err(Error::msg(format!("{rel} adalah folder, bukan file")));
        };
        let cut = buf.len() as u64 > MAX_ATTACH_BYTES;
        buf.truncate(MAX_ATTACH_BYTES as usize);
        if looks_binary(&buf) {
            return Err(Error::msg(format!("{rel} adalah file biner, tidak bisa dilampirkan")));
        }
        let mut content = String::from_utf8_lossy(&buf).into_owned();
        if cut {
            content.push_str("\n…[file truncated]");
        }
        return Ok((r.relative(&r.resolve(rel)?).to_string(), content));
    }
    let p = resolve(root, rel)?;
    if p.is_dir() {
        return Err(Error::msg(format!("{rel} adalah folder, bukan file")));
    }
    let size = fs::metadata(&p)?.len();
    let mut buf = Vec::new();
    fs::File::open(&p)?.take(MAX_ATTACH_BYTES).read_to_end(&mut buf)?;
    if looks_binary(&buf) {
        return Err(Error::msg(format!("{rel} adalah file biner, tidak bisa dilampirkan")));
    }
    let mut content = String::from_utf8_lossy(&buf).into_owned();
    if size > MAX_ATTACH_BYTES {
        content.push_str("\n…[file truncated]");
    }
    Ok((display(root, &p), content))
}

// ---------- tool yang menulis ----------

/// Seperti `resolve`, tapi file boleh belum ada: yang dikanonisasi adalah ancestor terdekat yang ada.
pub(crate) fn resolve_for_write(root: &Path, rel: &str) -> Result<PathBuf> {
    let root = root.canonicalize().map_err(|e| Error::msg(format!("folder sesi tidak bisa dibuka: {e}")))?;
    let p = Path::new(rel);
    let joined = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
    let mut existing = joined.as_path();
    let mut tail: Vec<&std::ffi::OsStr> = vec![];
    while !existing.exists() {
        tail.push(existing.file_name().ok_or_else(|| Error::msg(format!("path tidak valid: {rel}")))?);
        existing = existing.parent().ok_or_else(|| Error::msg(format!("path tidak valid: {rel}")))?;
    }
    let mut full = existing.canonicalize()?;
    for part in tail.into_iter().rev() {
        if part == ".." || part == "." {
            return Err(Error::msg(format!("path tidak valid: {rel}")));
        }
        full.push(part);
    }
    if !full.starts_with(&root) {
        return Err(Error::msg(format!("path di luar folder project ditolak: {rel}")));
    }
    if full.strip_prefix(&root).is_ok_and(|r| r.components().any(|c| c.as_os_str() == ".git")) {
        return Err(Error::msg("menulis ke dalam .git ditolak"));
    }
    Ok(full)
}

#[derive(Deserialize)]
struct EditArgs {
    path: String,
    old_string: String,
    new_string: String,
    replace_all: Option<bool>,
}

fn edit(root: &Path, a: EditArgs) -> Result<String> {
    if a.old_string.is_empty() {
        return Err(Error::msg("old_string kosong; gunakan write untuk membuat file"));
    }
    if a.old_string == a.new_string {
        return Err(Error::msg("old_string dan new_string sama"));
    }
    let p = resolve(root, &a.path)?;
    if p.is_dir() {
        return Err(Error::msg("path adalah folder"));
    }
    let (updated, count) = replaced(fs::read(&p)?, &a)?;
    fs::write(&p, updated)?;
    Ok(format!("Edited {} ({count} replacement{})", display(root, &p), if count == 1 { "" } else { "s" }))
}

/// Isi file setelah penggantian, dan jumlah tempat yang diganti.
fn replaced(bytes: Vec<u8>, a: &EditArgs) -> Result<(String, usize)> {
    if a.old_string.is_empty() {
        return Err(Error::msg("old_string kosong; gunakan write untuk membuat file"));
    }
    if a.old_string == a.new_string {
        return Err(Error::msg("old_string dan new_string sama"));
    }
    if looks_binary(&bytes) {
        return Err(Error::msg("file biner tidak bisa diedit"));
    }
    let content = String::from_utf8(bytes).map_err(|_| Error::msg("file bukan UTF-8, tidak bisa diedit"))?;
    // File CRLF: model biasanya menulis LF. Samakan supaya cocok, dan pertahankan CRLF di hasil.
    let crlf = content.contains("\r\n");
    let norm = |s: &str| if crlf { s.replace("\r\n", "\n").replace('\n', "\r\n") } else { s.to_string() };
    let (old, new) = (norm(&a.old_string), norm(&a.new_string));
    let count = content.matches(&old).count();
    if count == 0 {
        return Err(Error::msg("old_string tidak ditemukan; pastikan teksnya persis sama (spasi/indentasi). Baca file dulu."));
    }
    let all = a.replace_all.unwrap_or(false);
    if count > 1 && !all {
        return Err(Error::msg(format!(
            "old_string cocok di {count} tempat; tambahkan konteks agar unik atau set replace_all"
        )));
    }
    let updated = if all { content.replace(&old, &new) } else { content.replacen(&old, &new, 1) };
    Ok((updated, if all { count } else { 1 }))
}

#[derive(Deserialize)]
struct WriteArgs {
    path: String,
    content: String,
}

fn write(root: &Path, a: WriteArgs) -> Result<String> {
    let p = resolve_for_write(root, &a.path)?;
    if p.is_dir() {
        return Err(Error::msg("path adalah folder"));
    }
    let existed = p.exists();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&p, &a.content)?;
    Ok(format!(
        "{} {} ({} lines)",
        if existed { "Overwrote" } else { "Created" },
        display(root, &p),
        a.content.lines().count()
    ))
}

pub struct BashOutcome {
    pub text: String,
    pub is_error: bool,
    pub cancelled: bool,
}

const BASH_DEFAULT_MS: u64 = 120_000;
const BASH_MAX_MS: u64 = 600_000;
const BASH_PIPE_CAP: usize = 256 * 1024;

#[derive(Deserialize)]
struct BashArgs {
    command: String,
    timeout_ms: Option<u64>,
}

async fn drain<R: tokio::io::AsyncRead + Unpin>(mut r: R) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    while let Ok(n) = r.read(&mut buf).await {
        if n == 0 {
            break;
        }
        if out.len() < BASH_PIPE_CAP {
            out.extend_from_slice(&buf[..n.min(BASH_PIPE_CAP - out.len())]);
        }
    }
    out
}

/// Semua proses anak lokal dijalankan di process group sendiri supaya `kill_tree` bisa
/// mematikan seluruh pohonnya (taskkill /T di Windows, killpg di Unix).
pub(crate) fn new_group(c: &mut std::process::Command) {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(c, 0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(c, 0);
}

pub(crate) fn kill_tree(pid: Option<u32>) {
    #[cfg(windows)]
    if let Some(pid) = pid {
        // `taskkill /T` mematikan juga proses anak (powershell -> node/cargo/dll).
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(unix)]
    if let Some(pid) = pid {
        // Child ada di process group sendiri (lihat new_group), jadi satu group cukup
        // untuk captures proses anak (sh -> node/cargo/dll), sama seperti taskkill /T.
        unsafe { libc::killpg(pid as i32, libc::SIGKILL) };
    }
}

/// Jalankan perintah shell di `folder`. Tidak disandbox: karena itu selalu lewat izin.
pub async fn run_bash(folder: &Path, args: &Value, cancel: &tokio::sync::Notify) -> BashOutcome {
    let fail = |m: String| BashOutcome { text: m, is_error: true, cancelled: false };
    let a: BashArgs = match serde_json::from_value(args.clone()) {
        Ok(a) => a,
        Err(e) => return fail(format!("Error: argumen tidak valid: {e}")),
    };
    let timeout = std::time::Duration::from_millis(a.timeout_ms.unwrap_or(BASH_DEFAULT_MS).clamp(1000, BASH_MAX_MS));

    #[cfg(windows)]
    let local = || {
        let mut c = tokio::process::Command::new("powershell.exe");
        // Paksa output UTF-8 supaya karakter non-ASCII tidak rusak.
        let script = format!("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; {}", a.command);
        c.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    };
    #[cfg(not(windows))]
    let local = || {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", &a.command]);
        c
    };
    let mut cmd = match remote(folder) {
        Some(r) => {
            // Memutus ssh tidak selalu menghentikan proses di server, jadi server juga diberi batas waktu.
            let (dir, run, secs) = (ssh::quote(&r.path), ssh::quote(&a.command), timeout.as_secs());
            let script = format!("cd {dir} || exit 1; if command -v timeout >/dev/null; then exec timeout {secs} sh -c {run}; else exec sh -c {run}; fi");
            r.command(&script).into()
        }
        None => {
            let mut c = local();
            c.current_dir(folder);
            #[cfg(unix)]
            c.process_group(0); // kill_tree mematikan lewat process group
            c
        }
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(format!("Error: gagal menjalankan shell: {e}")),
    };
    let pid = child.id();
    let _tracked = remote(folder).zip(pid).map(|(r, pid)| r.track(pid));
    let out_task = tokio::spawn(drain(child.stdout.take().expect("piped")));
    let err_task = tokio::spawn(drain(child.stderr.take().expect("piped")));

    enum End {
        Exit(std::io::Result<std::process::ExitStatus>),
        Timeout,
        Cancelled,
    }
    let end = tokio::select! {
        r = child.wait() => End::Exit(r),
        _ = tokio::time::sleep(timeout) => End::Timeout,
        _ = cancel.notified() => End::Cancelled,
    };
    if !matches!(end, End::Exit(_)) {
        kill_tree(pid);
        let _ = child.kill().await;
    }
    let stdout = String::from_utf8_lossy(&out_task.await.unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&err_task.await.unwrap_or_default()).into_owned();

    let mut text = stdout.trim_end().to_string();
    if !stderr.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str("[stderr]\n");
        text.push_str(stderr.trim_end());
    }
    match end {
        End::Exit(Ok(st)) => {
            let code = st.code().unwrap_or(-1);
            if code != 0 {
                text.push_str(&format!("\n[exit code: {code}]"));
            } else if text.is_empty() {
                text = "(no output)".into();
            }
            BashOutcome { text: truncate(text), is_error: code != 0, cancelled: false }
        }
        End::Exit(Err(e)) => fail(format!("Error: {e}")),
        End::Timeout => {
            text.push_str(&format!("\n[timed out after {} s and was killed]", timeout.as_secs()));
            BashOutcome { text: truncate(text), is_error: true, cancelled: false }
        }
        End::Cancelled => BashOutcome { text: "Cancelled by user.".into(), is_error: true, cancelled: true },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        let d = std::env::temp_dir().join(format!("zcode-tools-{}-{:?}", std::process::id(), std::thread::current().id()));
        fs::remove_dir_all(&d).ok();
        fs::create_dir_all(d.join("src")).unwrap();
        fs::create_dir_all(d.join("node_modules")).unwrap();
        fs::create_dir_all(d.join(".git")).unwrap();
        fs::write(d.join(".gitignore"), "node_modules\n").unwrap();
        fs::write(d.join("src/a.rs"), "fn main() {}\n// TODO: fix\nlet x = 1;\n").unwrap();
        fs::write(d.join("src/b.ts"), "export const todo = 1;\n").unwrap();
        fs::write(d.join("node_modules/skip.rs"), "TODO ignored\n").unwrap();
        fs::write(d.join("bin.dat"), [0u8, 1, 2, 3]).unwrap();
        d
    }

    #[test]
    fn read_numbers_lines_and_paginates() {
        let d = fixture();
        let out = execute(&d, "read", &json!({"path": "src/a.rs", "offset": 2, "limit": 1})).unwrap();
        assert!(out.contains("     2\t// TODO: fix"));
        assert!(out.contains("showing lines 2-2 of 3"));
        assert!(execute(&d, "read", &json!({"path": "bin.dat"})).is_err());
        assert!(execute(&d, "read", &json!({"path": "src"})).unwrap().contains("a.rs"));
    }

    #[test]
    fn sandbox_blocks_escape() {
        let d = fixture();
        let parent = d.parent().unwrap().join(format!("zcode-secret-{}.txt", std::process::id()));
        fs::write(&parent, "secret").unwrap();
        let rel = format!("../{}", parent.file_name().unwrap().to_string_lossy());
        assert!(execute(&d, "read", &json!({"path": rel})).unwrap_err().to_string().contains("di luar folder"));
        assert!(execute(&d, "read", &json!({"path": parent.to_string_lossy()})).is_err());
        fs::remove_file(parent).ok();
    }

    #[test]
    fn glob_and_grep_respect_gitignore() {
        let d = fixture();
        let g = execute(&d, "glob", &json!({"pattern": "**/*.rs"})).unwrap();
        assert_eq!(g, "src/a.rs");
        let r = execute(&d, "grep", &json!({"pattern": "todo", "ignore_case": true})).unwrap();
        assert!(r.contains("src/a.rs:2:") && r.contains("src/b.ts:1:") && !r.contains("node_modules"));
        let only_ts = execute(&d, "grep", &json!({"pattern": "todo", "ignore_case": true, "glob": "*.ts"})).unwrap();
        assert!(only_ts.contains("b.ts") && !only_ts.contains("a.rs"));
        assert!(execute(&d, "grep", &json!({"pattern": "("})).is_err());
    }

    #[test]
    fn edit_requires_unique_match_and_keeps_crlf() {
        let d = fixture();
        let f = d.join("c.txt");
        fs::write(&f, "one\r\ntwo\r\ntwo\r\n").unwrap();
        let e = execute(&d, "edit", &json!({"path": "c.txt", "old_string": "two", "new_string": "2"})).unwrap_err();
        assert!(e.to_string().contains("2 tempat"));
        // old_string multi-baris dengan LF tetap cocok ke file CRLF
        execute(&d, "edit", &json!({"path": "c.txt", "old_string": "one\ntwo", "new_string": "uno\ndos"})).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "uno\r\ndos\r\ntwo\r\n");
        let r = execute(&d, "edit", &json!({"path": "c.txt", "old_string": "two", "new_string": "2", "replace_all": true})).unwrap();
        assert!(r.contains("1 replacement"));
        assert!(execute(&d, "edit", &json!({"path": "c.txt", "old_string": "nope", "new_string": "x"})).is_err());
        assert!(execute(&d, "edit", &json!({"path": "c.txt", "old_string": "", "new_string": "x"})).is_err());
    }

    #[test]
    fn write_creates_nested_and_is_sandboxed() {
        let d = fixture();
        let r = execute(&d, "write", &json!({"path": "new/dir/x.txt", "content": "a\nb\n"})).unwrap();
        assert!(r.starts_with("Created new/dir/x.txt"));
        assert_eq!(fs::read_to_string(d.join("new/dir/x.txt")).unwrap(), "a\nb\n");
        assert!(execute(&d, "write", &json!({"path": "new/dir/x.txt", "content": "z"})).unwrap().starts_with("Overwrote"));
        for bad in ["../outside.txt", ".git/config", "new/../../outside.txt"] {
            assert!(execute(&d, "write", &json!({"path": bad, "content": "x"})).is_err(), "{bad} harus ditolak");
        }
        assert!(!d.parent().unwrap().join("outside.txt").exists());
    }

    #[tokio::test]
    async fn bash_output_exit_code_and_timeout() {
        let d = fixture();
        let n = tokio::sync::Notify::new();
        let ok = run_bash(&d, &json!({"command": "echo halo-bash"}), &n).await;
        assert!(!ok.is_error && ok.text.contains("halo-bash"), "{}", ok.text);

        let bad = run_bash(&d, &json!({"command": "exit 3"}), &n).await;
        assert!(bad.is_error && bad.text.contains("exit code: 3"), "{}", bad.text);

        // jalan di folder sesi
        let pwd = run_bash(&d, &json!({"command": "(Get-Location).Path"}), &n).await;
        assert!(pwd.text.contains("zcode-tools-"), "{}", pwd.text);

        let t = std::time::Instant::now();
        let slow = run_bash(&d, &json!({"command": "Start-Sleep 20", "timeout_ms": 1000}), &n).await;
        assert!(slow.is_error && slow.text.contains("timed out"), "{}", slow.text);
        assert!(t.elapsed().as_secs() < 10);
    }
}

/// Ringkasan tool untuk ditampilkan di UI (Settings dan `/tools`).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    pub needs_permission: bool,
    pub params: Vec<String>,
}

pub fn info() -> Vec<ToolInfo> {
    definitions()
        .into_iter()
        .chain(crate::web::definitions())
        .chain([crate::ask::definition(), crate::subagent::definition(), crate::skills::definition()])
        .map(|d| {
            let params = d.schema["properties"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
            ToolInfo {
                name: d.name.to_string(),
                description: d.description.to_string(),
                needs_permission: needs_permission(&d.name) || d.name == "web_fetch",
                params,
            }
        })
        .collect()
}

#[cfg(test)]
mod list_tests {
    use super::*;

    #[test]
    fn lists_every_file_sorted_and_skips_junk_dirs() {
        let d = std::env::temp_dir().join(format!("zcode-list-{}", crate::db::new_id()));
        fs::create_dir_all(d.join("lib/a")).unwrap();
        fs::create_dir_all(d.join("node_modules/x")).unwrap();
        fs::create_dir_all(d.join(".dart_tool")).unwrap();
        for i in 0..300 {
            fs::write(d.join(format!("lib/a/w{i}.dart")), "x").unwrap();
        }
        fs::write(d.join("node_modules/x/skip.js"), "x").unwrap();
        fs::write(d.join(".dart_tool/skip.json"), "x").unwrap();
        let files = list_files(&d).unwrap();
        assert_eq!(files.len(), 300, "semua file terbaca, bukan hanya sebagian");
        assert!(files.windows(2).all(|w| w[0] <= w[1]));
        assert!(files.iter().all(|f| !f.contains("node_modules") && !f.contains(".dart_tool")));
        let t = info();
        assert!(t.iter().any(|x| x.name == "bash" && x.needs_permission));
        assert!(t.iter().any(|x| x.name == "read" && !x.needs_permission && x.params.contains(&"path".to_string())));
        let _ = fs::remove_dir_all(&d);
    }
}
