//! Info git minimal tanpa menjalankan proses `git`: cukup baca `.git/HEAD`.

use std::path::Path;

/// Nama branch aktif untuk `folder` (naik ke atas sampai ketemu `.git`). Detached HEAD -> 7 karakter hash.
pub fn branch(folder: &Path) -> Option<String> {
    if let Some(r) = crate::tools::remote(folder) {
        let script = format!("cd {} && git rev-parse --abbrev-ref HEAD", crate::ssh::quote(&r.path));
        return r.run(&script, None).ok().map(|o| String::from_utf8_lossy(&o).trim().to_string()).filter(|b| !b.is_empty());
    }
    for dir in folder.ancestors() {
        let dot_git = dir.join(".git");
        let git_dir = if dot_git.is_dir() {
            dot_git
        } else if dot_git.is_file() {
            // worktree / submodule: file berisi "gitdir: <path>"
            let s = std::fs::read_to_string(&dot_git).ok()?;
            let p = s.trim().strip_prefix("gitdir:")?.trim();
            let p = Path::new(p);
            if p.is_absolute() { p.to_path_buf() } else { dir.join(p) }
        } else {
            continue;
        };
        let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
        let head = head.trim();
        return Some(match head.strip_prefix("ref: refs/heads/") {
            Some(b) => b.to_string(),
            None => head.chars().take(7).collect(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_branch_and_detached_head() {
        let d = std::env::temp_dir().join(format!("zcode-git-{}", std::process::id()));
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(branch(&d.join("sub")).as_deref(), Some("feature/x"));
        std::fs::write(d.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(branch(&d).as_deref(), Some("0123456"));
        std::fs::remove_dir_all(&d).ok();
    }
}
