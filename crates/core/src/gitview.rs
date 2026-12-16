//! Tampilan git read-only untuk panel samping: perubahan belum di-commit dan riwayat commit.
//! Tidak pernah mengubah repo (tanpa stage/commit/checkout).

use crate::error::{Error, Result};
use crate::tools::resolve;
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_DIFF_BYTES: usize = 200 * 1024;

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// Relatif terhadap root repo.
    pub path: String,
    pub old_path: Option<String>,
    /// M, A, D, R, U (konflik), atau ? (belum dilacak)
    pub status: String,
    pub staged: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    /// detik sejak epoch
    pub time: i64,
    pub refs: Vec<String>,
    pub subject: String,
}

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut c = Command::new("git");
    // fsmonitor dimatikan: config repo tidak boleh bisa menjalankan program hanya karena dilihat.
    c.args(["-c", "core.fsmonitor=false", "-c", "core.quotepath=off", "--literal-pathspecs"])
        .args(args)
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
    let out = c.output().map_err(|e| Error::msg(format!("git tidak bisa dijalankan: {e}")))?;
    if !out.status.success() {
        return Err(Error::msg(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(out.stdout)
}

fn root(folder: &Path) -> Result<PathBuf> {
    let out = git(folder, &["rev-parse", "--show-toplevel"]).map_err(|_| Error::msg("folder ini bukan repository git"))?;
    Ok(PathBuf::from(String::from_utf8_lossy(&out).trim()))
}

fn has_head(root: &Path) -> bool {
    git(root, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok()
}

pub fn status(folder: &Path) -> Result<Vec<Change>> {
    let root = root(folder)?;
    let out = git(&root, &["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
    Ok(parse_status(&String::from_utf8_lossy(&out)))
}

fn parse_status(out: &str) -> Vec<Change> {
    let mut fields = out.split('\0').filter(|s| !s.is_empty());
    let mut changes = Vec::new();
    while let Some(entry) = fields.next() {
        let (Some(code), Some(path)) = (entry.get(..2), entry.get(3..)) else { continue };
        let (x, y) = (code.as_bytes()[0] as char, code.as_bytes()[1] as char);
        // Rename/copy membawa path lama sebagai field berikutnya.
        let old_path = if matches!(x, 'R' | 'C') { fields.next().map(str::to_string) } else { None };
        let status = match (x, y) {
            ('?', _) => "?",
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => "U",
            ('R', _) | ('C', _) => "R",
            ('A', _) => "A",
            ('D', _) | (_, 'D') => "D",
            _ => "M",
        };
        changes.push(Change { path: path.to_string(), old_path, status: status.into(), staged: !matches!(x, ' ' | '?') });
    }
    changes
}

fn clip(mut bytes: Vec<u8>) -> String {
    let cut = bytes.len() > MAX_DIFF_BYTES;
    bytes.truncate(MAX_DIFF_BYTES);
    let mut s = String::from_utf8_lossy(&bytes).into_owned();
    if cut {
        s.push_str("\n…[diff truncated]");
    }
    s
}

/// Diff satu file terhadap HEAD (staged + unstaged). File baru ditampilkan seluruhnya sebagai tambahan.
pub fn diff(folder: &Path, change_path: &str, old_path: Option<&str>, untracked: bool) -> Result<String> {
    let root = root(folder)?;
    if untracked {
        let p = resolve(&root, change_path)?;
        let mut buf = Vec::new();
        std::fs::File::open(p)?.take(MAX_DIFF_BYTES as u64 + 1).read_to_end(&mut buf)?;
        if buf.iter().take(8000).any(|&b| b == 0) {
            return Ok("Binary file".into());
        }
        return Ok(clip(buf).lines().map(|l| format!("+{l}\n")).collect());
    }
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M"];
    args.push(if has_head(&root) { "HEAD" } else { "--cached" });
    args.push("--");
    args.extend(old_path);
    args.push(change_path);
    Ok(clip(git(&root, &args)?))
}

pub fn log(folder: &Path, limit: u32) -> Result<Vec<Commit>> {
    let root = root(folder)?;
    if !has_head(&root) {
        return Ok(vec![]);
    }
    let n = format!("-n{}", limit.clamp(1, 2000));
    let out = git(&root, &[
        "log", "--branches", "--remotes", "--tags", "HEAD", "--date-order", &n,
        "--pretty=format:%H%x1f%P%x1f%an%x1f%at%x1f%D%x1f%s%x1e",
    ])?;
    Ok(String::from_utf8_lossy(&out)
        .split('\u{1e}')
        .filter_map(|record| {
            let f: Vec<&str> = record.trim_start_matches('\n').split('\u{1f}').collect();
            let [hash, parents, author, time, refs, subject] = f[..] else { return None };
            Some(Commit {
                hash: hash.into(),
                parents: parents.split_whitespace().map(str::to_string).collect(),
                author: author.into(),
                time: time.parse().unwrap_or(0),
                refs: refs.split(", ").filter(|r| !r.is_empty()).map(str::to_string).collect(),
                subject: subject.into(),
            })
        })
        .collect())
}

/// Ringkasan + patch satu commit.
pub fn show(folder: &Path, hash: &str) -> Result<String> {
    if hash.len() < 7 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::msg("hash commit tidak valid"));
    }
    let root = root(folder)?;
    Ok(clip(git(&root, &["show", "--no-color", "--no-ext-diff", "--no-textconv", "--stat", "--patch", hash, "--"])?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain() {
        let c = parse_status(" M a.rs\0A  b.rs\0R  new name.rs\0old.rs\0?? c.txt\0 D d\0UU e\0");
        let got: Vec<_> = c.iter().map(|c| (c.path.as_str(), c.status.as_str(), c.staged)).collect();
        assert_eq!(got, [("a.rs", "M", false), ("b.rs", "A", true), ("new name.rs", "R", true), ("c.txt", "?", false), ("d", "D", false), ("e", "U", true)]);
        assert_eq!(c[2].old_path.as_deref(), Some("old.rs"));
    }

    #[test]
    fn reads_a_real_repo() {
        let d = std::env::temp_dir().join(format!("zcode-git-{}", crate::db::new_id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        assert!(status(&d).is_err(), "bukan repo");
        let run = |a: &[&str]| {
            git(&d, &[&["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"], a].concat()).unwrap()
        };
        run(&["init", "-q", "-b", "main"]);
        assert!(log(&d, 10).unwrap().is_empty());
        std::fs::write(d.join("a.txt"), "satu\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "awal"]);
        run(&["checkout", "-qb", "fitur"]);
        std::fs::write(d.join("b.txt"), "b\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "fitur b"]);
        run(&["checkout", "-q", "main"]);
        run(&["merge", "-q", "--no-ff", "fitur", "-m", "gabung"]);
        std::fs::write(d.join("a.txt"), "dua\n").unwrap();
        std::fs::write(d.join("sub/baru.txt"), "halo\n").unwrap();

        // dari subfolder pun path tetap relatif ke root repo
        let changes = status(&d.join("sub")).unwrap();
        let got: Vec<_> = changes.iter().map(|c| (c.path.as_str(), c.status.as_str())).collect();
        assert_eq!(got, [("a.txt", "M"), ("sub/baru.txt", "?")]);
        let m = diff(&d, "a.txt", None, false).unwrap();
        assert!(m.contains("-satu") && m.contains("+dua"), "{m}");
        assert_eq!(diff(&d, "sub/baru.txt", None, true).unwrap(), "+halo\n");
        assert!(diff(&d, "../x", None, true).is_err());

        let commits = log(&d, 10).unwrap();
        assert_eq!(commits.len(), 3);
        assert_eq!(commits[0].subject, "gabung");
        assert_eq!(commits[0].parents.len(), 2);
        assert!(commits[0].refs.iter().any(|r| r.contains("main")), "{:?}", commits[0].refs);
        assert!(show(&d, &commits[1].hash).unwrap().contains("b.txt"));
        assert!(show(&d, "--output=x").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
