//! Git untuk panel samping: perubahan, riwayat, dan aksi yang diklik user (stage, commit, push, dst.).

use crate::error::{Error, Result};
use crate::ssh;
use crate::tools::{remote, resolve};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::Duration;

const MAX_DIFF_BYTES: usize = 200 * 1024;
/// Cukup untuk push/pull besar; sesudahnya git dimatikan supaya panel tidak menggantung.
const TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// Relatif terhadap root repo.
    pub path: String,
    pub old_path: Option<String>,
    /// M, A, D, R, U (konflik), atau ? (belum dilacak)
    pub status: String,
    pub staged: bool,
    pub unstaged: bool,
    /// Huruf status perubahan yang belum di-stage.
    pub work: String,
}

#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub branch: String,
    pub branches: Vec<String>,
    pub upstream: bool,
    pub ahead: u32,
    pub behind: u32,
    pub stashes: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshStatus {
    pub remote: String,
    pub host: String,
    pub keys: Vec<String>,
    pub is_ssh: bool,
    pub on_remote: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unlock {
    pub key_path: String,
    pub passphrase: String,
    pub remember: bool,
}

/// Passphrase yang diizinkan untuk sesi aplikasi ini saja.
static UNLOCKED: LazyLock<Mutex<std::collections::HashMap<String, (String, String)>>> = LazyLock::new(Default::default);

/// Aksi dari panel Changes. `paths` kosong = semuanya.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Op {
    Stage { paths: Vec<String> },
    Unstage { paths: Vec<String> },
    Discard { tracked: Vec<String>, untracked: Vec<String> },
    Commit { message: String, amend: bool, all: bool },
    Switch { branch: String },
    Create { branch: String },
    Fetch,
    Pull,
    Push,
    Stash,
    StashPop,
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

fn git_with_env(dir: &Path, args: &[&str], extra: &[(String, String)]) -> Result<Vec<u8>> {
    // fsmonitor dimatikan: config repo tidak boleh bisa menjalankan program hanya karena dilihat.
    const FLAGS: [&str; 5] = ["-c", "core.fsmonitor=false", "-c", "core.quotepath=off", "--literal-pathspecs"];
    // tidak ada terminal: git tidak boleh menunggu password atau editor
    const ENV: [(&str, &str); 3] = [("GIT_OPTIONAL_LOCKS", "0"), ("GIT_TERMINAL_PROMPT", "0"), ("GIT_EDITOR", "true")];
    if let Some(r) = remote(dir) {
        let env: String = ENV.iter().map(|(k, v)| format!("{k}={v} ")).collect();
        let args: Vec<String> = FLAGS.iter().chain(args).map(|a| ssh::quote(a)).collect();
        return r.run_for(&format!("cd {} && {env}git {}", ssh::quote(&r.path), args.join(" ")), None, TIMEOUT);
    }
    let mut c = Command::new("git");
    c.args(FLAGS).args(args).current_dir(dir).envs(ENV);
    for (key, value) in extra {
        c.env(key, value);
    }
    if std::env::var_os("APPDIR").is_some() {
        c.env_remove("LD_LIBRARY_PATH");
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    crate::tools::new_group(&mut c);
    let failed = |e: std::io::Error| Error::msg(format!("git tidak bisa dijalankan: {e}"));
    let child = c.spawn().map_err(failed)?;
    let pid = child.id();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = rx.recv_timeout(TIMEOUT).map_err(|_| {
        crate::tools::kill_tree(Some(pid));
        Error::msg("git terlalu lama, dihentikan")
    })?;
    let out = out.map_err(failed)?;
    if !out.status.success() {
        let text = if out.stderr.trim_ascii().is_empty() { &out.stdout } else { &out.stderr };
        return Err(Error::msg(String::from_utf8_lossy(text).trim().to_string()));
    }
    Ok(out.stdout)
}

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    git_with_env(dir, args, &[])
}

fn text(dir: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&git(dir, args)?).into_owned())
}

pub fn info(folder: &Path) -> Result<Info> {
    let mut info = Info::default();
    for line in text(folder, &["status", "--porcelain=v2", "--branch", "--show-stash", "--untracked-files=no"])?.lines() {
        let Some((key, value)) = line.strip_prefix("# ").and_then(|l| l.split_once(' ')) else { continue };
        match key {
            "branch.head" => info.branch = value.into(),
            "branch.upstream" => info.upstream = true,
            "stash" => info.stashes = value.parse().unwrap_or(0),
            "branch.ab" => {
                let mut n = value.split(' ').map(|v| v[1..].parse().unwrap_or(0));
                (info.ahead, info.behind) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
            }
            _ => {}
        }
    }
    for r in text(folder, &["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"])?.lines() {
        let name = r.strip_prefix("refs/heads/").or_else(|| r.strip_prefix("refs/remotes/").and_then(|r| r.split_once('/')).map(|(_, n)| n));
        if let Some(n) = name.filter(|n| *n != "HEAD" && !info.branches.iter().any(|b| b == n)) {
            info.branches.push(n.into());
        }
    }
    Ok(info)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

fn parse_ssh_remote(remote: &str) -> Option<String> {
    if let Some(rest) = remote.strip_prefix("ssh://") {
        let authority = rest.split('/').next()?;
        let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        let host = host.rsplit_once(':').map_or(host, |(host, _)| host);
        return (!host.is_empty()).then(|| host.to_string());
    }
    let (user_host, _) = remote.split_once(':')?;
    user_host.rsplit_once('@').map(|(_, host)| host.to_string()).filter(|host| !host.is_empty() && !host.contains('/'))
}

fn config(root: &Path, key: &str) -> Option<String> {
    text(root, &["config", "--get", key]).ok().map(|value| value.trim().to_string()).filter(|value| !value.is_empty())
}

fn ssh_keys(host: &str) -> Vec<String> {
    let mut keys = Vec::new();
    if let Ok(out) = Command::new("ssh")
        .args(["-G", host])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some(path) = line.strip_prefix("identityfile ") {
                let path = expand_home(path.trim());
                if path.is_file() {
                    keys.push(path.to_string_lossy().into_owned());
                }
            }
        }
    }
    if let Some(home) = home_dir()
        && let Ok(entries) = std::fs::read_dir(home.join(".ssh"))
    {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("id_") && !name.ends_with(".pub") && entry.path().is_file() {
                keys.push(entry.path().to_string_lossy().into_owned());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    keys.retain(|key| seen.insert(key.clone()));
    keys
}

/// Remote push dan key SSH lokal yang bisa dipakai untuk membukanya.
pub fn ssh_status(folder: &Path) -> Result<SshStatus> {
    let on_remote = crate::tools::remote(folder).is_some();
    let root = root(folder)?;
    let branch = text(&root, &["branch", "--show-current"]).unwrap_or_default().trim().to_string();
    let mut remote_name = config(&root, &format!("branch.{branch}.remote")).unwrap_or_else(|| "origin".into());
    if remote_name == "." {
        remote_name = "origin".into();
    }
    if let Some(push_remote) = config(&root, &format!("branch.{branch}.pushRemote")) {
        remote_name = push_remote;
    }
    let remote = text(&root, &["remote", "get-url", "--push", &remote_name])
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| config(&root, &format!("remote.{remote_name}.pushurl")))
        .or_else(|| config(&root, &format!("remote.{remote_name}.url")))
        .unwrap_or_default();
    let host = parse_ssh_remote(&remote).unwrap_or_default();
    let is_ssh = !host.is_empty();
    let keys = if is_ssh && !on_remote { ssh_keys(&host) } else { Vec::new() };
    Ok(SshStatus { remote, host, keys, is_ssh, on_remote })
}

fn push_env(status: &SshStatus, unlock: Option<&Unlock>) -> Result<Vec<(String, String)>> {
    let mut env = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        env.push(("SSH_ASKPASS".into(), exe.to_string_lossy().into_owned()));
        env.push(("SSH_ASKPASS_REQUIRE".into(), "force".into()));
    }
    if cfg!(unix) && std::env::var_os("DISPLAY").is_none() {
        env.push(("DISPLAY".into(), ":0".into()));
    }
    env.push(("GIT_SSH_VARIANT".into(), "ssh".into()));

    let selected = unlock.map(|u| (u.key_path.clone(), u.passphrase.clone())).or_else(|| {
        UNLOCKED.lock().ok().and_then(|keys| keys.get(&status.remote).cloned())
    });
    if let Some((key, passphrase)) = selected {
        let key = expand_home(&key);
        if !key.is_file() {
            return Err(Error::msg("file SSH key tidak ditemukan"));
        }
        let key = key.to_string_lossy().into_owned();
        env.push(("ZCODE_KEY_PATH".into(), key.clone()));
        env.push(("ZCODE_KEY_PASSPHRASE".into(), passphrase));
        env.push(("GIT_SSH_COMMAND".into(), format!("ssh -i {} -o IdentitiesOnly=yes", ssh::quote(&key))));
        if let Some(unlock) = unlock
            && unlock.remember
        {
            UNLOCKED.lock().map_err(|_| Error::msg("gagal menyimpan session SSH"))?.insert(status.remote.clone(), (key, unlock.passphrase.clone()));
        }
    } else {
        env.push(("ZCODE_KEY_PATH".into(), String::new()));
        env.push(("ZCODE_KEY_PASSPHRASE".into(), String::new()));
    }
    Ok(env)
}

fn push(root: &Path, unlock: Option<Unlock>) -> Result<()> {
    if unlock.is_some() && crate::tools::remote(root).is_some() {
        return Err(Error::msg("passphrase key lokal tidak bisa digunakan untuk push dari server SSH"));
    }
    let status = ssh_status(root)?;
    let has_upstream = info(root)?.upstream;
    let args: &[&str] = if has_upstream { &["push", "-q"] } else { &["push", "-q", "-u", "origin", "HEAD"] };
    let env = push_env(&status, unlock.as_ref())?;
    match git_with_env(root, args, &env) {
        Ok(_) => Ok(()),
        Err(e) => {
            let text = e.to_string();
            let auth = ["permission denied (publickey)", "incorrect passphrase", "could not read passphrase", "enter passphrase for key"]
                .iter()
                .any(|part| text.to_ascii_lowercase().contains(part));
            if auth {
                Err(Error::msg(format!("SSH_AUTH_REQUIRED:{text}")))
            } else {
                Err(e)
            }
        }
    }
}

/// Buka passphrase key lokal lalu ulangi push.
pub fn push_with_unlock(folder: &Path, unlock: Unlock) -> Result<()> {
    let root = root(folder)?;
    push(&root, Some(unlock))
}

pub fn run(folder: &Path, op: Op) -> Result<()> {
    let root = root(folder)?;
    let with = |head: &[&str], paths: &[String]| {
        let mut args = head.to_vec();
        if !paths.is_empty() {
            args.push("--");
            args.extend(paths.iter().map(String::as_str));
        }
        git(&root, &args).map(drop)
    };
    let branch_name = |b: &str| if b.is_empty() || b.starts_with('-') { Err(Error::msg("nama branch tidak valid")) } else { Ok(()) };
    match op {
        Op::Stage { paths } => with(&["add", "-A"], &paths),
        Op::Unstage { paths } => with(&["reset", "-q"], &paths),
        Op::Discard { tracked, untracked } => {
            if !tracked.is_empty() {
                with(&["checkout", "-q"], &tracked)?;
            }
            untracked.iter().try_for_each(|p| crate::workspace::delete(&root, p))
        }
        Op::Commit { message, amend, all } => {
            let message = message.trim();
            if message.is_empty() && !amend {
                return Err(Error::msg("isi pesan commit dulu"));
            }
            if all {
                with(&["add", "-A"], &[])?;
            }
            let mut args = vec!["commit", "-q"];
            if amend {
                args.push("--amend");
            }
            if message.is_empty() {
                args.push("--no-edit");
            } else {
                args.extend(["-m", message]);
            }
            with(&args, &[])
        }
        Op::Switch { branch } => branch_name(&branch).and_then(|_| with(&["switch", "-q", &branch], &[])),
        Op::Create { branch } => branch_name(&branch).and_then(|_| with(&["switch", "-q", "-c", &branch], &[])),
        Op::Fetch => with(&["fetch", "--all", "--prune", "-q"], &[]),
        Op::Pull => with(&["pull", "-q"], &[]),
        Op::Push => push(&root, None),
        Op::Stash => with(&["stash", "push", "-q", "--include-untracked"], &[]),
        Op::StashPop => with(&["stash", "pop", "-q"], &[]),
    }
}

/// Bahan untuk menulis pesan commit: yang sudah di-stage, atau semuanya kalau belum ada.
pub(crate) fn pending(folder: &Path) -> Result<String> {
    let root = root(folder)?;
    let flags = ["--no-color", "--no-ext-diff", "--no-textconv", "-M"];
    let diff = |extra: &str| text(&root, &[&["diff"], &flags[..], &[extra]].concat());
    let mut body = diff("--cached")?;
    if body.is_empty() {
        body = text(&root, &["status", "--short", "--untracked-files=all"])? + &diff("--patch")?;
    }
    if body.trim().is_empty() {
        return Err(Error::msg("tidak ada perubahan untuk di-commit"));
    }
    let history = text(&root, &["log", "-8", "--format=- %s"]).unwrap_or_default();
    Ok(format!("Recent commit subjects:\n{history}\nChanges:\n{}", clip(body.into_bytes())))
}

fn root(folder: &Path) -> Result<PathBuf> {
    let not_repo = |_| Error::msg("folder ini bukan repository git");
    if let Some(r) = remote(folder) {
        // relatif ("../../"), jadi tidak bergantung pada bentuk path yang dipakai git di server
        let up = git(folder, &["rev-parse", "--show-cdup"]).map_err(not_repo)?;
        let ups = String::from_utf8_lossy(&up).matches("../").count();
        let mut parts: Vec<&str> = r.path.split('/').collect();
        parts.truncate(parts.len() - ups.min(parts.len() - 1));
        return Ok(PathBuf::from(r.url(&if parts.len() == 1 { "/".to_string() } else { parts.join("/") })));
    }
    let out = git(folder, &["rev-parse", "--show-toplevel"]).map_err(not_repo)?;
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
        let work = match (status, y) {
            ("?" | "U", _) => status,
            (_, 'D') => "D",
            _ => "M",
        };
        changes.push(Change {
            path: path.to_string(),
            old_path,
            status: status.into(),
            staged: !matches!(x, ' ' | '?') && status != "U",
            unstaged: y != ' ' || status == "U",
            work: work.into(),
        });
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

/// `staged`: index terhadap HEAD; selain itu file kerja terhadap index. File baru tampil sebagai tambahan.
pub fn diff(folder: &Path, change_path: &str, old_path: Option<&str>, untracked: bool, staged: bool) -> Result<String> {
    let root = root(folder)?;
    if untracked {
        let mut buf = Vec::new();
        match remote(&root) {
            Some(r) => {
                if let ssh::Read::File(bytes) = r.read(change_path, MAX_DIFF_BYTES as u64 + 1)? {
                    buf = bytes;
                }
            }
            None => {
                std::fs::File::open(resolve(&root, change_path)?)?.take(MAX_DIFF_BYTES as u64 + 1).read_to_end(&mut buf)?;
            }
        }
        if buf.iter().take(8000).any(|&b| b == 0) {
            return Ok("Binary file".into());
        }
        return Ok(clip(buf).lines().map(|l| format!("+{l}\n")).collect());
    }
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.extend(old_path.filter(|_| staged));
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
        assert_eq!(got, [("a.rs", "M", false), ("b.rs", "A", true), ("new name.rs", "R", true), ("c.txt", "?", false), ("d", "D", false), ("e", "U", false)]);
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
        let m = diff(&d, "a.txt", None, false, false).unwrap();
        assert!(m.contains("-satu") && m.contains("+dua"), "{m}");
        assert_eq!(diff(&d, "sub/baru.txt", None, true, false).unwrap(), "+halo\n");
        assert!(diff(&d, "../x", None, true, false).is_err());

        let commits = log(&d, 10).unwrap();
        assert_eq!(commits.len(), 3);
        assert_eq!(commits[0].subject, "gabung");
        assert_eq!(commits[0].parents.len(), 2);
        assert!(commits[0].refs.iter().any(|r| r.contains("main")), "{:?}", commits[0].refs);
        assert!(show(&d, &commits[1].hash).unwrap().contains("b.txt"));
        assert!(show(&d, "--output=x").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn stage_commit_discard_and_branch() {
        let dir = std::env::temp_dir().join(format!("zcode-git-{}", crate::db::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |args: &[&str]| git(&dir, args).unwrap();
        sh(&["init", "-q", "-b", "main"]);
        sh(&["config", "user.email", "t@t"]);
        sh(&["config", "user.name", "t"]);
        sh(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("a.txt"), "1\n").unwrap();
        let go = |op| run(&dir, op).unwrap();
        go(Op::Stage { paths: vec![] });
        assert!(status(&dir).unwrap()[0].staged);
        go(Op::Unstage { paths: vec!["a.txt".into()] });
        assert!(!status(&dir).unwrap()[0].staged);
        go(Op::Commit { message: "satu".into(), amend: false, all: true });
        std::fs::write(dir.join("a.txt"), "2\n").unwrap();
        go(Op::Stage { paths: vec![] });
        std::fs::write(dir.join("a.txt"), "3\n").unwrap();
        let c = status(&dir).unwrap();
        assert!(c[0].staged && c[0].unstaged && c[0].work == "M");
        assert!(diff(&dir, "a.txt", None, false, true).unwrap().contains("+2"));
        assert!(diff(&dir, "a.txt", None, false, false).unwrap().contains("+3"));
        assert!(pending(&dir).unwrap().contains("+2"));
        go(Op::Discard { tracked: vec!["a.txt".into()], untracked: vec![] });
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap().trim(), "2");
        go(Op::Commit { message: String::new(), amend: true, all: false });
        go(Op::Create { branch: "fitur".into() });
        let i = info(&dir).unwrap();
        assert_eq!((i.branch.as_str(), i.upstream, i.branches.len()), ("fitur", false, 2));
        std::fs::write(dir.join("a.txt"), "4\n").unwrap();
        go(Op::Stash);
        assert_eq!(info(&dir).unwrap().stashes, 1);
        go(Op::StashPop);
        go(Op::Discard { tracked: vec!["a.txt".into()], untracked: vec![] });
        go(Op::Switch { branch: "main".into() });
        assert!(run(&dir, Op::Switch { branch: "-f".into() }).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
