//! Project di server lain lewat `ssh` bawaan sistem (login pakai key, atau password di Credential Manager).
//! Folder sesi berbentuk `ssh://[user@]host[:port]/path`; server cukup punya `sh` dan coreutils.

use crate::error::{Error, Result};
use crate::secrets;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zeroize::Zeroize;

const ASKPASS_ADDR: &str = "ZCODE_ASKPASS_ADDR";
const ASKPASS_TOKEN: &str = "ZCODE_ASKPASS_TOKEN";

enum AskSecret {
    Password(Option<String>),
    Passphrase { key_path: String, secret: String },
}

pub(crate) struct AskpassGuard {
    addr: SocketAddr,
    token: String,
    done: Arc<AtomicBool>,
    secret: Arc<Mutex<AskSecret>>,
}

impl AskpassGuard {
    fn start(secret: AskSecret) -> Option<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let addr = listener.local_addr().ok()?;
        let token = crate::db::new_id();
        let done = Arc::new(AtomicBool::new(false));
        let secret = Arc::new(Mutex::new(secret));
        let (t_tok, t_done, t_sec) = (token.clone(), done.clone(), secret.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if t_done.load(Ordering::SeqCst) {
                    break;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut reader = BufReader::new(&stream);
                let (mut tok_line, mut q_line) = (String::new(), String::new());
                if reader.read_line(&mut tok_line).is_err() || reader.read_line(&mut q_line).is_err() {
                    continue;
                }
                if tok_line.trim_end_matches(['\r', '\n']) != t_tok {
                    continue;
                }
                let question = q_line.trim_end_matches(['\r', '\n']);
                let asked = question.to_lowercase();
                let mut reply = None;
                if let Ok(mut guard) = t_sec.lock() {
                    match &mut *guard {
                        AskSecret::Password(opt) if asked.contains("password") => {
                            reply = opt.take();
                            t_done.store(true, Ordering::SeqCst);
                        }
                        AskSecret::Passphrase { key_path, secret } if asked.contains("passphrase") => {
                            let name = std::path::Path::new(key_path.as_str())
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            if !secret.is_empty() && !name.is_empty() && (question.contains(key_path.as_str()) || question.contains(&name)) {
                                reply = Some(secret.clone());
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(mut val) = reply {
                    let mut w = stream;
                    let _ = writeln!(w, "{val}");
                    val.zeroize();
                }
                if t_done.load(Ordering::SeqCst) {
                    break;
                }
            }
        });
        Some(Self { addr, token, done, secret })
    }

    pub(crate) fn password(secret: String) -> Option<Self> {
        Self::start(AskSecret::Password(Some(secret)))
    }

    pub(crate) fn passphrase(key_path: String, secret: String) -> Option<Self> {
        Self::start(AskSecret::Passphrase { key_path, secret })
    }

    pub(crate) fn envs(&self) -> Vec<(&'static str, String)> {
        let Ok(exe) = std::env::current_exe() else { return vec![] };
        vec![
            ("SSH_ASKPASS", exe.to_string_lossy().into_owned()),
            ("SSH_ASKPASS_REQUIRE", "force".into()),
            (ASKPASS_ADDR, self.addr.to_string()),
            (ASKPASS_TOKEN, self.token.clone()),
        ]
    }
}

impl Drop for AskpassGuard {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.secret.lock() {
            match &mut *guard {
                AskSecret::Password(Some(s)) => s.zeroize(),
                AskSecret::Password(None) => {}
                AskSecret::Passphrase { secret, .. } => secret.zeroize(),
            }
        }
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
    }
}

/// Dipanggil paling awal oleh aplikasi: kalau dijalankan ssh sebagai askpass, ambil password dari socket lokal dan selesai.
/// Mengembalikan kode keluar; `None` = bukan dipanggil ssh.
pub fn askpass() -> Option<i32> {
    let addr = std::env::var(ASKPASS_ADDR).ok()?;
    let token = std::env::var(ASKPASS_TOKEN).ok()?;
    let question = std::env::args().nth(1).unwrap_or_default().replace(['\r', '\n'], " ");
    let mut stream = TcpStream::connect(addr).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    writeln!(stream, "{token}\n{question}").ok()?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).ok()?;
    let secret = line.trim_end_matches(['\r', '\n']);
    Some(if secret.is_empty() { 1 } else { println!("{secret}"); 0 })
}

/// Batas satu operasi file/git; sesudahnya proses ssh dimatikan supaya tidak ada yang menggantung.
const TIMEOUT: Duration = Duration::from_secs(60);
const REMEMBER: Duration = Duration::from_secs(8 * 3600);

/// Password yang tidak minta diingat: hanya hidup selama aplikasi terbuka.
static SESSION: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
/// Proses ssh yang sedang jalan (pid -> akun), supaya bisa diputus.
static RUNNING: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);

/// Server yang terbukti bisa dimasuki tanpa password, supaya tidak dicek ulang tiap kirim pesan.
static KEY_OK: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Isi Credential Manager: "waktu kedaluwarsa\npassword".
fn unexpired(stored: &str, now: u64) -> Option<&str> {
    let (until, password) = stored.split_once('\n')?;
    (now < until.parse().ok()?).then_some(password)
}

/// Selama nilai ini hidup, proses `pid` ikut terputus oleh `disconnect`.
pub(crate) struct Tracked(u32);

impl Drop for Tracked {
    fn drop(&mut self) {
        RUNNING.lock().expect("ssh running").remove(&self.0);
    }
}

fn kill_where(matches: impl Fn(&str) -> bool) {
    let pids: Vec<u32> = RUNNING.lock().expect("ssh running").iter().filter(|(_, a)| matches(a)).map(|(p, _)| *p).collect();
    for pid in pids {
        crate::tools::kill_tree(Some(pid));
    }
}

/// Saat aplikasi ditutup.
pub fn kill_all() {
    kill_where(|_| true);
}

pub struct Remote {
    pub target: String,
    pub port: Option<u16>,
    /// Folder project di server, tanpa `/` di ujung.
    pub path: String,
}

/// Kutip satu argumen untuk `sh`.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

impl Remote {
    pub fn parse(folder: &str) -> Option<Remote> {
        let rest = folder.strip_prefix("ssh://")?;
        let (authority, path) = rest.split_at(rest.find('/')?);
        let (target, port) = match authority.rsplit_once(':') {
            Some((t, p)) => (t, Some(p.parse().ok()?)),
            None => (authority, None),
        };
        // diawali '-' akan dibaca ssh sebagai opsi
        let valid = !target.is_empty() && !target.starts_with('-') && !target.contains(char::is_whitespace);
        let path = match path.trim_end_matches('/') {
            "" => "/",
            p => p,
        };
        valid.then(|| Remote { target: target.into(), port, path: path.into() })
    }

    pub fn url(&self, path: &str) -> String {
        let port = self.port.map(|p| format!(":{p}")).unwrap_or_default();
        format!("ssh://{}{port}{path}", self.target)
    }

    fn account(&self) -> String {
        format!("ssh:{}:{}", self.target, self.port.unwrap_or(22))
    }

    /// `remember` = simpan di Credential Manager selama 8 jam; kalau tidak, di memori saja.
    pub fn set_password(&self, password: &str, remember: bool) -> Result<()> {
        self.forget_password()?;
        if remember {
            secrets::set(&self.account(), &format!("{}\n{password}", now() + REMEMBER.as_secs()))
        } else {
            SESSION.lock().expect("ssh session").insert(self.account(), password.into());
            Ok(())
        }
    }

    pub fn forget_password(&self) -> Result<()> {
        SESSION.lock().expect("ssh session").remove(&self.account());
        secrets::delete(&self.account())
    }

    fn password(&self) -> Option<String> {
        if let Some(p) = SESSION.lock().expect("ssh session").get(&self.account()) {
            return Some(p.clone());
        }
        let stored = secrets::get(&self.account()).ok()??;
        let password = unexpired(&stored, now()).map(str::to_string);
        if password.is_none() {
            let _ = secrets::delete(&self.account());
        }
        password
    }

    /// `true` = login ditolak dan tidak ada password yang masih berlaku. Koneksi hanya dicoba
    /// kalau memang tidak ada password, dan sekali saja untuk server yang memakai key.
    pub fn needs_password(&self) -> bool {
        if self.password().is_some() || KEY_OK.lock().expect("ssh key").contains(&self.account()) {
            return false;
        }
        match self.run("true", None) {
            Ok(_) => {
                KEY_OK.lock().expect("ssh key").insert(self.account());
                false
            }
            Err(e) => e.to_string().contains("Permission denied"),
        }
    }

    /// Kalau ada password: ssh diminta menanyakannya ke aplikasi ini lewat socket lokal satu-kali pakai.
    pub(crate) fn askpass_guard(&self) -> Option<AskpassGuard> {
        self.password().and_then(AskpassGuard::password)
    }

    pub fn envs(&self) -> Vec<(&'static str, String)> {
        vec![]
    }

    pub(crate) fn track(&self, pid: u32) -> Tracked {
        RUNNING.lock().expect("ssh running").insert(pid, self.account());
        Tracked(pid)
    }

    /// Putuskan semua koneksi ke server ini dan lupakan password-nya.
    pub fn disconnect(&self) -> Result<()> {
        kill_where(|a| a == self.account());
        KEY_OK.lock().expect("ssh key").remove(&self.account());
        self.forget_password()
    }

    /// Argumen `ssh` sampai nama host; perintahnya ditambahkan pemanggil.
    pub fn args(&self) -> Vec<String> {
        let mut a: Vec<String> = ["-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15"].map(String::from).into();
        if let Some(p) = self.port {
            a.extend(["-p".into(), p.to_string()]);
        }
        a.extend(["--".into(), self.target.clone()]);
        a
    }

    /// Proses yang menjalankan `script` dengan `sh` di server, tanpa pernah bertanya apa pun.
    pub(crate) fn command(&self, script: &str) -> (Command, Option<AskpassGuard>) {
        #[cfg(not(test))]
        let (mut c, guard) = {
            let mut c = Command::new("ssh");
            let guard = self.askpass_guard();
            let envs = guard.as_ref().map(AskpassGuard::envs).unwrap_or_default();
            // tanpa password tersimpan jangan sampai ssh menunggu ketikan yang tidak akan datang
            c.args(["-o", if envs.is_empty() { "BatchMode=yes" } else { "NumberOfPasswordPrompts=1" }]);
            c.args(self.args()).arg(format!("sh -c {}", quote(script))).envs(envs);
            (c, guard)
        };
        // tes: tidak ada server SSH, skripnya dijalankan di mesin ini
        #[cfg(test)]
        let (mut c, guard) = {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            (c, None)
        };
        crate::tools::new_group(&mut c);
        (c, guard)
    }

    pub fn run(&self, script: &str, input: Option<&[u8]>) -> Result<Vec<u8>> {
        self.run_for(script, input, TIMEOUT)
    }

    pub(crate) fn run_for(&self, script: &str, input: Option<&[u8]>, timeout: Duration) -> Result<Vec<u8>> {
        let (mut cmd, _guard) = self.command(script);
        let mut child = cmd
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Error::msg(format!("ssh tidak bisa dijalankan: {e}")))?;
        let pid = child.id();
        let _tracked = self.track(pid);
        let (pipe, input) = (child.stdin.take(), input.map(<[u8]>::to_vec));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // ditulis di thread ini supaya server yang tidak membaca tidak menahan batas waktu
            if let (Some(mut pipe), Some(data)) = (pipe, input) {
                let _ = pipe.write_all(&data);
            }
            let _ = tx.send(child.wait_with_output());
        });
        let out = rx.recv_timeout(timeout).map_err(|_| {
            crate::tools::kill_tree(Some(pid));
            Error::msg(format!("server tidak menjawab dalam {} detik; koneksi diputus", timeout.as_secs()))
        })??;
        if !out.status.success() {
            let text = if out.stderr.trim_ascii().is_empty() { &out.stdout } else { &out.stderr };
            let err = String::from_utf8_lossy(text).trim().to_string();
            return Err(Error::msg(if err.is_empty() { format!("ssh gagal ({})", out.status) } else { err }));
        }
        Ok(out.stdout)
    }

    /// Path di server untuk `rel`; apa pun di luar folder project ditolak.
    pub fn resolve(&self, rel: &str) -> Result<String> {
        let joined = if rel.starts_with('/') { rel.to_string() } else { format!("{}/{rel}", self.path) };
        let mut parts: Vec<&str> = vec![];
        for part in joined.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                p => parts.push(p),
            }
        }
        let full = format!("/{}", parts.join("/"));
        let inside = self.path == "/" || full == self.path || full.starts_with(&format!("{}/", self.path));
        inside.then_some(full).ok_or_else(|| Error::msg(format!("path di luar folder project ditolak: {rel}")))
    }

    pub fn relative<'a>(&self, full: &'a str) -> &'a str {
        full.strip_prefix(self.path.as_str()).map(|p| p.trim_start_matches('/')).filter(|p| !p.is_empty()).unwrap_or(full)
    }

    /// Awal skrip: `$p` = path tujuan, dan symlink yang keluar dari project ditolak.
    fn guard(&self, full: &str) -> String {
        format!(
            "r=$(cd {root} && readlink -f .) || exit 1\np={p}\nt=$(readlink -f -- \"$p\" 2>/dev/null)\n\
case \"${{t:-$r}}/\" in \"${{r%/}}\"/*) ;; *) echo 'path is outside the project folder' >&2; exit 1;; esac\n",
            root = quote(&self.path),
            p = quote(full),
        )
    }

    /// Isi file (paling banyak `max` byte), atau daftar isi kalau ternyata folder.
    pub fn read(&self, rel: &str, max: u64) -> Result<Read> {
        let full = self.resolve(rel)?;
        let script = self.guard(&full)
            + &format!(
                "if [ -d \"$p\" ]; then echo D; ls -1Ap \"$p\"; elif [ -f \"$p\" ]; then echo F; head -c {max} \"$p\"; \
else echo 'path not found' >&2; exit 1; fi"
            );
        let mut out = self.run(&script, None)?;
        let body = out.split_off(2.min(out.len()));
        Ok(if out.first() == Some(&b'D') {
            Read::Dir(String::from_utf8_lossy(&body).lines().map(str::to_string).collect())
        } else {
            Read::File(body)
        })
    }

    /// Tulis file (folder induk dibuat). `true` = file baru.
    pub fn write(&self, rel: &str, content: &[u8]) -> Result<bool> {
        let full = self.resolve(rel)?;
        if self.relative(&full).split('/').any(|c| c == ".git") {
            return Err(Error::msg("menulis ke dalam .git ditolak"));
        }
        let script = self.guard(&full)
            + "d=$(dirname \"$p\"); mkdir -p \"$d\" || exit 1\nt=$(readlink -f -- \"$d\")\n\
case \"$t/\" in \"${r%/}\"/*) ;; *) echo 'path is outside the project folder' >&2; exit 1;; esac\n\
if [ -e \"$p\" ]; then echo old; else echo new; fi\ncat > \"$p\"";
        Ok(self.run(&script, Some(content))?.starts_with(b"new"))
    }

    pub fn create(&self, rel: &str, dir: bool) -> Result<()> {
        let full = self.resolve(rel)?;
        if full == self.path || self.relative(&full).split('/').any(|c| c == ".git") {
            return Err(Error::msg("nama ini tidak boleh dipakai"));
        }
        let make = if dir { "mkdir \"$p\"" } else { ": > \"$p\"" };
        let script = self.guard(&full)
            + "[ -e \"$p\" ] && { echo 'already exists' >&2; exit 1; }\nd=$(dirname \"$p\"); mkdir -p \"$d\" || exit 1\n\
t=$(readlink -f -- \"$d\")\ncase \"$t/\" in \"${r%/}\"/*) ;; *) echo 'path is outside the project folder' >&2; exit 1;; esac\n"
            + make;
        self.run(&script, None)?;
        Ok(())
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (a, b) = (self.resolve(from)?, self.resolve(to)?);
        if [&a, &b].iter().any(|p| **p == self.path || self.relative(p).split('/').any(|c| c == ".git")) {
            return Err(Error::msg("nama ini tidak boleh dipakai"));
        }
        let dir = |p: &str| quote(p.rsplit_once('/').map_or("/", |(d, _)| if d.is_empty() { "/" } else { d }));
        let (from_dir, to_dir, b) = (dir(&a), dir(&b), quote(&b));
        // yang diperiksa folder induk keduanya: symlink dipindah sebagai symlink
        let script = self.guard(&self.path)
            + &format!(
                "inside() {{ case \"$(readlink -f -- \"$1\")/\" in \"${{r%/}}\"/*) ;; *) echo 'path is outside the project folder' >&2; exit 1;; esac; }}\n\
inside {from_dir}\n[ -e {b} ] && {{ echo 'already exists' >&2; exit 1; }}\nmkdir -p {to_dir} || exit 1\ninside {to_dir}\nmv -- {} {b}",
                quote(&a)
            );
        self.run(&script, None)?;
        Ok(())
    }

    /// Hapus permanen (server tidak punya Recycle Bin).
    pub fn delete(&self, rel: &str) -> Result<()> {
        let full = self.resolve(rel)?;
        if full == self.path || self.relative(&full).split('/').any(|c| c == ".git") {
            return Err(Error::msg("path ini tidak boleh dihapus"));
        }
        // yang diperiksa folder induknya: symlink dihapus sebagai symlink, bukan targetnya
        let parent = full.rsplit_once('/').map_or("/", |(p, _)| if p.is_empty() { "/" } else { p });
        self.run(&(self.guard(parent) + &format!("rm -rf -- {}", quote(&full))), None)?;
        Ok(())
    }

    /// Semua file di bawah `rel`, relatif terhadapnya; di repo git mengikuti .gitignore.
    pub fn files(&self, rel: &str) -> Result<Vec<String>> {
        let full = self.resolve(rel)?;
        let script = self.guard(&full)
            + "cd \"$p\" || exit 1\ngit -c core.quotepath=off ls-files -co --exclude-standard 2>/dev/null || \
find . -type f -not -path '*/.git/*' -not -path '*/node_modules/*' | sed 's|^\\./||'";
        Ok(String::from_utf8_lossy(&self.run(&script, None)?).lines().take(200_000).map(str::to_string).collect())
    }

    /// Baris `path:nomor:isi` yang cocok, relatif terhadap `rel`.
    pub fn grep(&self, rel: &str, pattern: &str, ignore_case: bool) -> Result<String> {
        let full = self.resolve(rel)?;
        let (i, pat) = (if ignore_case { "-i" } else { "" }, quote(pattern));
        let script = self.guard(&full)
            + &format!(
                "cd \"$p\" || exit 1\nif git rev-parse --is-inside-work-tree >/dev/null 2>&1; then \
git -c core.quotepath=off grep --untracked -nIE {i} -e {pat} -- .; else \
grep -rnIE {i} --exclude-dir=.git --exclude-dir=node_modules -e {pat} . | sed 's|^\\./||'; fi | head -n 2000"
            );
        Ok(String::from_utf8_lossy(&self.run(&script, None)?).into_owned())
    }
}

pub enum Read {
    File(Vec<u8>),
    /// Nama folder diakhiri `/`.
    Dir(Vec<String>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools;
    use serde_json::json;

    #[test]
    fn askpass_socket_transfers_secret_once_and_zeroizes() {
        let guard = AskpassGuard::password("rahasia-ssh".into()).unwrap();
        let envs = guard.envs();
        let addr = &envs.iter().find(|(k, _)| *k == ASKPASS_ADDR).unwrap().1;
        let tok = &envs.iter().find(|(k, _)| *k == ASKPASS_TOKEN).unwrap().1;
        let mut s = TcpStream::connect(addr).unwrap();
        writeln!(s, "{tok}\nuser@host's password:").unwrap();
        let mut out = String::new();
        BufReader::new(s).read_line(&mut out).unwrap();
        assert_eq!(out.trim(), "rahasia-ssh");
        // kedua kali harus kosong atau ditolak karena sekali pakai
        let mut out2 = String::new();
        if let Ok(mut s2) = TcpStream::connect(addr) {
            let _ = writeln!(s2, "{tok}\nuser@host's password:");
            let _ = BufReader::new(s2).read_line(&mut out2);
        }
        assert!(out2.is_empty());
    }

    #[test]
    fn remembered_password_expires() {
        assert_eq!(unexpired("100\npa\nss", 99), Some("pa\nss"));
        assert_eq!(unexpired("100\npass", 100), None);
        assert_eq!(unexpired("password-lama", 0), None);
    }

    #[test]
    fn parses_and_keeps_paths_inside_the_project() {
        let r = Remote::parse("ssh://me@box:2222/srv/app/").unwrap();
        assert_eq!((r.target.as_str(), r.port, r.path.as_str()), ("me@box", Some(2222), "/srv/app"));
        assert_eq!(r.url("/x"), "ssh://me@box:2222/x");
        assert_eq!(r.resolve("src/../a b").unwrap(), "/srv/app/a b");
        assert!(r.resolve("../etc/passwd").is_err() && r.resolve("/etc").is_err() && r.resolve("/srv/appx").is_err());
        assert!(Remote::parse("ssh://-oProxyCommand=x/a").is_none() && Remote::parse("C:/a").is_none());
        assert_eq!(quote("a'b"), r"'a'\''b'");
    }

    #[test]
    fn tools_work_through_the_remote_shell() {
        if Command::new("sh").args(["-c", "true"]).status().is_err() {
            return; // tanpa sh tidak ada yang bisa diuji
        }
        let dir = std::env::temp_dir().join(format!("zcode-ssh-{}", crate::db::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        // canonicalize membuang nama pendek 8.3 (ADMINI~1) yang berbeda dari hasil readlink
        let long = dir.canonicalize().unwrap().to_string_lossy().replace('\\', "/");
        let mut path = long.trim_start_matches("//?/").to_string();
        if cfg!(windows) {
            path = format!("/{}{}", path[..1].to_lowercase(), &path[2..]); // C:/x -> /c/x (MSYS)
        }
        let folder = std::path::PathBuf::from(format!("ssh://box{path}"));
        let run = |name: &str, args| tools::execute(&folder, name, &args);

        assert!(run("write", json!({"path": "src/a.txt", "content": "satu\r\ndua's\r\n"})).unwrap().starts_with("Created"));
        run("edit", json!({"path": "src/a.txt", "old_string": "satu\ndua's", "new_string": "tiga\ndua's"})).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("src/a.txt")).unwrap(), "tiga\r\ndua's\r\n");
        assert!(run("read", json!({"path": "src/a.txt"})).unwrap().contains("1\ttiga"));
        assert!(run("read", json!({"path": "src"})).unwrap().contains("a.txt"));
        assert!(run("glob", json!({"pattern": "**/*.txt"})).unwrap().contains("src/a.txt"));
        assert!(run("grep", json!({"pattern": "du.'s", "path": "src"})).unwrap().starts_with("src/a.txt:2:"));
        assert!(run("read", json!({"path": "../x"})).is_err() && run("read", json!({"path": "nope"})).is_err());

        // panel samping, git, instruksi, dan shell lewat jalur yang sama
        std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&dir).status().unwrap();
        std::fs::write(dir.join("AGENTS.md"), "aturan server").unwrap();
        let entries = crate::workspace::list_dir(&folder, "").unwrap();
        assert_eq!(entries.iter().map(|e| (e.name.as_str(), e.dir)).collect::<Vec<_>>(), [("src", true), ("AGENTS.md", false)]);
        assert_eq!(tools::list_files(&folder).unwrap(), ["AGENTS.md", "src/a.txt"]);
        assert_eq!(tools::read_attachment(&folder, "AGENTS.md").unwrap(), ("AGENTS.md".to_string(), "aturan server".to_string()));
        assert!(crate::instructions::load(&folder).iter().any(|f| f.scope == "project" && f.content == "aturan server"));
        assert!(crate::instructions::peek(&folder).iter().any(|f| f.content == "aturan server"));
        crate::workspace::write_file(&folder, "src/b.txt", "x", None).unwrap();
        assert!(crate::workspace::write_file(&folder, "src/b.txt", "y", Some("lain")).is_err());
        assert_eq!(crate::workspace::read_file(&folder, "src/b.txt").unwrap(), "x");
        crate::workspace::create(&folder, "baru/c.txt", false).unwrap();
        assert!(crate::workspace::create(&folder, "baru/c.txt", false).is_err() && crate::workspace::create(&folder, "../x", false).is_err());
        crate::workspace::create(&folder, "kosong", true).unwrap();
        assert!(dir.join("baru/c.txt").is_file() && dir.join("kosong").is_dir());
        crate::workspace::rename(&folder, "baru/c.txt", "lain/d.txt").unwrap();
        assert!(dir.join("lain/d.txt").is_file() && !dir.join("baru/c.txt").exists());
        assert!(crate::workspace::rename(&folder, "lain/d.txt", "src/a.txt").is_err() && crate::workspace::rename(&folder, "lain", "../x").is_err());
        std::fs::remove_dir_all(dir.join("lain")).unwrap();
        std::fs::remove_dir_all(dir.join("baru")).unwrap();
        crate::workspace::delete(&folder, "src/b.txt").unwrap();
        assert!(!dir.join("src/b.txt").exists() && crate::workspace::delete(&folder, ".").is_err());
        let changes = crate::gitview::status(&folder).unwrap();
        assert_eq!(changes.len(), 2, "{changes:?}");
        assert!(crate::gitview::diff(&folder, "src/a.txt", None, true, false).unwrap().contains("+tiga"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let out = rt.block_on(tools::run_bash(&folder, &json!({"command": "cat src/a.txt"}), &tokio::sync::Notify::new()));
        assert!(!out.is_error && out.text.contains("tiga"), "{}", out.text);
        std::fs::remove_dir_all(&dir).ok();
    }
}
