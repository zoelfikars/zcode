//! Persistensi SQLite + manajemen provider, model, dan sesi.

use crate::context::{guess_window, DEFAULT_WINDOW};
use crate::error::{Error, Result};
use crate::types::*;
use crate::{provider, secrets};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
}

impl Core {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| Error::msg(e.to_string()))?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        conn.execute_batch(SCHEMA)?;
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).build()?;
        Ok(Self { db: Mutex::new(conn), http })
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
        let key = secrets::get(provider_id)?.unwrap_or_default();
        let fetched = provider::fetch_models(&self.http, kind, &base, &key).await?;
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

    // ---------- sessions ----------

    pub fn create_session(&self, folder: &str, provider_id: Option<&str>, model: Option<&str>) -> Result<Session> {
        if !Path::new(folder).is_dir() {
            return Err(Error::msg(format!("folder tidak ada: {folder}")));
        }
        let (id, now) = (new_id(), now_ms());
        let title = "New chat".to_string();
        self.conn().execute(
            "INSERT INTO sessions(id,title,folder,provider_id,model,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?6)",
            params![id, title, folder, provider_id, model, now],
        )?;
        Ok(Session {
            id,
            title,
            folder: folder.into(),
            provider_id: provider_id.map(Into::into),
            model: model.map(Into::into),
            created_at: now,
            updated_at: now,
        })
    }

    fn row_session(r: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
        Ok(Session {
            id: r.get(0)?,
            title: r.get(1)?,
            folder: r.get(2)?,
            provider_id: r.get(3)?,
            model: r.get(4)?,
            created_at: r.get(5)?,
            updated_at: r.get(6)?,
        })
    }

    pub fn list_sessions(&self) -> Result<Vec<Session>> {
        let c = self.conn();
        let mut s = c.prepare(
            "SELECT id,title,folder,provider_id,model,created_at,updated_at FROM sessions ORDER BY updated_at DESC",
        )?;
        let rows = s.query_map([], Self::row_session)?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    pub fn get_session(&self, id: &str) -> Result<Session> {
        self.conn()
            .query_row(
                "SELECT id,title,folder,provider_id,model,created_at,updated_at FROM sessions WHERE id=?1",
                [id],
                Self::row_session,
            )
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

    // ---------- messages ----------

    pub fn get_messages(&self, session_id: &str) -> Result<Vec<Message>> {
        let c = self.conn();
        let mut s = c.prepare("SELECT id,role,parts,created_at FROM messages WHERE session_id=?1 ORDER BY seq")?;
        let rows: Vec<(String, String, String, i64)> = s
            .query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, role, parts, created_at)| Message { id, role, text: parts_to_text(&parts), created_at })
            .collect())
    }

    pub(crate) fn insert_message(&self, session_id: &str, role: &str, text: &str) -> Result<Message> {
        let (id, now) = (new_id(), now_ms());
        let parts = serde_json::json!([{ "type": "text", "text": text }]).to_string();
        let c = self.conn();
        c.execute(
            "INSERT INTO messages(id,session_id,seq,role,parts,created_at)
             VALUES(?1,?2,(SELECT COALESCE(MAX(seq),0)+1 FROM messages WHERE session_id=?2),?3,?4,?5)",
            params![id, session_id, role, parts, now],
        )?;
        c.execute("UPDATE sessions SET updated_at=?2 WHERE id=?1", params![session_id, now])?;
        Ok(Message { id, role: role.into(), text: text.into(), created_at: now })
    }
}

fn parts_to_text(parts: &str) -> String {
    serde_json::from_str::<Vec<serde_json::Value>>(parts)
        .unwrap_or_default()
        .iter()
        .filter(|p| p.get("type").and_then(|t| t.as_str()) == Some("text"))
        .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
        .collect::<Vec<_>>()
        .join("")
}
