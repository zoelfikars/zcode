//! Panel samping aplikasi: file explorer dan terminal. Dipakai user langsung, bukan oleh model.

use crate::error::{Error, Result};
use crate::tools::{kill_tree, remote, resolve, resolve_for_write};
use serde::Serialize;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    /// Relatif terhadap folder project, pakai `/`.
    pub path: String,
    pub dir: bool,
}

/// Isi satu folder (tidak rekursif): folder dulu, lalu file, urut nama tanpa membedakan huruf.
pub fn list_dir(root: &Path, rel: &str) -> Result<Vec<Entry>> {
    let rel = rel.trim_matches('/');
    let join = |name: &str| if rel.is_empty() { name.to_string() } else { format!("{rel}/{name}") };
    if let Some(r) = remote(root) {
        let crate::ssh::Read::Dir(names) = r.read(if rel.is_empty() { "." } else { rel }, 0)? else { return Ok(vec![]) };
        let mut out: Vec<Entry> = names
            .iter()
            .map(|n| (n.trim_end_matches('/'), n.ends_with('/')))
            .filter(|(name, _)| *name != ".git")
            .map(|(name, dir)| Entry { name: name.into(), path: join(name), dir })
            .collect();
        out.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
        return Ok(out);
    }
    let dir = resolve(root, if rel.is_empty() { "." } else { rel })?;
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)?.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        let path = join(&name);
        out.push(Entry { dir: e.path().is_dir(), name, path });
    }
    out.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
    Ok(out)
}

// ---------- terminal ----------

const MAX_EDIT_BYTES: u64 = 2 * 1024 * 1024;

/// Isi file utuh untuk editor; file biner atau bukan UTF-8 ditolak supaya tidak rusak saat disimpan.
pub fn read_file(root: &Path, rel: &str) -> Result<String> {
    let bytes = match remote(root) {
        Some(r) => match r.read(rel, MAX_EDIT_BYTES + 1)? {
            crate::ssh::Read::File(b) => b,
            _ => return Err(Error::msg("path adalah folder")),
        },
        None => {
            let p = resolve(root, rel)?;
            if std::fs::metadata(&p)?.len() > MAX_EDIT_BYTES {
                return Err(Error::msg("file lebih dari 2 MB, terlalu besar untuk editor"));
            }
            std::fs::read(p)?
        }
    };
    if bytes.len() as u64 > MAX_EDIT_BYTES {
        return Err(Error::msg("file lebih dari 2 MB, terlalu besar untuk editor"));
    }
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(text),
        _ => Err(Error::msg("file biner atau bukan UTF-8, tidak bisa dibuka di editor")),
    }
}

/// `expected` = isi saat dibuka; kalau di disk sudah lain (mis. diubah model), tidak ditimpa.
pub fn write_file(root: &Path, rel: &str, content: &str, expected: Option<&str>) -> Result<()> {
    if expected.is_some_and(|old| read_file(root, rel).is_ok_and(|now| now != old)) {
        return Err(Error::msg("CHANGED"));
    }
    match remote(root) {
        Some(r) => r.write(rel, content.as_bytes()).map(drop),
        None => Ok(std::fs::write(resolve_for_write(root, rel)?, content)?),
    }
}

/// File atau folder baru (folder induk ikut dibuat); yang sudah ada tidak ditimpa.
pub fn create(root: &Path, rel: &str, dir: bool) -> Result<()> {
    if let Some(r) = remote(root) {
        return r.create(rel, dir);
    }
    let p = resolve_for_write(root, rel)?;
    if p.exists() {
        return Err(Error::msg(format!("{rel} sudah ada")));
    }
    if dir {
        std::fs::create_dir_all(p)?;
    } else {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::File::create_new(p)?;
    }
    Ok(())
}

/// Path sebuah entri: hanya induknya yang di-resolve, jadi symlink diperlakukan sebagai symlink.
fn entry(root: &Path, rel: &str) -> Result<std::path::PathBuf> {
    let rel = Path::new(rel.trim_end_matches('/'));
    let name = rel.file_name().filter(|n| *n != ".git" && !rel.components().any(|c| c.as_os_str() == ".git"));
    let name = name.ok_or_else(|| Error::msg("path ini tidak boleh diubah"))?;
    let parent = rel.parent().and_then(Path::to_str).filter(|p| !p.is_empty()).unwrap_or(".");
    Ok(resolve_for_write(root, parent)?.join(name))
}

/// Ganti nama atau pindah di dalam project; yang sudah ada tidak ditimpa.
pub fn rename(root: &Path, from: &str, to: &str) -> Result<()> {
    if let Some(r) = remote(root) {
        return r.rename(from, to);
    }
    let (a, b) = (entry(root, from)?, entry(root, to)?);
    // ganti besar/kecil huruf saja: di Windows tujuannya "sudah ada", padahal file yang sama
    if b.exists() && !(cfg!(windows) && from.eq_ignore_ascii_case(to)) {
        return Err(Error::msg(format!("{to} sudah ada")));
    }
    if let Some(parent) = b.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(std::fs::rename(a, b)?)
}

/// Lokal ke Recycle Bin, di server permanen.
pub fn delete(root: &Path, rel: &str) -> Result<()> {
    if let Some(r) = remote(root) {
        return r.delete(rel);
    }
    let full = entry(root, rel)?;
    let shown = full.to_string_lossy();
    trash::delete(shown.strip_prefix(r"\\?\").unwrap_or(&shown)).map_err(|e| Error::msg(format!("gagal menghapus: {e}")))
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TermEvent {
    /// Byte mentah dari PTY (termasuk escape sequence), diteruskan ke xterm.js.
    Output { data: String },
    Exit { code: u32 },
}

/// Shell di dalam PTY sungguhan (ConPTY di Windows): warna, program interaktif, dan resize didukung.
pub struct Terminal {
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    pid: Option<u32>,
    _askpass: Option<crate::ssh::AskpassGuard>,
}

/// Proses bisa mewarisi flag "abaikan Ctrl+C" dari induknya (mis. dijalankan dari task runner), dan shell
/// anak ikut mewarisinya sehingga Ctrl+C di terminal tidak berfungsi. Kembalikan ke perilaku normal.
#[cfg(windows)]
fn restore_ctrl_c() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: *const core::ffi::c_void, add: i32) -> i32;
    }
    // SAFETY: handler NULL + add FALSE hanya mengubah atribut Ctrl+C proses ini.
    unsafe { SetConsoleCtrlHandler(std::ptr::null(), 0) };
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { cols: cols.max(2), rows: rows.max(2), pixel_width: 0, pixel_height: 0 }
}

fn pty_err(e: impl std::fmt::Display) -> Error {
    Error::msg(format!("terminal: {e}"))
}

impl Terminal {
    pub fn spawn(
        folder: &Path,
        cols: u16,
        rows: u16,
        on: impl Fn(TermEvent) + Send + Sync + 'static,
    ) -> Result<Terminal> {
        let ssh = remote(folder);
        if ssh.is_none() && !folder.is_dir() {
            return Err(Error::msg(format!("folder tidak ada: {}", folder.display())));
        }
        #[cfg(windows)]
        restore_ctrl_c();
        let pair = native_pty_system().openpty(size(cols, rows)).map_err(pty_err)?;
        let mut cmd = if cfg!(windows) {
            let mut c = CommandBuilder::new("powershell.exe");
            c.arg("-NoLogo");
            c
        } else {
            CommandBuilder::new(std::env::var("SHELL").unwrap_or_else(|_| "sh".into()))
        };
        let mut _askpass = None;
        match ssh {
            Some(r) => {
                cmd = CommandBuilder::new("ssh");
                cmd.args(std::iter::once("-t".to_string()).chain(r.args()));
                _askpass = r.askpass_guard();
                if let Some(g) = &_askpass {
                    for (k, v) in g.envs() {
                        cmd.env(k, v);
                    }
                }
                cmd.arg(format!("cd {} && exec \"${{SHELL:-sh}}\" -l", crate::ssh::quote(&r.path)));
            }
            None => cmd.cwd(folder),
        }
        cmd.env("TERM", "xterm-256color");
        if std::env::var_os("APPDIR").is_some() {
            cmd.env_remove("LD_LIBRARY_PATH"); // lib bawaan AppImage jangan bocor ke proses anak
        }

        let mut child = pair.slave.spawn_command(cmd).map_err(pty_err)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(pty_err)?;
        let writer = pair.master.take_writer().map_err(pty_err)?;
        let killer = child.clone_killer();
        let pid = child.process_id();
        let master = Arc::new(Mutex::new(Some(pair.master)));
        let on = Arc::new(on);

        let out = on.clone();
        let pump = std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut pending = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => pending.extend_from_slice(&buf[..n]),
                }
                let data = take_utf8(&mut pending);
                if !data.is_empty() {
                    out(TermEvent::Output { data });
                }
            }
        });

        let pty = master.clone();
        std::thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code()).unwrap_or(1);
            // Di Windows reader baru dapat EOF setelah PTY ditutup.
            std::thread::sleep(std::time::Duration::from_millis(100));
            let closed = pty.lock().expect("pty lock").take();
            drop(closed);
            let _ = pump.join();
            on(TermEvent::Exit { code });
        });

        Ok(Terminal { master, writer: Mutex::new(writer), killer: Mutex::new(killer), pid, _askpass })
    }

    /// Ketikan / paste dari user.
    pub fn write(&self, data: &str) -> Result<()> {
        let mut w = self.writer.lock().expect("writer lock");
        w.write_all(data.as_bytes()).and_then(|_| w.flush()).map_err(|_| Error::msg("terminal sudah ditutup"))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        match self.master.lock().expect("pty lock").as_ref() {
            Some(m) => m.resize(size(cols, rows)).map_err(pty_err),
            None => Ok(()),
        }
    }

    pub fn kill(&self) {
        // Hanya selama shell masih hidup, supaya pid yang sudah dipakai ulang tidak ikut dimatikan.
        if self.master.lock().expect("pty lock").is_some() {
            kill_tree(self.pid);
            let _ = self.killer.lock().expect("killer lock").kill();
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Ambil bagian UTF-8 yang utuh; karakter yang terpotong di ujung chunk ditahan untuk chunk berikutnya.
fn take_utf8(pending: &mut Vec<u8>) -> String {
    let mut out = String::new();
    loop {
        match std::str::from_utf8(pending) {
            Ok(s) => {
                out.push_str(s);
                pending.clear();
                return out;
            }
            Err(e) => {
                let ok = e.valid_up_to();
                out.push_str(&String::from_utf8_lossy(&pending[..ok]));
                match e.error_len() {
                    Some(bad) => {
                        out.push('\u{fffd}');
                        pending.drain(..ok + bad);
                    }
                    None => {
                        pending.drain(..ok);
                        return out;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::{Duration, Instant};

    fn fixture(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("zcode-ws-{name}-{}", crate::db::new_id()));
        std::fs::create_dir_all(d.join("Sub")).unwrap();
        std::fs::create_dir_all(d.join(".git")).unwrap();
        std::fs::write(d.join("b.txt"), "x").unwrap();
        std::fs::write(d.join("A.txt"), "x").unwrap();
        d
    }

    #[test]
    fn create_and_rename_stay_inside() {
        let d = fixture("mv");
        create(&d, "x/y.txt", false).unwrap();
        rename(&d, "x/y.txt", "x/Y.txt").unwrap();
        rename(&d, "x", "z").unwrap();
        assert!(d.join("z/Y.txt").is_file() && !d.join("x").exists());
        assert!(rename(&d, "z", "A.txt").is_err() && rename(&d, "A.txt", "../keluar.txt").is_err() && rename(&d, ".git", "g").is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn list_dir_orders_and_is_sandboxed() {
        let d = fixture("ls");
        let names: Vec<_> = list_dir(&d, "").unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Sub", "A.txt", "b.txt"]);
        assert!(list_dir(&d, "..").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn utf8_split_across_chunks() {
        let bytes = "a\u{2713}b".as_bytes();
        let mut p = bytes[..2].to_vec();
        assert_eq!(take_utf8(&mut p), "a");
        p.extend_from_slice(&bytes[2..]);
        assert_eq!(take_utf8(&mut p), "\u{2713}b");
        let mut bad = vec![b'x', 0xff, b'y'];
        assert_eq!(take_utf8(&mut bad), "x\u{fffd}y");
    }

    /// Kumpulkan output sampai `needle` muncul; jawab pertanyaan posisi kursor seperti xterm.
    fn until(t: &Terminal, rx: &Receiver<TermEvent>, seen: &mut String, needle: &str) {
        let end = Instant::now() + Duration::from_secs(60);
        while !seen.contains(needle) {
            let left = end.checked_duration_since(Instant::now()).unwrap_or_else(|| panic!("tidak ada {needle}: {seen:?}"));
            match rx.recv_timeout(left).unwrap_or_else(|_| panic!("tidak ada {needle}: {seen:?}")) {
                TermEvent::Output { data } => {
                    if data.contains("\x1b[6n") {
                        t.write("\x1b[1;1R").unwrap();
                    }
                    seen.push_str(&data);
                }
                TermEvent::Exit { .. } => panic!("shell mati: {seen:?}"),
            }
        }
        seen.clear();
    }

    #[test]
    fn pty_runs_interactive_shell() {
        let d = fixture("term");
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let t = Terminal::spawn(&d, 120, 30, move |e| { let _ = tx.lock().unwrap().send(e); }).unwrap();
        let mut seen = String::new();
        until(&t, &rx, &mut seen, "PS ");
        // Hasil hitungan hanya muncul di output, tidak di gema ketikan.
        t.write("echo \"halo-$(40+2)\"\r").unwrap();
        until(&t, &rx, &mut seen, "halo-42");
        t.write("cd Sub; \"di-$((Get-Location).Path | Split-Path -Leaf)\"\r").unwrap();
        until(&t, &rx, &mut seen, "di-Sub");
        // Program interaktif: menunggu satu tombol tanpa Enter (seperti menu `flutter run`).
        t.write("\"si\" + \"ap\"; \"tombol=$([Console]::ReadKey($true).KeyChar)\"\r").unwrap();
        until(&t, &rx, &mut seen, "siap");
        t.write("r").unwrap();
        until(&t, &rx, &mut seen, "tombol=r");
        // Ctrl+C menghentikan perintah tanpa mematikan shell.
        t.write("Start-Sleep 30\r").unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let pressed = Instant::now();
        seen.clear();
        t.write("\x03").unwrap();
        until(&t, &rx, &mut seen, "PS ");
        assert!(pressed.elapsed() < Duration::from_secs(10), "Ctrl+C tidak menghentikan perintah: {:?}", pressed.elapsed());
        t.write("echo \"lanjut-$(1+1)\"\r").unwrap();
        until(&t, &rx, &mut seen, "lanjut-2");
        t.resize(80, 20).unwrap();
        t.write("\"lebar=$($Host.UI.RawUI.WindowSize.Width)\"\r").unwrap();
        until(&t, &rx, &mut seen, "lebar=80");
        t.write("exit\r").unwrap();
        loop {
            match rx.recv_timeout(Duration::from_secs(60)).expect("tidak ada Exit") {
                TermEvent::Exit { code } => {
                    assert_eq!(code, 0);
                    break;
                }
                TermEvent::Output { .. } => {}
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
