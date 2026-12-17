//! MCP (Model Context Protocol): tool tambahan dari server luar, lewat perintah lokal (stdio) atau URL
//! (Streamable HTTP).
//!
//! Server hanya ditambahkan user lewat Settings, tidak pernah dibaca dari file project: menjalankan
//! server berarti menjalankan program. Nilai env/header disimpan di Credential Manager.

use crate::chat::TurnEvent;
use crate::db::new_id;
use crate::error::{Error, Result};
use crate::tools::{self, ToolDef};
use crate::{Core, secrets};
use futures_util::StreamExt;
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, oneshot};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mcp_servers(
  id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, transport TEXT NOT NULL, target TEXT NOT NULL,
  vars TEXT NOT NULL,             -- JSON: nama env/header saja; nilainya di Credential Manager
  enabled INTEGER NOT NULL DEFAULT 1);
";

const PROTOCOL: &str = "2025-06-18";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60); // `npx` pertama kali bisa mengunduh dulu
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_OUTPUT: usize = 30_000;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub id: String,
    pub name: String,
    /// "stdio" | "http"
    pub transport: String,
    /// Baris perintah atau URL.
    pub target: String,
    pub enabled: bool,
    /// Nama env (stdio) atau header (http) yang tersimpan.
    pub vars: Vec<String>,
    pub connected: bool,
    pub tools: Vec<String>,
    pub error: Option<String>,
}

struct McpTool {
    name: String,
    description: String,
    schema: Value,
}

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

enum Transport {
    Stdio {
        stdin: Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>,
        waiting: Waiting,
        child: Mutex<tokio::process::Child>,
        stderr: Arc<Mutex<String>>,
    },
    Http {
        http: reqwest::Client,
        url: String,
        headers: Vec<(String, String)>,
        session: Mutex<Option<String>>,
    },
}

pub(crate) struct McpClient {
    transport: Transport,
    next_id: AtomicU64,
    closed: Arc<AtomicBool>,
    tools: Vec<McpTool>,
}

impl Drop for McpClient {
    fn drop(&mut self) {
        if let Transport::Stdio { child, .. } = &self.transport {
            let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
            tools::kill_tree(child.id()); // `npx` dkk. punya proses anak
            let _ = child.start_kill();
        }
    }
}

/// Pecah baris perintah; tanda kutip ganda menjaga spasi (mis. path Windows).
fn split_command(line: &str) -> Vec<String> {
    let mut out = vec![];
    let (mut word, mut quoted, mut any) = (String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(word);
    }
    out
}

/// Di Windows `npx`, `uvx` dll. berupa `.cmd`, yang tidak ditemukan kalau dipanggil tanpa ekstensi.
fn resolve_program(name: &str) -> String {
    if cfg!(windows) && !name.contains(['/', '\\', '.']) {
        for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
            for ext in ["exe", "cmd", "bat"] {
                let p = dir.join(format!("{name}.{ext}"));
                if p.is_file() {
                    return p.to_string_lossy().into_owned();
                }
            }
        }
    }
    name.to_string()
}

impl McpClient {
    async fn connect(transport: &str, target: &str, vars: Vec<(String, String)>, http: &reqwest::Client) -> Result<Self> {
        let closed = Arc::new(AtomicBool::new(false));
        let transport = match transport {
            "http" => Transport::Http {
                http: http.clone(),
                url: target.to_string(),
                headers: vars,
                session: Mutex::new(None),
            },
            _ => spawn_stdio(target, vars, closed.clone())?,
        };
        let mut client = Self { transport, next_id: AtomicU64::new(1), closed, tools: vec![] };
        client
            .request(
                "initialize",
                json!({"protocolVersion": PROTOCOL, "capabilities": {},
                       "clientInfo": {"name": "zcode", "version": env!("CARGO_PKG_VERSION")}}),
                CONNECT_TIMEOUT,
            )
            .await?;
        client.notify("notifications/initialized").await?;
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let params = cursor.as_ref().map_or_else(|| json!({}), |c| json!({"cursor": c}));
            let page = client.request("tools/list", params, CONNECT_TIMEOUT).await?;
            for t in page["tools"].as_array().into_iter().flatten() {
                let Some(name) = t["name"].as_str() else { continue };
                client.tools.push(McpTool {
                    name: name.to_string(),
                    description: t["description"].as_str().unwrap_or("").to_string(),
                    schema: if t["inputSchema"].is_object() { t["inputSchema"].clone() } else { json!({"type": "object"}) },
                });
            }
            cursor = page["nextCursor"].as_str().map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(client)
    }

    async fn notify(&self, method: &str) -> Result<()> {
        let message = json!({"jsonrpc": "2.0", "method": method});
        match &self.transport {
            Transport::Stdio { stdin, .. } => write_line(stdin, &message).await,
            Transport::Http { .. } => self.post(&message, None).await.map(|_| ()),
        }
    }

    async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let answer = async {
            match &self.transport {
                Transport::Stdio { stdin, waiting, stderr, .. } => {
                    let (tx, rx) = oneshot::channel();
                    waiting.lock().expect("mcp waiting").insert(id, tx);
                    let sent = if self.closed.load(Ordering::SeqCst) {
                        Err(Error::msg("server stopped"))
                    } else {
                        write_line(stdin, &message).await
                    };
                    let reply = match sent {
                        Ok(()) => rx.await.map_err(|_| Error::msg("server stopped")),
                        Err(e) => Err(e),
                    };
                    reply.map_err(|e| {
                        waiting.lock().expect("mcp waiting").remove(&id);
                        let log = stderr.lock().expect("mcp stderr").trim().to_string();
                        if log.is_empty() { e } else { Error::msg(format!("{e}: {log}")) }
                    })
                }
                Transport::Http { .. } => self.post(&message, Some(id)).await,
            }
        };
        let reply = tokio::time::timeout(timeout, answer)
            .await
            .map_err(|_| Error::msg(format!("no response to {method} after {}s", timeout.as_secs())))??;
        if let Some(e) = reply.get("error").filter(|e| !e.is_null()) {
            return Err(Error::msg(e["message"].as_str().map_or_else(|| e.to_string(), str::to_string)));
        }
        Ok(reply["result"].clone())
    }

    /// Streamable HTTP: jawaban bisa berupa JSON biasa atau SSE.
    async fn post(&self, message: &Value, id: Option<u64>) -> Result<Value> {
        let Transport::Http { http, url, headers, session } = &self.transport else {
            return Err(Error::msg("bukan server HTTP"));
        };
        let mut req = http
            .post(url)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", PROTOCOL)
            .json(message);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        if let Some(s) = session.lock().expect("mcp session").clone() {
            req = req.header("mcp-session-id", s);
        }
        let resp = req.send().await?;
        if let Some(s) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            *session.lock().expect("mcp session") = Some(s.to_string());
        }
        let status = resp.status();
        if !status.is_success() {
            // sesi kedaluwarsa dsb: sambung ulang di giliran berikutnya
            if status.as_u16() == 404 {
                self.closed.store(true, Ordering::SeqCst);
            }
            let body: String = resp.text().await.unwrap_or_default().chars().take(300).collect();
            return Err(Error::msg(format!("HTTP {status} {body}")));
        }
        let Some(id) = id else { return Ok(Value::Null) };
        let sse = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("text/event-stream"));
        if !sse {
            return Ok(resp.json().await?);
        }
        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = vec![];
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line);
                let Some(data) = line.trim().strip_prefix("data:") else { continue };
                let Ok(v) = serde_json::from_str::<Value>(data.trim()) else { continue };
                if v["id"].as_u64() == Some(id) && v.get("method").is_none() {
                    return Ok(v);
                }
            }
        }
        Err(Error::msg("stream ended without a response"))
    }

    /// `Ok((teks, is_error))`.
    async fn call(&self, tool: &str, args: &Value) -> Result<(String, bool)> {
        let result = self.request("tools/call", json!({"name": tool, "arguments": args}), CALL_TIMEOUT).await?;
        let mut out: Vec<String> = result["content"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| match c["type"].as_str() {
                Some("text") => c["text"].as_str().unwrap_or("").to_string(),
                Some("resource") => c["resource"]["text"].as_str().unwrap_or("[binary resource]").to_string(),
                other => format!("[{} content not shown]", other.unwrap_or("unknown")),
            })
            .collect();
        if out.is_empty() && !result["structuredContent"].is_null() {
            out.push(result["structuredContent"].to_string());
        }
        let mut text = out.join("\n");
        if text.chars().count() > MAX_OUTPUT {
            text = format!("{}\n…(truncated)", text.chars().take(MAX_OUTPUT).collect::<String>());
        }
        Ok((text, result["isError"].as_bool().unwrap_or(false)))
    }
}

async fn write_line(stdin: &tokio::sync::Mutex<tokio::process::ChildStdin>, message: &Value) -> Result<()> {
    let mut stdin = stdin.lock().await;
    stdin.write_all(format!("{message}\n").as_bytes()).await?;
    stdin.flush().await?;
    Ok(())
}

fn spawn_stdio(command: &str, env: Vec<(String, String)>, closed: Arc<AtomicBool>) -> Result<Transport> {
    let parts = split_command(command);
    let Some((program, args)) = parts.split_first() else {
        return Err(Error::msg("command is empty"));
    };
    let mut cmd = tokio::process::Command::new(resolve_program(program));
    cmd.args(args).envs(env).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(unix)]
    cmd.process_group(0); // kill_tree mematikan lewat process group
    let mut child = cmd.spawn().map_err(|e| Error::msg(format!("cannot start `{program}`: {e}")))?;
    let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take().expect("piped stdin")));
    let stdout = child.stdout.take().expect("piped stdout");
    let errput = child.stderr.take().expect("piped stderr");
    let waiting: Waiting = Default::default();
    let stderr: Arc<Mutex<String>> = Default::default();

    let log = stderr.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(errput).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut log = log.lock().expect("mcp stderr");
            log.push_str(&line);
            log.push('\n');
            let extra = log.chars().count().saturating_sub(600);
            if extra > 0 {
                *log = log.chars().skip(extra).collect();
            }
        }
    });

    let (queue, input) = (waiting.clone(), stdin.clone());
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if let Some(method) = v.get("method").and_then(Value::as_str) {
                // permintaan dari server (ping, dll.) harus dijawab supaya tidak menggantung
                if let Some(id) = v.get("id") {
                    let reply = if method == "ping" {
                        json!({"jsonrpc": "2.0", "id": id, "result": {}})
                    } else {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}})
                    };
                    let _ = write_line(&input, &reply).await;
                }
            } else if let Some(id) = v.get("id").and_then(Value::as_u64) {
                if let Some(tx) = queue.lock().expect("mcp waiting").remove(&id) {
                    let _ = tx.send(v);
                }
            }
        }
        closed.store(true, Ordering::SeqCst);
        queue.lock().expect("mcp waiting").clear(); // semua penunggu dapat "server stopped"
    });

    Ok(Transport::Stdio { stdin, waiting, child: Mutex::new(child), stderr })
}

/// Nama tool yang dikirim ke model: `mcp__<server>__<tool>`, dibatasi aturan nama tool provider.
fn exposed_name(server: &str, tool: &str) -> String {
    format!("mcp__{server}__{tool}")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .take(64)
        .collect()
}

/// Tool MCP yang tersedia untuk satu giliran.
#[derive(Default)]
pub(crate) struct Toolbox {
    pub defs: Vec<ToolDef>,
    routes: HashMap<String, (Arc<McpClient>, String)>,
}

impl Toolbox {
    /// `(teks, is_error, dibatalkan)`.
    pub async fn call(&self, name: &str, args: &Value, cancel: &Notify) -> (String, bool, bool) {
        let Some((client, tool)) = self.routes.get(name) else {
            return (format!("Error: tool {name} is not available"), true, false);
        };
        if !args.is_object() {
            return ("Error: arguments are not a valid JSON object".into(), true, false);
        }
        tokio::select! {
            r = client.call(tool, args) => match r {
                Ok((text, is_error)) => (text, is_error, false),
                Err(e) => (format!("Error: {e}"), true, false),
            },
            _ = cancel.notified() => ("Cancelled by user.".into(), true, true),
        }
    }
}

struct Row {
    id: String,
    name: String,
    transport: String,
    target: String,
    vars: Vec<String>,
    enabled: bool,
}

fn var_account(server: &str, var: &str) -> String {
    format!("mcp:{server}:{var}")
}

impl Core {
    fn mcp_rows(&self) -> Result<Vec<Row>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT id,name,transport,target,vars,enabled FROM mcp_servers ORDER BY name")?;
        let rows = st
            .query_map([], |r| {
                Ok(Row {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    transport: r.get(2)?,
                    target: r.get(3)?,
                    vars: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                    enabled: r.get(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn mcp_status(&self, row: Row) -> McpStatus {
        let client = self.mcp.lock().expect("mcp").get(&row.id).cloned();
        let client = client.filter(|c| !c.closed.load(Ordering::SeqCst));
        McpStatus {
            connected: client.is_some(),
            tools: client.map(|c| c.tools.iter().map(|t| t.name.clone()).collect()).unwrap_or_default(),
            error: self.mcp_errors.lock().expect("mcp errors").get(&row.id).cloned(),
            id: row.id,
            name: row.name,
            transport: row.transport,
            target: row.target,
            enabled: row.enabled,
            vars: row.vars,
        }
    }

    pub fn list_mcp(&self) -> Result<Vec<McpStatus>> {
        Ok(self.mcp_rows()?.into_iter().map(|r| self.mcp_status(r)).collect())
    }

    /// `vars` = env (stdio) atau header (http). Mengembalikan id; belum menyambung.
    pub fn add_mcp(&self, name: &str, transport: &str, target: &str, vars: &[(String, String)]) -> Result<String> {
        let (name, target) = (name.trim(), target.trim());
        if name.is_empty() || name.len() > 24 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(Error::msg("name may only use letters, numbers, - and _ (max 24)"));
        }
        match transport {
            "stdio" if !split_command(target).is_empty() => {}
            "http" if target.starts_with("http://") || target.starts_with("https://") => {}
            "http" => return Err(Error::msg("URL must start with http:// or https://")),
            "stdio" => return Err(Error::msg("command is empty")),
            _ => return Err(Error::msg("unknown transport")),
        }
        if self.mcp_rows()?.iter().any(|r| r.name.eq_ignore_ascii_case(name)) {
            return Err(Error::msg(format!("a server named {name} already exists")));
        }
        let id = new_id();
        for (k, v) in vars {
            secrets::set(&var_account(&id, k), v)?;
        }
        let keys: Vec<&String> = vars.iter().map(|(k, _)| k).collect();
        self.conn().execute(
            "INSERT INTO mcp_servers(id,name,transport,target,vars) VALUES(?1,?2,?3,?4,?5)",
            params![id, name, transport, target, serde_json::to_string(&keys)?],
        )?;
        Ok(id)
    }

    pub fn remove_mcp(&self, id: &str) -> Result<()> {
        for row in self.mcp_rows()?.into_iter().filter(|r| r.id == id) {
            for k in &row.vars {
                secrets::delete(&var_account(id, k))?;
            }
        }
        self.conn().execute("DELETE FROM mcp_servers WHERE id=?1", [id])?;
        self.disconnect_mcp(id);
        Ok(())
    }

    pub fn set_mcp_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        self.conn().execute("UPDATE mcp_servers SET enabled=?2 WHERE id=?1", params![id, enabled])?;
        if !enabled {
            self.disconnect_mcp(id);
        }
        Ok(())
    }

    fn disconnect_mcp(&self, id: &str) {
        self.mcp.lock().expect("mcp").remove(id);
        self.mcp_errors.lock().expect("mcp errors").remove(id);
    }

    /// Sambung (atau pakai koneksi yang masih hidup). Hasil gagal dicatat untuk ditampilkan.
    async fn mcp_client(&self, row: &Row) -> Result<Arc<McpClient>> {
        if let Some(c) = self.mcp.lock().expect("mcp").get(&row.id).cloned()
            && !c.closed.load(Ordering::SeqCst)
        {
            return Ok(c);
        }
        let connected = async {
            let mut vars = vec![];
            for k in &row.vars {
                let value = secrets::get(&var_account(&row.id, k))?
                    .ok_or_else(|| Error::msg(format!("value of {k} is missing; add the server again")))?;
                vars.push((k.clone(), value));
            }
            McpClient::connect(&row.transport, &row.target, vars, &self.http).await
        }
        .await;
        let mut errors = self.mcp_errors.lock().expect("mcp errors");
        match connected {
            Ok(client) => {
                errors.remove(&row.id);
                let client = Arc::new(client);
                self.mcp.lock().expect("mcp").insert(row.id.clone(), client.clone());
                Ok(client)
            }
            Err(e) => {
                errors.insert(row.id.clone(), e.to_string());
                Err(e)
            }
        }
    }

    /// Sambung ulang satu server (tombol di Settings).
    pub async fn connect_mcp(&self, id: &str) -> Result<McpStatus> {
        self.disconnect_mcp(id);
        let row = self.mcp_rows()?.into_iter().find(|r| r.id == id).ok_or_else(|| Error::msg("server not found"))?;
        let _ = self.mcp_client(&row).await; // errornya ikut di status
        Ok(self.mcp_status(row))
    }

    /// Tool dari semua server aktif. Server yang gagal dilewati, tidak menggagalkan giliran.
    pub(crate) async fn mcp_toolbox(
        &self,
        cancel: &Notify,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Result<Option<Toolbox>> {
        let rows: Vec<Row> = self.mcp_rows()?.into_iter().filter(|r| r.enabled).collect();
        let mut toolbox = Toolbox::default();
        if rows.is_empty() {
            return Ok(Some(toolbox));
        }
        emit(TurnEvent::Status { text: "Connecting MCP servers…".into() });
        let connecting = futures_util::future::join_all(rows.iter().map(|r| self.mcp_client(r)));
        let results = tokio::select! {
            r = connecting => r,
            _ = cancel.notified() => return Ok(None),
        };
        for (row, result) in rows.iter().zip(results) {
            match result {
                Ok(client) => {
                    for t in &client.tools {
                        let name = exposed_name(&row.name, &t.name);
                        if toolbox.routes.contains_key(&name) {
                            continue;
                        }
                        toolbox.defs.push(ToolDef {
                            name: name.clone().into(),
                            description: t.description.clone().into(),
                            schema: t.schema.clone(),
                        });
                        toolbox.routes.insert(name, (client.clone(), t.name.clone()));
                    }
                }
                Err(e) => emit(TurnEvent::Status { text: format!("MCP {} unavailable: {e}", row.name) }),
            }
        }
        Ok(Some(toolbox))
    }

    /// Perkiraan token definisi tool dari server yang sudah tersambung.
    pub(crate) fn mcp_tool_tokens(&self) -> u32 {
        let clients = self.mcp.lock().expect("mcp");
        clients
            .values()
            .flat_map(|c| &c.tools)
            .map(|t| {
                use crate::context::estimate_tokens;
                estimate_tokens(&t.name) + estimate_tokens(&t.description) + estimate_tokens(&t.schema.to_string())
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_and_tool_names() {
        assert_eq!(split_command(r#"npx -y pkg "C:\My Dir" """#), ["npx", "-y", "pkg", r"C:\My Dir", ""]);
        assert!(split_command("   ").is_empty());
        assert_eq!(exposed_name("fs", "read.file"), "mcp__fs__read_file");
        assert_eq!(exposed_name("s", &"x".repeat(99)).len(), 64);
    }
}
