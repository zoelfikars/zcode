//! Tool read-only untuk agent: `read`, `glob`, `grep`.
//! Semua path di-sandbox ke folder sesi (symlink dan `..` yang keluar ditolak).

use crate::error::{Error, Result};
use globset::Glob;
use ignore::WalkBuilder;
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_OUTPUT: usize = 30_000; // karakter yang dikirim balik ke model
const MAX_READ_LINES: usize = 2000;
const MAX_LINE_CHARS: usize = 2000;
const MAX_GLOB: usize = 300;
const MAX_GREP: usize = 150;
const MAX_GREP_FILE: u64 = 2 * 1024 * 1024;

pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

pub fn definitions() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "read",
            description: "Read a text file from the project. Returns lines prefixed with line numbers. \
Use offset/limit for large files.",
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
            name: "glob",
            description: "Find files by glob pattern (e.g. \"**/*.rs\", \"src/**/*.svelte\"). \
Respects .gitignore. Returns paths relative to the working directory.",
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
            name: "grep",
            description: "Search file contents with a regular expression. Respects .gitignore. \
Returns matches as path:line: text.",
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
    ]
}

/// Ringkasan argumen untuk UI / log.
pub fn is_known(name: &str) -> bool {
    matches!(name, "read" | "glob" | "grep")
}

pub fn execute(folder: &Path, name: &str, args: &Value) -> Result<String> {
    let out = match name {
        "read" => read(folder, serde_json::from_value(args.clone())?)?,
        "glob" => glob(folder, serde_json::from_value(args.clone())?)?,
        "grep" => grep(folder, serde_json::from_value(args.clone())?)?,
        other => return Err(Error::msg(format!("tool tidak dikenal: {other}"))),
    };
    Ok(truncate(out))
}

fn truncate(mut s: String) -> String {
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
        .filter_entry(|e| e.file_name() != ".git")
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
    let mut buf = Vec::new();
    fs::File::open(&p)?.take(8 * 1024 * 1024).read_to_end(&mut buf)?;
    if looks_binary(&buf) {
        return Err(Error::msg("file biner, tidak bisa dibaca sebagai teks"));
    }
    let text = String::from_utf8_lossy(&buf);
    let offset = a.offset.unwrap_or(1).max(1);
    let limit = a.limit.unwrap_or(MAX_READ_LINES).clamp(1, MAX_READ_LINES);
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
}
