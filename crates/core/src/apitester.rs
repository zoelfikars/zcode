use crate::db::new_id;
use crate::error::{Error, Result};
use crate::secrets;
use crate::tools::{remote, resolve_for_write};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE};
use reqwest::{Client, Method, Url};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use zeroize::Zeroize;

const API_FILE: &str = ".zcode/api.json";
const MAX_STORE_BYTES: u64 = 10 * 1024 * 1024;
const MAX_RESP_BYTES: usize = 10 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvItem {
    pub id: String,
    pub key: String,
    pub value: String,
    pub enabled: bool,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub has_value: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormItem {
    pub id: String,
    pub key: String,
    pub value: String,
    pub kind: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ApiAuth {
    None,
    Bearer { token: String },
    Basic { username: String, password: String },
    #[serde(rename_all = "camelCase")]
    Apikey { key: String, value: String, add_to: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ApiBody {
    None,
    Raw { format: String, text: String },
    Urlencoded { items: Vec<KvItem> },
    Formdata { items: Vec<FormItem> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiRequest {
    pub id: String,
    pub name: String,
    pub method: String,
    pub url: String,
    pub params: Vec<KvItem>,
    pub headers: Vec<KvItem>,
    pub auth: ApiAuth,
    pub body: ApiBody,
    #[serde(default)]
    pub insecure: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiCollection {
    pub id: String,
    pub name: String,
    pub requests: Vec<ApiRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiEnv {
    pub id: String,
    pub name: String,
    pub vars: Vec<KvItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiHistoryItem {
    pub id: String,
    pub timestamp: i64,
    pub request: ApiRequest,
    pub status: Option<u16>,
    pub status_text: String,
    pub duration_ms: u64,
    pub size_bytes: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiStoreData {
    pub collections: Vec<ApiCollection>,
    pub environments: Vec<ApiEnv>,
    pub active_env_id: Option<String>,
    pub history: Vec<ApiHistoryItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub is_base64: bool,
    pub content_type: String,
    pub duration_ms: u64,
    pub size_bytes: usize,
    pub final_url: String,
}

fn secret_account(env_id: &str, var_id: &str) -> String {
    format!("api-env:{env_id}:{var_id}")
}

pub fn load(root: &Path) -> Result<ApiStoreData> {
    let mut data = load_raw(root)?;
    for env in &mut data.environments {
        for var in &mut env.vars {
            if var.secret {
                var.has_value = secrets::get(&secret_account(&env.id, &var.id))?.is_some_and(|v| !v.is_empty());
                var.value.clear();
            } else {
                var.has_value = !var.value.is_empty();
            }
        }
    }
    Ok(data)
}

pub fn reveal_secret(env_id: &str, var_id: &str) -> Result<String> {
    Ok(secrets::get(&secret_account(env_id, var_id))?.unwrap_or_default())
}

pub fn save(root: &Path, data: &ApiStoreData) -> Result<()> {
    let old = load_raw(root).unwrap_or_default();
    let mut kept = std::collections::HashSet::new();
    let mut disk = data.clone();
    for env in &mut disk.environments {
        for var in &mut env.vars {
            if var.secret {
                let acc = secret_account(&env.id, &var.id);
                if !var.value.is_empty() {
                    secrets::set(&acc, &var.value)?;
                    var.has_value = true;
                } else if !var.has_value {
                    let _ = secrets::delete(&acc);
                }
                kept.insert(acc);
                var.value.zeroize();
            } else {
                var.has_value = false;
            }
        }
    }
    for env in &old.environments {
        for var in &env.vars {
            if var.secret {
                let acc = secret_account(&env.id, &var.id);
                if !kept.contains(&acc) {
                    let _ = secrets::delete(&acc);
                }
            }
        }
    }
    let json = serde_json::to_string(&disk)?;
    match remote(root) {
        Some(r) => {
            if r.write(API_FILE, json.as_bytes())? {
                ensure_remote_gitignore(&r);
            }
        }
        None => {
            let target = resolve_for_write(root, API_FILE)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(target, json)?;
            ensure_local_gitignore(root);
        }
    }
    Ok(())
}

fn load_raw(root: &Path) -> Result<ApiStoreData> {
    let bytes = match remote(root) {
        Some(r) => match r.read(API_FILE, MAX_STORE_BYTES) {
            Ok(crate::ssh::Read::File(b)) => b,
            Ok(_) => return Err(Error::msg("invalid api store path")),
            Err(_) => return Ok(ApiStoreData::default()),
        },
        None => {
            let p = root.join(API_FILE);
            if !p.exists() {
                return Ok(ApiStoreData::default());
            }
            std::fs::read(p)?
        }
    };
    if bytes.is_empty() {
        return Ok(ApiStoreData::default());
    }
    serde_json::from_slice(&bytes).map_err(|e| Error::msg(format!("invalid {API_FILE}: {e}")))
}

fn has_gitignore_entry(content: &str) -> bool {
    content.lines().any(|l| {
        matches!(
            l.trim(),
            ".zcode/api.json" | "/.zcode/api.json" | ".zcode/" | ".zcode" | "/.zcode/" | "/.zcode" | ".*"
        )
    })
}

fn ensure_local_gitignore(root: &Path) {
    if root.join(".git").exists()
        && Command::new("git")
            .args(["-C"])
            .arg(root)
            .args(["check-ignore", "-q", API_FILE])
            .status()
            .is_ok_and(|s| s.success())
    {
        return;
    }
    let gi = root.join(".gitignore");
    let existing = std::fs::read_to_string(&gi).unwrap_or_default();
    if !has_gitignore_entry(&existing) {
        let sep = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
        let _ = std::fs::write(&gi, format!("{existing}{sep}{API_FILE}\n"));
    }
}

fn ensure_remote_gitignore(r: &crate::ssh::Remote) {
    let cmd = format!(
        "cd {} && (git check-ignore -q {API_FILE} 2>/dev/null || grep -qxF '{API_FILE}' .gitignore 2>/dev/null || printf '%s\\n' '{API_FILE}' >> .gitignore)",
        crate::ssh::quote(&r.path)
    );
    let _ = r.run(&cmd, None);
}

fn normalize_url(raw: &str) -> Result<Url> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(Error::msg("URL is empty"));
    }
    let expanded = if let Some(rest) = s.strip_prefix(':') {
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            format!("http://localhost:{rest}")
        } else {
            s.to_string()
        }
    } else if !s.contains("://") {
        let head = s.split('/').next().unwrap_or("");
        let is_port = !head.is_empty() && head.len() <= 5 && head.chars().all(|c| c.is_ascii_digit());
        if is_port {
            format!("http://localhost:{s}")
        } else {
            let low = s.to_ascii_lowercase();
            let local = low.starts_with("localhost")
                || low.starts_with("127.")
                || low.starts_with("0.0.0.0")
                || low.starts_with("[::1]");
            format!("{}{s}", if local { "http://" } else { "https://" })
        }
    } else {
        s.to_string()
    };
    let url = Url::parse(&expanded).map_err(|e| Error::msg(format!("invalid URL: {e}")))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(Error::msg("URL must use http:// or https://"));
    }
    Ok(url)
}

fn build_multipart(items: &[FormItem]) -> Result<(String, Vec<u8>)> {
    let boundary = format!("----zcode{}", new_id());
    let mut out = Vec::new();
    for item in items.iter().filter(|i| i.enabled && !i.key.is_empty()) {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        if item.kind == "file" {
            let path = Path::new(&item.value);
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            let bytes = std::fs::read(path).map_err(|e| Error::msg(format!("cannot read {}: {e}", item.value)))?;
            out.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n",
                    item.key.replace('"', "\\\""),
                    name.replace('"', "\\\"")
                )
                .as_bytes(),
            );
            out.extend_from_slice(&bytes);
            out.extend_from_slice(b"\r\n");
        } else {
            out.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{}\"\r\n\r\n", item.key.replace('"', "\\\"")).as_bytes(),
            );
            out.extend_from_slice(item.value.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Ok((format!("multipart/form-data; boundary={boundary}"), out))
}

fn resolve_text(input: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let key = after[..end].trim();
            if let Some(val) = vars.get(key) {
                out.push_str(val);
            } else {
                out.push_str(&rest[start..start + 2 + end + 2]);
            }
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

pub async fn send(default_http: &Client, folder: &Path, env_id: Option<&str>, mut req: ApiRequest) -> Result<ApiResponse> {
    let mut secret_vals: Vec<String> = Vec::new();
    if let Some(eid) = env_id {
        let store = load_raw(folder).unwrap_or_default();
        if let Some(env) = store.environments.into_iter().find(|e| e.id == eid) {
            let mut vars: HashMap<String, String> = HashMap::new();
            for v in env.vars {
                if v.enabled && v.secret && !v.key.trim().is_empty() {
                    if let Ok(Some(val)) = secrets::get(&secret_account(&env.id, &v.id)) {
                        secret_vals.push(val.clone());
                        vars.insert(v.key.trim().to_string(), val);
                    }
                }
            }
            if !vars.is_empty() {
                req.url = resolve_text(&req.url, &vars);
                for h in &mut req.headers {
                    h.key = resolve_text(&h.key, &vars);
                    h.value = resolve_text(&h.value, &vars);
                }
                match &mut req.auth {
                    ApiAuth::Bearer { token } => *token = resolve_text(token, &vars),
                    ApiAuth::Basic { username, password } => {
                        *username = resolve_text(username, &vars);
                        *password = resolve_text(password, &vars);
                    }
                    ApiAuth::Apikey { key, value, .. } => {
                        *key = resolve_text(key, &vars);
                        *value = resolve_text(value, &vars);
                    }
                    ApiAuth::None => {}
                }
                match &mut req.body {
                    ApiBody::Raw { text, .. } => *text = resolve_text(text, &vars),
                    ApiBody::Urlencoded { items } => {
                        for item in items {
                            item.key = resolve_text(&item.key, &vars);
                            item.value = resolve_text(&item.value, &vars);
                        }
                    }
                    ApiBody::Formdata { items } => {
                        for item in items {
                            item.key = resolve_text(&item.key, &vars);
                            if item.kind == "text" {
                                item.value = resolve_text(&item.value, &vars);
                            }
                        }
                    }
                    ApiBody::None => {}
                }
            }
            for (_, mut val) in vars {
                val.zeroize();
            }
        }
    }
    let res = send_inner(default_http, req).await;
    let out = match res {
        Ok(r) => Ok(r),
        Err(e) => {
            let mut msg = e.to_string();
            for s in &secret_vals {
                if !s.is_empty() {
                    msg = msg.replace(s, "[REDACTED]");
                }
            }
            Err(Error::msg(msg))
        }
    };
    for s in &mut secret_vals {
        s.zeroize();
    }
    out
}

async fn send_inner(default_http: &Client, req: ApiRequest) -> Result<ApiResponse> {
    let method = Method::from_bytes(req.method.trim().to_ascii_uppercase().as_bytes())
        .map_err(|_| Error::msg(format!("invalid method: {}", req.method)))?;
    let mut url = normalize_url(&req.url)?;

    if let ApiAuth::Apikey { ref key, ref value, ref add_to } = req.auth {
        if add_to == "query" && !key.is_empty() {
            url.query_pairs_mut().append_pair(key, value);
        }
    }

    let mut headers = HeaderMap::new();
    for h in req.headers.iter().filter(|h| h.enabled && !h.key.trim().is_empty()) {
        let name = HeaderName::from_bytes(h.key.trim().as_bytes())
            .map_err(|e| Error::msg(format!("invalid header '{}': {e}", h.key)))?;
        let val = HeaderValue::from_str(&h.value)
            .map_err(|e| Error::msg(format!("invalid header value for '{}': {e}", h.key)))?;
        headers.append(name, val);
    }

    match &req.auth {
        ApiAuth::Bearer { token } if !token.is_empty() => {
            if let Ok(val) = HeaderValue::from_str(&format!("Bearer {token}")) {
                headers.entry(reqwest::header::AUTHORIZATION).or_insert(val);
            }
        }
        ApiAuth::Basic { username, password } => {
            let encoded = STANDARD.encode(format!("{username}:{password}"));
            if let Ok(val) = HeaderValue::from_str(&format!("Basic {encoded}")) {
                headers.entry(reqwest::header::AUTHORIZATION).or_insert(val);
            }
        }
        ApiAuth::Apikey { key, value, add_to } if add_to == "header" && !key.trim().is_empty() => {
            let name = HeaderName::from_bytes(key.trim().as_bytes())
                .map_err(|e| Error::msg(format!("invalid auth header '{key}': {e}")))?;
            let val = HeaderValue::from_str(value)
                .map_err(|e| Error::msg(format!("invalid auth header value: {e}")))?;
            headers.entry(name).or_insert(val);
        }
        _ => {}
    }

    let body_bytes: Option<Vec<u8>> = match &req.body {
        ApiBody::None => None,
        ApiBody::Raw { format, text } => {
            let ct = match format.as_str() {
                "json" => "application/json",
                "xml" => "application/xml",
                "html" => "text/html",
                _ => "text/plain",
            };
            headers.entry(CONTENT_TYPE).or_insert(HeaderValue::from_static(ct));
            Some(text.as_bytes().to_vec())
        }
        ApiBody::Urlencoded { items } => {
            let mut dummy = Url::parse("http://x").unwrap();
            {
                let mut q = dummy.query_pairs_mut();
                for item in items.iter().filter(|i| i.enabled && !i.key.is_empty()) {
                    q.append_pair(&item.key, &item.value);
                }
            }
            headers
                .entry(CONTENT_TYPE)
                .or_insert(HeaderValue::from_static("application/x-www-form-urlencoded"));
            Some(dummy.query().unwrap_or("").as_bytes().to_vec())
        }
        ApiBody::Formdata { items } => {
            let (ct, bytes) = build_multipart(items)?;
            headers.insert(CONTENT_TYPE, HeaderValue::from_str(&ct).map_err(|e| Error::msg(e.to_string()))?);
            Some(bytes)
        }
    };

    let custom_client;
    let client = if req.insecure {
        custom_client = Client::builder()
            .danger_accept_invalid_certs(true)
            .connect_timeout(Duration::from_secs(15))
            .build()?;
        &custom_client
    } else {
        default_http
    };

    let started = Instant::now();
    let mut builder = client.request(method, url).headers(headers).timeout(TIMEOUT);
    if let Some(b) = body_bytes {
        builder = builder.body(b);
    }

    let mut res = builder.send().await.map_err(|e| Error::msg(format!("request failed: {e}")))?;
    let status = res.status().as_u16();
    let status_text = res.status().canonical_reason().unwrap_or("").to_string();
    let final_url = res.url().to_string();
    let content_type = res
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let resp_headers: Vec<(String, String)> = res
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect();

    let mut buf = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| Error::msg(format!("read failed: {e}")))? {
        if buf.len() + chunk.len() > MAX_RESP_BYTES {
            let take = MAX_RESP_BYTES - buf.len();
            buf.extend_from_slice(&chunk[..take]);
            break;
        }
        buf.extend_from_slice(&chunk);
    }
    let duration_ms = started.elapsed().as_millis() as u64;
    let size_bytes = buf.len();

    let is_image = content_type.to_ascii_lowercase().starts_with("image/");
    let (body, is_base64) = if is_image {
        (STANDARD.encode(&buf), true)
    } else {
        match String::from_utf8(buf) {
            Ok(s) if !s.contains('\0') => (s, false),
            Ok(s) => (STANDARD.encode(s.as_bytes()), true),
            Err(e) => (STANDARD.encode(e.as_bytes()), true),
        }
    };

    Ok(ApiResponse {
        status,
        status_text,
        headers: resp_headers,
        body,
        is_base64,
        content_type,
        duration_ms,
        size_bytes,
        final_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[tokio::test]
    async fn sends_and_stores_requests() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut s in server.incoming().flatten() {
                let mut buf = [0; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("POST /echo") {
                    r#"{"ok":true}"#
                } else {
                    "hello"
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });

        let dir = std::env::temp_dir().join(format!("zcode-api-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let client = Client::new();
        let req = ApiRequest {
            id: "1".into(),
            name: "Echo".into(),
            method: "POST".into(),
            url: format!("http://{addr}/echo?k=1"),
            params: vec![],
            headers: vec![KvItem { id: "h1".into(), key: "X-Test".into(), value: "1".into(), enabled: true, secret: false, has_value: true }],
            auth: ApiAuth::Bearer { token: "tok".into() },
            body: ApiBody::Raw { format: "json".into(), text: r#"{"a":1}"#.into() },
            insecure: false,
        };
        let res = send(&client, &dir, None, req.clone()).await.unwrap();
        assert_eq!(res.status, 200);
        assert_eq!(res.body, r#"{"ok":true}"#);

        let store = ApiStoreData {
            collections: vec![ApiCollection { id: "c1".into(), name: "Default".into(), requests: vec![req] }],
            environments: vec![ApiEnv {
                id: "e1".into(),
                name: "Dev".into(),
                vars: vec![KvItem { id: "v1".into(), key: "SECRET_KEY".into(), value: "super-secret".into(), enabled: true, secret: true, has_value: true }],
            }],
            active_env_id: Some("e1".into()),
            history: vec![],
        };
        save(&dir, &store).unwrap();
        let raw = std::fs::read_to_string(dir.join(API_FILE)).unwrap();
        assert!(!raw.contains("super-secret"));
        let loaded = load(&dir).unwrap();
        assert_eq!(loaded.collections.len(), 1);
        assert!(loaded.environments[0].vars[0].value.is_empty());
        assert!(loaded.environments[0].vars[0].has_value);
        assert_eq!(reveal_secret("e1", "v1").unwrap(), "super-secret");
        assert!(std::fs::read_to_string(dir.join(".gitignore")).unwrap().contains(".zcode/api.json"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
