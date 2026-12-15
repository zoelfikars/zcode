//! Baca file instruksi: AGENTS.md (diutamakan) atau CLAUDE.md.
//!
//! Urutan hasil (konteks umum -> spesifik):
//!   1. global  : ~/.config/zcode/AGENTS.md, atau ~/.claude/CLAUDE.md
//!   2. project : dari root repo (folder yang punya `.git`) turun ke folder sesi.
//!      Tanpa `.git`, hanya folder sesi itu sendiri.
//! Per folder, hanya satu file dipakai: AGENTS.md kalau ada, kalau tidak CLAUDE.md.

use crate::types::InstructionFile;
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 64 * 1024;

fn read_capped(p: &Path) -> Option<String> {
    let mut s = std::fs::read_to_string(p).ok()?;
    if s.len() > MAX_BYTES {
        let mut cut = MAX_BYTES;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n…(dipotong)");
    }
    if s.trim().is_empty() { None } else { Some(s) }
}

fn pick(dir: &Path, names: &[&str], scope: &str) -> Option<InstructionFile> {
    names.iter().find_map(|n| {
        let p = dir.join(n);
        read_capped(&p).map(|content| InstructionFile {
            path: p.to_string_lossy().into_owned(),
            scope: scope.into(),
            content,
        })
    })
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

pub fn load(folder: &Path) -> Vec<InstructionFile> {
    let mut out = vec![];

    if let Some(h) = home() {
        let g = pick(&h.join(".config").join("zcode"), &["AGENTS.md"], "global")
            .or_else(|| pick(&h.join(".claude"), &["CLAUDE.md"], "global"));
        out.extend(g);
    }

    // Kumpulkan folder dari folder sesi naik sampai root repo.
    let mut dirs: Vec<&Path> = vec![];
    let mut found_root = false;
    for d in folder.ancestors() {
        dirs.push(d);
        if d.join(".git").exists() {
            found_root = true;
            break;
        }
    }
    if !found_root {
        dirs.truncate(1);
    }
    for d in dirs.into_iter().rev() {
        out.extend(pick(d, &["AGENTS.md", "CLAUDE.md"], "project"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_agents_over_claude_and_walks_to_git_root() {
        let root = std::env::temp_dir().join(format!("zcode-test-{}", std::process::id()));
        let sub = root.join("a").join("b");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("CLAUDE.md"), "root claude").unwrap();
        std::fs::write(sub.join("AGENTS.md"), "sub agents").unwrap();
        std::fs::write(sub.join("CLAUDE.md"), "sub claude").unwrap();

        let files: Vec<_> = load(&sub).into_iter().filter(|f| f.scope == "project").collect();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].content, "root claude");
        assert_eq!(files[1].content, "sub agents");
        std::fs::remove_dir_all(&root).ok();
    }
}
