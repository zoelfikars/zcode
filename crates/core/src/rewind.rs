//! Edit pesan: buang percakapan mulai dari sebuah pesan user, dan (kalau diminta) kembalikan file
//! yang diubah tool `edit`/`write` sejak pesan itu. Efek perintah `bash` tidak bisa dikembalikan.

use crate::error::{Error, Result};
use crate::tools::resolve_for_write;
use crate::Core;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::path::{Path, PathBuf};

const MAX_SNAPSHOT_BYTES: u64 = 5 * 1024 * 1024;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS checkpoints(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  msg_seq INTEGER NOT NULL, root TEXT NOT NULL, path TEXT NOT NULL,
  before BLOB, after BLOB);      -- before NULL = file belum ada; after NULL = hasil tidak tercatat
";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindFile {
    pub path: String,
    /// "restore" (kembalikan isi lama) atau "delete" (file dibuat sejak pesan itu)
    pub action: String,
    /// Isi sekarang berbeda dari hasil terakhir model: ada perubahan lain yang akan tertimpa.
    pub changed_since: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindPreview {
    pub files: Vec<RewindFile>,
    /// Jumlah perintah bash sejak pesan itu (efeknya tidak dikembalikan).
    pub commands: u32,
}

/// Isi file sebelum tool dijalankan; `None` di luar = tidak bisa dicatat.
fn snapshot(file: &Path) -> Option<Option<Vec<u8>>> {
    match std::fs::metadata(file) {
        Ok(m) if m.is_file() && m.len() <= MAX_SNAPSHOT_BYTES => std::fs::read(file).ok().map(Some),
        Ok(_) => None,
        Err(_) => Some(None),
    }
}

struct Target {
    root: String,
    path: String,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

impl Core {
    /// Catat isi file sebelum `edit`/`write`. Mengembalikan id checkpoint untuk `finish_checkpoint`.
    pub(crate) fn begin_checkpoint(&self, session_id: &str, root: &Path, rel: &str) -> Option<i64> {
        let file = resolve_for_write(root, rel).ok()?;
        let before = snapshot(&file)?;
        let canon = root.canonicalize().ok()?;
        let path = file.strip_prefix(&canon).ok()?.to_string_lossy().replace('\\', "/");
        let c = self.conn();
        c.execute(
            "INSERT INTO checkpoints(session_id,msg_seq,root,path,before)
             VALUES(?1,(SELECT COALESCE(MAX(seq),0) FROM messages WHERE session_id=?1),?2,?3,?4)",
            params![session_id, root.to_string_lossy(), path, before],
        )
        .ok()?;
        Some(c.last_insert_rowid())
    }

    /// Setelah tool selesai: simpan hasilnya, atau hapus checkpoint kalau tool gagal.
    pub(crate) fn finish_checkpoint(&self, id: i64, failed: bool) {
        let found: Option<(String, String)> = self
            .conn()
            .query_row("SELECT root,path FROM checkpoints WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .ok()
            .flatten();
        let Some((root, path)) = found else { return };
        let _ = if failed {
            self.conn().execute("DELETE FROM checkpoints WHERE id=?1", [id])
        } else {
            let after = snapshot(&PathBuf::from(root).join(path)).flatten();
            self.conn().execute("UPDATE checkpoints SET after=?2 WHERE id=?1", params![id, after])
        };
    }

    fn user_message_seq(&self, session_id: &str, message_id: &str) -> Result<i64> {
        let found: Option<(i64, String, String)> = self
            .conn()
            .query_row(
                "SELECT seq,role,parts FROM messages WHERE id=?1 AND session_id=?2",
                [message_id, session_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        match found {
            Some((seq, role, parts)) if role == "user" && !parts.starts_with("[{\"type\":\"summary\"") => Ok(seq),
            _ => Err(Error::msg("hanya pesan kamu sendiri yang bisa diedit")),
        }
    }

    /// Kondisi awal (checkpoint tertua) dan akhir (terbaru) per file sejak `seq`.
    fn targets(&self, session_id: &str, seq: i64) -> Result<Vec<Target>> {
        let c = self.conn();
        let mut s = c.prepare("SELECT root,path,before,after FROM checkpoints WHERE session_id=?1 AND msg_seq>=?2 ORDER BY id")?;
        let rows = s.query_map(params![session_id, seq], |r| {
            Ok(Target { root: r.get(0)?, path: r.get(1)?, before: r.get(2)?, after: r.get(3)? })
        })?;
        let mut out: Vec<Target> = Vec::new();
        for row in rows {
            let t = row?;
            match out.iter_mut().find(|o| o.root == t.root && o.path == t.path) {
                Some(o) => o.after = t.after,
                None => out.push(t),
            }
        }
        // Yang sudah sama dengan kondisi awal tidak perlu disentuh.
        out.retain(|t| snapshot(&Path::new(&t.root).join(&t.path)) != Some(t.before.clone()));
        Ok(out)
    }

    pub fn rewind_preview(&self, session_id: &str, message_id: &str) -> Result<RewindPreview> {
        let seq = self.user_message_seq(session_id, message_id)?;
        let files = self
            .targets(session_id, seq)?
            .into_iter()
            .map(|t| {
                let now = snapshot(&Path::new(&t.root).join(&t.path)).flatten();
                RewindFile {
                    action: if t.before.is_some() { "restore" } else { "delete" }.into(),
                    changed_since: t.after.is_some() && now != t.after,
                    path: t.path,
                }
            })
            .collect();
        let commands: u32 = self.conn().query_row(
            "SELECT COALESCE(SUM((LENGTH(parts)-LENGTH(REPLACE(parts,'\"name\":\"bash\"','')))/13
                             + (LENGTH(parts)-LENGTH(REPLACE(parts,'\"name\":\"mcp__','')))/13),0)
             FROM messages WHERE session_id=?1 AND seq>=?2 AND role='assistant'",
            params![session_id, seq],
            |r| r.get(0),
        )?;
        Ok(RewindPreview { files, commands })
    }

    /// `/clear`: hapus semua pesan sesi. File di disk tidak diubah.
    pub fn clear_session(&self, session_id: &str) -> Result<()> {
        let c = self.conn();
        c.execute("DELETE FROM checkpoints WHERE session_id=?1", [session_id])?;
        c.execute("DELETE FROM messages WHERE session_id=?1", [session_id])?;
        c.execute("UPDATE sessions SET last_input=0, last_output=0 WHERE id=?1", [session_id])?;
        Ok(())
    }

    /// Hapus pesan itu dan semua sesudahnya. File dipulihkan lebih dulu; kalau gagal, riwayat tidak disentuh.
    pub fn rewind(&self, session_id: &str, message_id: &str, restore_files: bool) -> Result<()> {
        let seq = self.user_message_seq(session_id, message_id)?;
        if restore_files {
            for t in self.targets(session_id, seq)? {
                let file = resolve_for_write(Path::new(&t.root), &t.path)?;
                match &t.before {
                    Some(bytes) => {
                        if let Some(dir) = file.parent() {
                            std::fs::create_dir_all(dir)?;
                        }
                        std::fs::write(&file, bytes)?;
                    }
                    None if file.exists() => std::fs::remove_file(&file)?,
                    None => {}
                }
            }
        }
        let c = self.conn();
        if restore_files {
            c.execute("DELETE FROM checkpoints WHERE session_id=?1 AND msg_seq>=?2", params![session_id, seq])?;
        } else {
            // File dibiarkan: perubahannya tetap bisa dikembalikan lewat edit pada pesan yang lebih awal.
            c.execute("UPDATE checkpoints SET msg_seq=?2-1 WHERE session_id=?1 AND msg_seq>=?2", params![session_id, seq])?;
        }
        c.execute("DELETE FROM messages WHERE session_id=?1 AND seq>=?2", params![session_id, seq])?;
        c.execute("UPDATE sessions SET last_input=0, last_output=0 WHERE id=?1", [session_id])?;
        Ok(())
    }
}
