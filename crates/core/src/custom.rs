//! Slash command buatan user: tiap file `.md` jadi satu command, isinya prompt yang dikirim.
//!
//! Dicari di (yang lebih bawah menimpa nama yang sama):
//!   1. `~/.claude/commands`, `~/.zcode/commands`          — berlaku di semua sesi
//!   2. `<project>/.claude/commands`, `<project>/.zcode/commands`
//! Nama command = nama file. Frontmatter `description:` (opsional) tampil di popup.

use crate::error::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCommand {
    pub name: String,
    pub description: String,
    pub body: String,
    pub scope: &'static str,
    pub path: String,
}

/// `folder = None` (chat biasa) hanya membaca command global.
pub fn list(folder: Option<&Path>) -> Vec<CustomCommand> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    list_from(home.as_deref(), folder)
}

fn list_from(home: Option<&Path>, folder: Option<&Path>) -> Vec<CustomCommand> {
    let mut found = BTreeMap::new();
    for (root, scope) in [(home, "global"), (folder, "project")] {
        let Some(root) = root else { continue };
        for dir in [".claude", ".zcode"] {
            let Ok(entries) = std::fs::read_dir(root.join(dir).join("commands")) else { continue };
            for path in entries.flatten().map(|e| e.path()) {
                if let Some(c) = read(&path, scope) {
                    found.insert(c.name.clone(), c);
                }
            }
        }
    }
    found.into_values().collect()
}

/// Buat `<root>/.zcode/commands/<name>.md`. `scope`: "project" (perlu `folder`) atau "global".
/// File yang sudah ada tidak pernah ditimpa.
pub fn create(folder: Option<&Path>, scope: &str, name: &str, description: &str, body: &str) -> Result<String> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    let root = match scope {
        "project" => folder.ok_or_else(|| Error::msg("this session has no project folder"))?.to_path_buf(),
        "global" => home.ok_or_else(|| Error::msg("home folder not found"))?,
        other => return Err(Error::msg(format!("unknown scope: {other}"))),
    };
    create_in(&root, name, description, body)
}

/// Nama dipakai sebagai nama file/folder, jadi dibatasi ketat supaya tidak bisa keluar dari folder.
pub(crate) fn check_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 40
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if valid { Ok(()) } else { Err(Error::msg("name may only use a-z, 0-9, - and _ (max 40)")) }
}

fn create_in(root: &Path, name: &str, description: &str, body: &str) -> Result<String> {
    check_name(name)?;
    if body.trim().is_empty() {
        return Err(Error::msg("prompt is empty"));
    }
    let dir = root.join(".zcode").join("commands");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{name}.md"));
    let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(Error::msg(format!("{} already exists", path.display())));
        }
        Err(e) => return Err(e.into()),
    };
    let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let front = if description.is_empty() { String::new() } else { format!("---\ndescription: {description}\n---\n") };
    file.write_all(format!("{front}{}\n", body.trim()).as_bytes())?;
    Ok(path.to_string_lossy().into_owned())
}

fn read(path: &Path, scope: &'static str) -> Option<CustomCommand> {
    if !path.extension()?.eq_ignore_ascii_case("md") {
        return None;
    }
    let name = path.file_stem()?.to_str()?.to_lowercase();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?.replace("\r\n", "\n");
    let text = text.trim_start_matches('\u{feff}');
    let (front, body) = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---"))
        .map_or(("", text), |(f, b)| (f, b));
    let body = body.trim().to_string();
    if body.is_empty() {
        return None;
    }
    let description = front
        .lines()
        .find_map(|l| l.strip_prefix("description:"))
        .map(|d| d.trim().trim_matches(['"', '\'']).to_string())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| body.lines().next().unwrap_or("").trim_start_matches('#').trim().to_string());
    let path = path.to_string_lossy().into_owned();
    Some(CustomCommand { name, description: description.chars().take(120).collect(), body, scope, path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_frontmatter_and_project_overrides_global() {
        let root = std::env::temp_dir().join(format!("zcode-cmd-{}", std::process::id()));
        let (home, proj) = (root.join("home"), root.join("proj"));
        let write = |base: &Path, rel: &str, content: &str| {
            let p = base.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        };
        write(&home, ".claude/commands/review.md", "global review");
        write(&home, ".zcode/commands/Halo.md", "# Sapa\nhalo");
        write(&proj, ".zcode/commands/review.md", "---\r\ndescription: \"Cek kode\"\r\n---\r\nReview $ARGUMENTS\r\n");
        write(&proj, ".zcode/commands/kosong.md", "  \n");
        write(&proj, ".zcode/commands/catatan.txt", "bukan command");

        let all = list_from(Some(&home), Some(&proj));
        assert_eq!(all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["halo", "review"]);
        assert_eq!(all[0].description, "Sapa");
        assert_eq!((all[1].description.as_str(), all[1].body.as_str(), all[1].scope), ("Cek kode", "Review $ARGUMENTS", "project"));
        assert_eq!(list_from(Some(&home), None)[1].body, "global review");
        // buat baru lalu terbaca; tidak menimpa; nama yang bisa keluar folder ditolak
        create_in(&proj, "uji", "Dua\nbaris", " isi $1 ").unwrap();
        let made = list_from(None, Some(&proj)).into_iter().find(|c| c.name == "uji").unwrap();
        assert_eq!((made.description.as_str(), made.body.as_str()), ("Dua baris", "isi $1"));
        assert!(create_in(&proj, "uji", "", "lain").is_err());
        for bad in ["", "../x", "a b", "a.b", "Besar"] {
            assert!(create_in(&proj, bad, "", "isi").is_err(), "{bad:?}");
        }
        std::fs::remove_dir_all(&root).ok();
    }
}
