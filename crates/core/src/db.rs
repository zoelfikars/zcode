//! Persistensi SQLite + manajemen provider, model, dan sesi.

use crate::context::{guess_window, DEFAULT_WINDOW};
use crate::error::{Error, Result};
use crate::types::*;
use crate::provider::{self, ChatMessage, Part};
use crate::secrets;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zeroize::Zeroize;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS providers(
  id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL,
  base_url TEXT NOT NULL, created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS models(
  provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
  id TEXT NOT NULL, context_window INTEGER NOT NULL, context_source TEXT NOT NULL,
  PRIMARY KEY(provider_id, id));
CREATE TABLE IF NOT EXISTS sessions(
  id TEXT PRIMARY KEY, title TEXT NOT NULL, folder TEXT NOT NULL,
  provider_id TEXT, model TEXT,
  last_input INTEGER NOT NULL DEFAULT 0, last_output INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS messages(
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL, role TEXT NOT NULL,
  parts TEXT NOT NULL,            -- JSON array; saat ini hanya {type:'text'}
  created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS idx_messages_session ON messages(session_id, seq);
";

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub struct Core {
    pub(crate) db: Mutex<Connection>,
    pub(crate) http: reqwest::Client,
    /// Permintaan izin yang menunggu jawaban UI.
    pub(crate) pending: Mutex<HashMap<String, tokio::sync::oneshot::Sender<crate::chat::Decision>>>,
    /// Tool yang sudah "always allow" per sesi (hanya di memori).
    pub(crate) always: Mutex<HashMap<String, HashSet<String>>>,
    pub(crate) retry_base_ms: std::sync::atomic::AtomicU64,
    /// sesi -> pesan yang dikirim user saat agent bekerja; disisipkan di batas langkah berikutnya
    /// kunci per file: dua tool yang mengubah file yang sama tidak boleh berjalan bersamaan
    pub(crate) file_locks: Mutex<std::collections::HashMap<std::path::PathBuf, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    /// sesi -> ringkasan kompaksi yang sedang/sudah dibuat di background
    pub(crate) precomputed: Mutex<std::collections::HashMap<String, crate::compact::Precomputed>>,
    pub(crate) steers: Mutex<std::collections::HashMap<String, Vec<String>>>,
    /// Koneksi MCP yang masih hidup dan error terakhirnya, per id server.
    pub(crate) mcp: Mutex<HashMap<String, std::sync::Arc<crate::mcp::McpClient>>>,
    pub(crate) mcp_errors: Mutex<HashMap<String, String>>,
    /// Browser milik aplikasi; kosong = tool browser tidak ditawarkan ke model.
    pub(crate) browser: std::sync::OnceLock<std::sync::Arc<dyn crate::browser::Browser>>,
}

impl Core {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| Error::msg(e.to_string()))?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(crate::rewind::SCHEMA)?;
        conn.execute_batch(crate::mcp::SCHEMA)?;
        // Migrasi ringan; error "duplicate column" diabaikan. (Kolom `tools` lama dibiarkan tak terpakai.)
        let _ = conn.execute("ALTER TABLE sessions ADD COLUMN kind TEXT NOT NULL DEFAULT 'project'", []);
        let _ = conn.execute("ALTER TABLE sessions ADD COLUMN permission TEXT NOT NULL DEFAULT 'ask'", []);
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).build()?;
        Ok(Self { db: Mutex::new(conn), http, pending: Default::default(), always: Default::default(), retry_base_ms: 2000.into(), steers: Default::default(), precomputed: Default::default(), file_locks: Default::default(), mcp: Default::default(), mcp_errors: Default::default(), browser: Default::default() })
    }

    pub fn set_browser(&self, browser: std::sync::Arc<dyn crate::browser::Browser>) {
        let _ = self.browser.set(browser);
    }

    pub fn http_client(&self) -> reqwest::Client {
        self.http.clone()
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().expect("db mutex poisoned")
    }

    // ---------- providers ----------

    pub fn add_provider(&self, name: &str, kind: Kind, base_url: &str, api_key: &str) -> Result<Provider> {
        let (name, base_url) = (name.trim(), base_url.trim().trim_end_matches('/'));
        if name.is_empty() || base_url.is_empty() {
            return Err(Error::msg("nama dan base URL wajib diisi"));
        }
        let id = new_id();
        if !api_key.is_empty() {
            secrets::set(&id, api_key)?;
        }
        self.conn().execute(
            "INSERT INTO providers(id,name,kind,base_url,created_at) VALUES(?1,?2,?3,?4,?5)",
            params![id, name, kind.as_str(), base_url, now_ms()],
        )?;
        Ok(Provider { id, name: name.into(), kind, base_url: base_url.into(), has_key: !api_key.is_empty() })
    }

    pub fn list_providers(&self) -> Result<Vec<Provider>> {
        let rows: Vec<(String, String, String, String)> = {
            let c = self.conn();
            let mut s = c.prepare("SELECT id,name,kind,base_url FROM providers ORDER BY created_at")?;
            s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<std::result::Result<_, _>>()?
        };
        rows.into_iter()
            .map(|(id, name, kind, base_url)| {
                let has_key = secrets::get(&id)?.is_some();
                Ok(Provider { id, name, kind: Kind::parse(&kind)?, base_url, has_key })
            })
            .collect()
    }

    pub fn delete_provider(&self, id: &str) -> Result<()> {
        {
            let c = self.conn();
            c.execute("UPDATE sessions SET provider_id=NULL, model=NULL WHERE provider_id=?1", [id])?;
            c.execute("DELETE FROM providers WHERE id=?1", [id])?;
        }
        secrets::delete(id)
    }

    pub fn update_provider_key(&self, id: &str, api_key: &str) -> Result<()> {
        let exists: bool = self
            .conn()
            .query_row("SELECT 1 FROM providers WHERE id=?1", [id], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !exists {
            return Err(Error::msg("provider tidak ditemukan"));
        }
        if api_key.is_empty() {
            secrets::delete(id)
        } else {
            secrets::set(id, api_key)
        }
    }

    // ---------- models ----------

    pub fn list_models(&self, provider_id: &str) -> Result<Vec<Model>> {
        let c = self.conn();
        let mut s = c.prepare(
            "SELECT provider_id,id,context_window,context_source FROM models WHERE provider_id=?1 ORDER BY id",
        )?;
        let rows = s
            .query_map([provider_id], |r| {
                Ok(Model {
                    provider_id: r.get(0)?,
                    id: r.get(1)?,
                    context_window: r.get(2)?,
                    context_source: r.get(3)?,
                })
            })?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Ambil daftar model dari `GET /models` provider, lalu simpan.
    /// Override manual dipertahankan.
    pub async fn refresh_models(&self, provider_id: &str) -> Result<Vec<Model>> {
        let (kind, base): (String, String) = self
            .conn()
            .query_row("SELECT kind, base_url FROM providers WHERE id=?1", [provider_id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
            .ok_or_else(|| Error::msg("provider tidak ditemukan"))?;
        let kind = Kind::parse(&kind)?;
        let mut key = secrets::get(provider_id)?.unwrap_or_default();
        let fetched = provider::fetch_models(&self.http, kind, &base, &key).await;
        key.zeroize();
        let fetched = fetched?;
        if fetched.is_empty() {
            return Err(Error::msg("provider tidak mengembalikan model apa pun"));
        }
        {
            let mut c = self.conn();
            let tx = c.transaction()?;
            let manual: HashSet<String> = {
                let mut s =
                    tx.prepare("SELECT id FROM models WHERE provider_id=?1 AND context_source='manual'")?;
                let rows = s.query_map([provider_id], |r| r.get::<_, String>(0))?;
                rows.collect::<std::result::Result<_, _>>()?
            };
            tx.execute("DELETE FROM models WHERE provider_id=?1 AND context_source!='manual'", [provider_id])?;
            for m in fetched.iter().filter(|m| !manual.contains(&m.id)) {
                let (window, src) = match (m.context_window, guess_window(&m.id)) {
                    (Some(w), _) => (w, "api"),
                    (None, Some(w)) => (w, "table"),
                    (None, None) => (DEFAULT_WINDOW, "default"),
                };
                tx.execute(
                    "INSERT INTO models(provider_id,id,context_window,context_source) VALUES(?1,?2,?3,?4)",
                    params![provider_id, m.id, window, src],
                )?;
            }
            tx.commit()?;
        }
        self.list_models(provider_id)
    }

    pub fn set_model_window(&self, provider_id: &str, model: &str, window: u32) -> Result<()> {
        if window < 1000 {
            return Err(Error::msg("context window terlalu kecil"));
        }
        self.conn().execute(
            "INSERT INTO models(provider_id,id,context_window,context_source) VALUES(?1,?2,?3,'manual')
             ON CONFLICT(provider_id,id) DO UPDATE SET context_window=?3, context_source='manual'",
            params![provider_id, model, window],
        )?;
        Ok(())
    }

    pub(crate) fn window_for(&self, provider_id: &str, model: &str) -> u32 {
        self.conn()
            .query_row(
                "SELECT context_window FROM models WHERE provider_id=?1 AND id=?2",
                params![provider_id, model],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .or_else(|| guess_window(model))
            .unwrap_or(DEFAULT_WINDOW)
    }

    // ---------- settings ----------

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            params![key, value],
        )?;
        Ok(())
    }

    /// Tools aktif untuk sesi project kecuali dimatikan di Settings.
    pub fn tools_enabled(&self) -> bool {
        self.get_setting("tools").ok().flatten().map(|v| v != "false").unwrap_or(true)
    }

    /// Gambar terbanyak dalam satu request; 0 = tidak mengirim gambar sama sekali.
    pub fn max_images(&self) -> usize {
        self.get_setting("max_images").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(4)
    }

    /// Langkah tool terbanyak dalam satu giliran; 0 = tanpa batas.
    pub fn max_steps(&self) -> usize {
        match self.get_setting("max_steps").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0) {
            0 => usize::MAX,
            n => n,
        }
    }

    pub fn terminal_read_ask(&self) -> bool {
        self.get_setting("terminal_read_ask").ok().flatten().map(|v| v == "true").unwrap_or(true)
    }

    // ---------- sessions ----------

    /// `kind`: "project" (punya folder, boleh pakai tools) atau "chat" (obrolan biasa tanpa folder).
    /// Folder project boleh dikosongkan saat dibuat; wajib dipilih sebelum mengirim pesan.
    pub fn create_session(
        &self,
        kind: &str,
        folder: Option<&str>,
        provider_id: Option<&str>,
        model: Option<&str>,
    ) -> Result<Session> {
        if !matches!(kind, "project" | "chat") {
            return Err(Error::msg(format!("jenis sesi tidak dikenal: {kind}")));
        }
        let folder = if kind == "chat" { "" } else { folder.unwrap_or("").trim() };
        if !folder.is_empty() && !folder.starts_with("ssh://") && !Path::new(folder).is_dir() {
            return Err(Error::msg(format!("folder tidak ada: {folder}")));
        }
        let (id, now) = (new_id(), now_ms());
        let title = "New chat".to_string();
        self.conn().execute(
            "INSERT INTO sessions(id,title,folder,provider_id,model,created_at,updated_at,kind) VALUES(?1,?2,?3,?4,?5,?6,?6,?7)",
            params![id, title, folder, provider_id, model, now, kind],
        )?;
        Ok(Session {
            id,
            title,
            folder: folder.into(),
            provider_id: provider_id.map(Into::into),
            model: model.map(Into::into),
            created_at: now,
            updated_at: now,
            kind: kind.into(),
            permission: "ask".into(),
        })
    }

    const SESSION_COLS: &'static str = "id,title,folder,provider_id,model,created_at,updated_at,kind,permission";

    fn row_session(r: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
        Ok(Session {
            id: r.get(0)?,
            title: r.get(1)?,
            folder: r.get(2)?,
            provider_id: r.get(3)?,
            model: r.get(4)?,
            created_at: r.get(5)?,
            updated_at: r.get(6)?,
            kind: r.get(7)?,
            permission: r.get(8)?,
        })
    }

    pub fn list_sessions(&self) -> Result<Vec<Session>> {
        let c = self.conn();
        let mut s = c.prepare(&format!("SELECT {} FROM sessions ORDER BY updated_at DESC", Self::SESSION_COLS))?;
        let rows = s.query_map([], Self::row_session)?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    pub fn get_session(&self, id: &str) -> Result<Session> {
        self.conn()
            .query_row(&format!("SELECT {} FROM sessions WHERE id=?1", Self::SESSION_COLS), [id], Self::row_session)
            .optional()?
            .ok_or_else(|| Error::msg("sesi tidak ditemukan"))
    }

    pub fn rename_session(&self, id: &str, title: &str) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::msg("judul kosong"));
        }
        self.conn().execute("UPDATE sessions SET title=?2 WHERE id=?1", params![id, title])?;
        Ok(())
    }

    pub fn delete_session(&self, id: &str) -> Result<()> {
        self.conn().execute("DELETE FROM sessions WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn set_session_model(&self, id: &str, provider_id: &str, model: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE sessions SET provider_id=?2, model=?3 WHERE id=?1",
            params![id, provider_id, model],
        )?;
        Ok(())
    }

    /// Pilih / ganti folder sesi project. "Always allow" lama dicabut karena root tool berubah.
    pub fn set_session_folder(&self, id: &str, folder: &str) -> Result<()> {
        let s = self.get_session(id)?;
        if s.kind != "project" {
            return Err(Error::msg("chat biasa tidak punya folder"));
        }
        let folder = folder.trim();
        if folder.starts_with("ssh://") {
            // sekaligus menguji login key dan alamatnya
            let r = crate::ssh::Remote::parse(folder).ok_or_else(|| Error::msg("alamat SSH tidak valid"))?;
            r.run(&format!("cd {}", crate::ssh::quote(&r.path)), None)?;
        } else if !Path::new(folder).is_dir() {
            return Err(Error::msg(format!("folder tidak ada: {folder}")));
        }
        self.conn().execute("UPDATE sessions SET folder=?2 WHERE id=?1", params![id, folder])?;
        self.reset_permissions(id);
        Ok(())
    }

    pub fn set_session_permission(&self, id: &str, mode: &str) -> Result<()> {
        if !matches!(mode, "ask" | "plan" | "accept_edits" | "bypass") {
            return Err(Error::msg(format!("mode izin tidak dikenal: {mode}")));
        }
        self.conn().execute("UPDATE sessions SET permission=?2 WHERE id=?1", params![id, mode])?;
        Ok(())
    }

    // ---------- messages ----------

    /// Pesan untuk ditampilkan di UI.
    pub fn get_messages(&self, session_id: &str) -> Result<Vec<Message>> {
        let c = self.conn();
        let mut s = c.prepare("SELECT id,role,parts,created_at FROM messages WHERE session_id=?1 ORDER BY seq")?;
        let rows: Vec<(String, String, String, i64)> = s
            .query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, role, parts, created_at)| {
                let raw: Vec<serde_json::Value> = serde_json::from_str(&parts).unwrap_or_default();
                let text = raw
                    .iter()
                    .filter(|p| p.get("type").and_then(|t| t.as_str()) == Some("text"))
                    .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                    .collect::<String>();
                Message { id, role, text, parts: raw, created_at }
            })
            .collect())
    }

    /// Riwayat untuk dikirim ke model. Tool-call yang tidak punya hasil (mis. dibatalkan atau app crash)
    /// diberi hasil sintetis supaya request tidak ditolak provider. Kalau tools dimatikan, bagian tool dibuang.
    /// Riwayat yang dikirim ke model, lengkap dengan nomor urut tiap pesan: mulai dari ringkasan kompaksi terakhir,
    /// disusul pesan terbaru yang dipertahankan utuh (`keep_from`), lalu pesan sesudah ringkasan.
    pub(crate) fn history_rows(&self, session_id: &str) -> Result<Vec<(i64, ChatMessage)>> {
        let rows: Vec<(i64, String, String)> = {
            let c = self.conn();
            let mut s = c.prepare("SELECT seq,role,parts FROM messages WHERE session_id=?1 ORDER BY seq")?;
            s.query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?
        };
        let msgs = rows.into_iter().map(|(seq, role, parts)| {
            let raw: Vec<serde_json::Value> = serde_json::from_str(&parts).unwrap_or_default();
            let parts = raw
                .into_iter()
                .filter_map(|v| serde_json::from_value::<Part>(v).ok())
                .filter(|p| !matches!(p, Part::Thinking { .. }))
                .collect();
            (seq, ChatMessage { role, parts })
        })
        // pesan yang isinya hanya penalaran (mis. dihentikan di tengah jalan) tidak boleh terkirim kosong
        .filter(|(_, m): &(i64, ChatMessage)| !m.parts.is_empty())
        .collect::<Vec<_>>();
        // Pesan sebelum ringkasan terakhir tetap tampil di UI tapi tidak dikirim, kecuali yang dipertahankan.
        let Some(at) = msgs.iter().rposition(|(_, m)| m.parts.iter().any(|p| matches!(p, Part::Summary { .. }))) else {
            return Ok(msgs);
        };
        let keep = msgs[at].1.parts.iter().find_map(|p| if let Part::Summary { keep_from, .. } = p { *keep_from } else { None });
        let mut out = vec![msgs[at].clone()];
        out.extend(msgs[..at].iter().filter(|(seq, _)| keep.is_some_and(|k| *seq >= k)).cloned());
        out.extend(msgs[at + 1..].iter().cloned());
        Ok(out)
    }

    pub fn history(&self, session_id: &str, tools_on: bool) -> Result<Vec<ChatMessage>> {
        let msgs = self.history_rows(session_id)?.into_iter().map(|(_, m)| m);
        if tools_on {
            return Ok(repair_tool_pairs(msgs.collect()));
        }
        Ok(msgs
            .filter(|m| m.role != "tool")
            .map(|mut m| {
                m.parts.retain(|p| matches!(p, Part::Text { .. } | Part::Summary { .. } | Part::File { .. } | Part::Image { .. }));
                m
            })
            .filter(|m| !m.parts.is_empty())
            .collect())
    }

    pub(crate) fn insert_message(&self, session_id: &str, role: &str, parts: &[Part]) -> Result<Message> {
        let (id, now) = (new_id(), now_ms());
        let json = serde_json::to_string(parts)?;
        let c = self.conn();
        c.execute(
            "INSERT INTO messages(id,session_id,seq,role,parts,created_at)
             VALUES(?1,?2,(SELECT COALESCE(MAX(seq),0)+1 FROM messages WHERE session_id=?2),?3,?4,?5)",
            params![id, session_id, role, json, now],
        )?;
        c.execute("UPDATE sessions SET updated_at=?2 WHERE id=?1", params![session_id, now])?;
        let text = parts.iter().filter_map(|p| if let Part::Text { text } = p { Some(text.as_str()) } else { None }).collect();
        let raw = parts.iter().filter_map(|p| serde_json::to_value(p).ok()).collect();
        Ok(Message { id, role: role.into(), text, parts: raw, created_at: now })
    }
}

/// Pastikan setiap tool-call di pesan assistant punya tool_result tepat sesudahnya.
pub(crate) fn repair_tool_pairs(history: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut out = Vec::with_capacity(history.len());
    let mut it = history.into_iter().peekable();
    while let Some(m) = it.next() {
        let ids: Vec<String> = if m.role == "assistant" {
            m.parts.iter().filter_map(|p| if let Part::ToolCall { id, .. } = p { Some(id.clone()) } else { None }).collect()
        } else {
            vec![]
        };
        out.push(m);
        if ids.is_empty() {
            continue;
        }
        let mut tool = if it.peek().is_some_and(|n| n.role == "tool") {
            it.next().unwrap()
        } else {
            ChatMessage { role: "tool".into(), parts: vec![] }
        };
        for id in ids {
            let has = tool.parts.iter().any(|p| matches!(p, Part::ToolResult { id: i, .. } if *i == id));
            if !has {
                tool.parts.push(Part::ToolResult { id, content: "Cancelled: no result was recorded.".into(), is_error: true, duration_ms: None });
            }
        }
        out.push(tool);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repair_adds_missing_results() {
        let call = |id: &str| Part::ToolCall { id: id.into(), name: "read".into(), args: json!({}) };
        let h = vec![
            ChatMessage::text("user", "x"),
            ChatMessage { role: "assistant".into(), parts: vec![call("a"), call("b")] },
            ChatMessage { role: "tool".into(), parts: vec![Part::ToolResult { id: "a".into(), content: "ok".into(), is_error: false, duration_ms: None }] },
            ChatMessage { role: "assistant".into(), parts: vec![call("c")] },
        ];
        let r = repair_tool_pairs(h);
        assert_eq!(r.len(), 5);
        assert_eq!(r[2].parts.len(), 2); // a asli + b sintetis
        assert_eq!(r[4].role, "tool"); // c dibuatkan pesan tool baru
    }
}
