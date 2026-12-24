//! Bicara ke provider: fetch daftar model (`GET /models`) dan streaming chat (SSE) termasuk tool-call.
//!
//! Konvensi base URL:
//! - openai    : base sudah termasuk `/v1`, contoh `http://localhost:20128/v1`
//! - anthropic : base tanpa `/v1`, contoh `https://api.anthropic.com`

use crate::error::{Error, Result};
use crate::tools::ToolDef;
use crate::types::Kind;
use futures_util::StreamExt;
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Notify;

#[derive(Clone, Debug)]
pub struct ModelInfo {
    pub id: String,
    pub context_window: Option<u32>,
}

/// Satu potongan isi pesan. Bentuk JSON-nya sama dengan yang disimpan di kolom `messages.parts`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Part {
    Text { text: String },
    /// Penalaran model. Hanya disimpan untuk ditampilkan; tidak pernah dikirim balik ke model.
    Thinking { text: String },
    ToolCall { id: String, name: String, args: Value },
    ToolResult {
        id: String,
        content: String,
        #[serde(default)]
        is_error: bool,
        /// Lama eksekusi tool dalam milidetik.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    /// Ringkasan hasil kompaksi; menggantikan pesan sebelumnya saat dikirim ke model. `keep_from` = nomor urut pesan
    /// pertama yang tetap dikirim utuh di sampingnya (percakapan terbaru).
    Summary {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_from: Option<i64>,
    },
    /// File yang di-tag user dengan `@path`; isinya ikut dikirim ke model, UI hanya menampilkan namanya.
    File {
        path: String,
        content: String,
        /// Ditempel/diseret dari luar (bukan file project), jadi isinya tidak bisa dibaca ulang dari disk.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pasted: bool,
    },
    /// Gambar yang ditempel; `data` = base64.
    Image { name: String, media_type: String, data: String },
}

/// role: "user" | "assistant" | "tool"
#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub role: String,
    pub parts: Vec<Part>,
}

impl ChatMessage {
    pub fn text(role: &str, text: &str) -> Self {
        Self { role: role.into(), parts: vec![Part::Text { text: text.into() }] }
    }
    pub fn joined_text(&self) -> String {
        let mut pieces: Vec<String> = Vec::new();
        for p in &self.parts {
            match p {
                Part::Text { text } => pieces.push(text.clone()),
                Part::Summary { text, keep_from } => pieces.push(format!(
                    "[Summary of the earlier conversation; the context was compacted{}]\n\n{text}",
                    if keep_from.is_some() { "; the most recent messages follow unchanged" } else { "" }
                )),
                Part::File { path, content, .. } => pieces.push(format!("<file path=\"{path}\">\n{content}\n</file>")),
                Part::Image { name, .. } => pieces.push(format!("[image: {name}]")),
                _ => {}
            }
        }
        pieces.join("\n\n")
    }
}

/// Batas token output per respons (Anthropic mewajibkan nilainya). Cukup besar untuk menulis file panjang sekali jalan.
const MAX_OUTPUT_TOKENS: u32 = 32_000;
const HEADERS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
const IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Delta(String),
    Reasoning(String),
    Usage { input: u32, output: u32 },
    /// Satu tool call sudah lengkap (sebelum stream selesai), supaya pekerjaan yang aman bisa langsung dimulai.
    Call(ToolCall),
}

#[derive(Debug, Default)]
pub struct StreamResult {
    pub calls: Vec<ToolCall>,
    pub cancelled: bool,
    /// Respons berhenti karena batas token output, jadi isinya (termasuk tool call) bisa terpotong.
    pub truncated: bool,
}

fn auth(kind: Kind, req: RequestBuilder, key: &str) -> RequestBuilder {
    match kind {
        Kind::OpenAi => {
            if key.is_empty() {
                req
            } else {
                req.bearer_auth(key)
            }
        }
        Kind::Anthropic => req.header("x-api-key", key).header("anthropic-version", "2023-06-01"),
    }
}

async fn check(resp: reqwest::Response, key: &str) -> Result<reqwest::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
    let body = resp.text().await.unwrap_or_default();
    let mut message: String = body.chars().take(500).collect();
    if !key.is_empty() {
        message = message.replace(key, "[REDACTED]");
    }
    Err(Error::Api { status: status.as_u16(), message, retry_after })
}

// ---------- models ----------

pub async fn fetch_models(client: &Client, kind: Kind, base: &str, key: &str) -> Result<Vec<ModelInfo>> {
    let base = base.trim_end_matches('/');
    let url = match kind {
        Kind::OpenAi => format!("{base}/models"),
        Kind::Anthropic => format!("{base}/v1/models?limit=1000"),
    };
    let resp = check(auth(kind, client.get(url), key).send().await?, key).await?;
    let v: Value = resp.json().await?;
    Ok(parse_models(&v))
}

pub fn parse_models(v: &Value) -> Vec<ModelInfo> {
    let arr = v
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| v.get("models").and_then(Value::as_array))
        .or_else(|| v.as_array());
    let Some(arr) = arr else { return vec![] };
    let mut out: Vec<ModelInfo> = arr
        .iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(Value::as_str)?.to_string();
            // Tiap gateway beda nama field untuk context window.
            let window = ["context_length", "context_window", "max_input_tokens", "max_model_len", "input_token_limit"]
                .iter()
                .find_map(|k| m.get(*k).and_then(Value::as_u64))
                .filter(|w| *w > 0)
                .map(|w| w.min(u32::MAX as u64) as u32);
            Some(ModelInfo { id, context_window: window })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

// ---------- SSE parsing ----------

#[derive(Default)]
struct Partial {
    index: u64,
    id: String,
    name: String,
    args: String,
}

/// Parser SSE per-provider. Menyimpan state kecil antar event, termasuk tool-call yang dirakit bertahap.
pub struct SseParser {
    kind: Kind,
    anthropic_input: u32,
    partials: Vec<Partial>,
    think: ThinkTags,
    truncated: bool,
    /// index tool call yang sudah dilaporkan lewat `Event::Call`
    emitted: Vec<u64>,
}

/// Sebagian server (mis. model Qwen) menaruh penalaran di dalam `content` sebagai `<think>…</think>`.
/// Hanya dikenali di awal jawaban, supaya tag yang sekadar dibahas di tengah teks tidak ikut terpotong.
#[derive(Debug, Default)]
struct ThinkTags {
    state: ThinkState,
    buf: String,
}

#[derive(Debug, Default, PartialEq)]
enum ThinkState {
    #[default]
    Start,
    Inside,
    Outside,
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

impl ThinkTags {
    fn push(&mut self, text: &str, out: &mut Vec<Event>) {
        if self.state == ThinkState::Outside {
            out.push(Event::Delta(text.to_string()));
            return;
        }
        self.buf.push_str(text);
        if self.state == ThinkState::Start {
            let head = self.buf.trim_start();
            if let Some(rest) = head.strip_prefix(OPEN) {
                self.buf = rest.to_string();
                self.state = ThinkState::Inside;
            } else if OPEN.starts_with(head) {
                return; // tag mungkin masih terpotong antar chunk
            } else {
                self.state = ThinkState::Outside;
                out.push(Event::Delta(std::mem::take(&mut self.buf)));
                return;
            }
        }
        if let Some(end) = self.buf.find(CLOSE) {
            if end > 0 {
                out.push(Event::Reasoning(self.buf[..end].to_string()));
            }
            let rest = self.buf[end + CLOSE.len()..].trim_start().to_string();
            self.buf.clear();
            self.state = ThinkState::Outside;
            if !rest.is_empty() {
                out.push(Event::Delta(rest));
            }
            return;
        }
        // Tahan ekor yang bisa jadi awal `</think>`.
        let keep = (1..CLOSE.len()).rev().find(|&n| self.buf.ends_with(&CLOSE[..n])).unwrap_or(0);
        if self.buf.len() > keep {
            let tail = self.buf.split_off(self.buf.len() - keep);
            out.push(Event::Reasoning(std::mem::replace(&mut self.buf, tail)));
        }
    }

    /// Sisa yang tertahan saat stream selesai.
    fn flush(&mut self, out: &mut Vec<Event>) {
        let rest = std::mem::take(&mut self.buf);
        if !rest.is_empty() {
            out.push(if self.state == ThinkState::Inside { Event::Reasoning(rest) } else { Event::Delta(rest) });
        }
    }
}

impl SseParser {
    pub fn new(kind: Kind) -> Self {
        Self { kind, anthropic_input: 0, partials: vec![], think: ThinkTags::default(), truncated: false, emitted: vec![] }
    }

    fn slot(&mut self, index: u64) -> &mut Partial {
        if let Some(i) = self.partials.iter().position(|p| p.index == index) {
            return &mut self.partials[i];
        }
        self.partials.push(Partial { index, ..Default::default() });
        self.partials.last_mut().unwrap()
    }

    /// `data` = isi baris `data: ...`. Mengembalikan event; Err kalau provider kirim error.
    pub fn feed(&mut self, data: &str) -> Result<Vec<Event>> {
        let Ok(v) = serde_json::from_str::<Value>(data) else { return Ok(vec![]) };
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let m = err
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| err.to_string());
            return Err(Error::msg(m));
        }
        let mut out = vec![];
        match self.kind {
            Kind::OpenAi => {
                // Nama field penalaran berbeda antar server: `reasoning_content` atau `reasoning`.
                let reasoning = ["reasoning_content", "reasoning"]
                    .iter()
                    .find_map(|k| v.pointer(&format!("/choices/0/delta/{k}")).and_then(Value::as_str));
                if let Some(t) = reasoning.filter(|t| !t.is_empty()) {
                    out.push(Event::Reasoning(t.to_string()));
                }
                match v.pointer("/choices/0/finish_reason").and_then(Value::as_str) {
                    Some("length") => self.truncated = true,
                    Some(_) => self.emit_before(u64::MAX, &mut out),
                    None => {}
                }
                if let Some(t) = v.pointer("/choices/0/delta/content").and_then(Value::as_str) {
                    if !t.is_empty() {
                        self.think.push(t, &mut out);
                    }
                }
                if let Some(tcs) = v.pointer("/choices/0/delta/tool_calls").and_then(Value::as_array) {
                    for (pos, tc) in tcs.iter().enumerate() {
                        let index = tc.get("index").and_then(Value::as_u64).unwrap_or(pos as u64);
                        self.emit_before(index, &mut out); // index baru dimulai: yang sebelumnya sudah lengkap
                        let slot = self.slot(index);
                        if let Some(id) = tc.get("id").and_then(Value::as_str) {
                            if slot.id.is_empty() {
                                slot.id = id.to_string();
                            }
                        }
                        // Sebagian gateway mengulang nama di tiap chunk; ambil sekali saja.
                        if let Some(n) = tc.pointer("/function/name").and_then(Value::as_str) {
                            if slot.name.is_empty() {
                                slot.name = n.to_string();
                            }
                        }
                        if let Some(a) = tc.pointer("/function/arguments").and_then(Value::as_str) {
                            slot.args.push_str(a);
                        }
                    }
                }
                if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
                    let i = u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let o = u.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    // token reasoning tidak dikirim balik ke model, jadi bukan bagian dari context berikutnya
                    let o = o.saturating_sub(u.pointer("/completion_tokens_details/reasoning_tokens").and_then(Value::as_u64).unwrap_or(0) as u32);
                    if i > 0 || o > 0 {
                        out.push(Event::Usage { input: i, output: o });
                    }
                }
            }
            Kind::Anthropic => match v.get("type").and_then(Value::as_str) {
                Some("message_start") => {
                    let u = v.pointer("/message/usage");
                    let g = |k: &str| u.and_then(|u| u.get(k)).and_then(Value::as_u64).unwrap_or(0) as u32;
                    self.anthropic_input =
                        g("input_tokens") + g("cache_read_input_tokens") + g("cache_creation_input_tokens");
                }
                Some("content_block_start") => {
                    if v.pointer("/content_block/type").and_then(Value::as_str) == Some("tool_use") {
                        let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                        let id = v.pointer("/content_block/id").and_then(Value::as_str).unwrap_or("").to_string();
                        let name = v.pointer("/content_block/name").and_then(Value::as_str).unwrap_or("").to_string();
                        let slot = self.slot(index);
                        slot.id = id;
                        slot.name = name;
                    }
                }
                Some("content_block_delta") => {
                    if let Some(t) = v.pointer("/delta/text").and_then(Value::as_str) {
                        out.push(Event::Delta(t.to_string()));
                    } else if let Some(t) = v.pointer("/delta/thinking").and_then(Value::as_str) {
                        out.push(Event::Reasoning(t.to_string()));
                    } else if let Some(j) = v.pointer("/delta/partial_json").and_then(Value::as_str) {
                        let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                        self.slot(index).args.push_str(j);
                    }
                }
                Some("content_block_stop") => {
                    let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                    self.emit_before(index + 1, &mut out);
                }
                Some("message_delta") => {
                    self.truncated |= v.pointer("/delta/stop_reason").and_then(Value::as_str) == Some("max_tokens");
                    let o = v.pointer("/usage/output_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    out.push(Event::Usage { input: self.anthropic_input, output: o });
                }
                _ => {}
            },
        }
        Ok(out)
    }

    /// Teks yang masih tertahan (lihat `ThinkTags`); panggil setelah stream selesai.
    pub fn flush(&mut self) -> Vec<Event> {
        let mut out = vec![];
        self.think.flush(&mut out);
        out
    }

    /// Tool-call utuh setelah stream selesai. Argumen yang bukan JSON valid dikirim apa adanya
    /// sebagai string, supaya tool bisa membalas error yang jelas ke model.
    pub fn finish(&mut self) -> Vec<ToolCall> {
        let mut ps = std::mem::take(&mut self.partials);
        ps.sort_by_key(|p| p.index);
        ps.into_iter()
            .filter(|p| !p.name.is_empty())
            .enumerate()
            .map(|(n, p)| Self::call(n, p))
            .collect()
    }

    fn call(n: usize, p: Partial) -> ToolCall {
        ToolCall {
            id: if p.id.is_empty() { format!("call_{n}") } else { p.id },
            name: p.name,
            args: if p.args.trim().is_empty() { json!({}) } else { serde_json::from_str(&p.args).unwrap_or(Value::String(p.args)) },
        }
    }

    /// Laporkan tool call yang indexnya di bawah `upto` dan belum dilaporkan (`u64::MAX` = semuanya).
    pub fn emit_before(&mut self, upto: u64, out: &mut Vec<Event>) {
        let mut named: Vec<&Partial> = self.partials.iter().filter(|p| !p.name.is_empty()).collect();
        named.sort_by_key(|p| p.index);
        let fresh: Vec<(usize, u64)> = named.iter().enumerate().filter(|(_, p)| p.index < upto && !self.emitted.contains(&p.index)).map(|(n, p)| (n, p.index)).collect();
        for (n, index) in fresh {
            let p = self.partials.iter().find(|p| p.index == index).expect("slot");
            out.push(Event::Call(Self::call(n, Partial { index, id: p.id.clone(), name: p.name.clone(), args: p.args.clone() })));
            self.emitted.push(index);
        }
    }
}

// ---------- request building ----------

fn args_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn openai_images(parts: &[Part]) -> Vec<Value> {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Image { media_type, data, .. } => Some(json!({
                "type": "image_url", "image_url": {"url": format!("data:{media_type};base64,{data}")}
            })),
            _ => None,
        })
        .collect()
}

fn anthropic_images(parts: &[Part]) -> Vec<Value> {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Image { media_type, data, .. } => Some(json!({
                "type": "image", "source": {"type": "base64", "media_type": media_type, "data": data}
            })),
            _ => None,
        })
        .collect()
}

pub fn openai_messages(system: &str, messages: &[ChatMessage]) -> Vec<Value> {
    let mut out = Vec::with_capacity(messages.len() + 1);
    if !system.is_empty() {
        out.push(json!({"role": "system", "content": system}));
    }
    for m in messages {
        match m.role.as_str() {
            "tool" => {
                for p in &m.parts {
                    if let Part::ToolResult { id, content, .. } = p {
                        out.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
                    }
                }
                // Pesan "tool" hanya boleh teks, jadi gambarnya menyusul sebagai pesan user.
                let images = openai_images(&m.parts);
                if !images.is_empty() {
                    let text = vec![json!({"type": "text", "text": "Images returned by the tools above:"})];
                    let content = [text, images].concat();
                    out.push(json!({"role": "user", "content": content}));
                }
            }
            "assistant" => {
                let calls: Vec<Value> = m
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::ToolCall { id, name, args } => Some(json!({
                            "id": id, "type": "function",
                            "function": {"name": name, "arguments": args_string(args)}
                        })),
                        _ => None,
                    })
                    .collect();
                let text = m.joined_text();
                let mut msg = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }});
                if !calls.is_empty() {
                    msg["tool_calls"] = json!(calls);
                }
                out.push(msg);
            }
            role => {
                let images = openai_images(&m.parts);
                // Tanpa gambar, `content` tetap string biasa (sebagian gateway hanya menerima itu).
                let content = if images.is_empty() {
                    json!(m.joined_text())
                } else {
                    let text = vec![json!({"type": "text", "text": m.joined_text()})];
                    Value::Array([text, images].concat())
                };
                out.push(json!({"role": role, "content": content}));
            }
        }
    }
    out
}

pub fn anthropic_messages(messages: &[ChatMessage]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| match m.role.as_str() {
            "tool" => json!({
                "role": "user",
                "content": m.parts.iter().filter_map(|p| match p {
                    Part::ToolResult { id, content, is_error, .. } =>
                        Some(json!({"type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error})),
                    _ => None,
                }).chain(anthropic_images(&m.parts)).collect::<Vec<_>>()
            }),
            "assistant" => json!({
                "role": "assistant",
                "content": m.parts.iter().filter_map(|p| match p {
                    Part::Text { text } if !text.is_empty() => Some(json!({"type": "text", "text": text})),
                    Part::ToolCall { id, name, args } => Some(json!({
                        "type": "tool_use", "id": id, "name": name,
                        "input": if args.is_object() { args.clone() } else { json!({}) }
                    })),
                    _ => None,
                }).collect::<Vec<_>>()
            }),
            role => {
                let images = anthropic_images(&m.parts);
                if images.is_empty() {
                    json!({"role": role, "content": m.joined_text()})
                } else {
                    let text = vec![json!({"type": "text", "text": m.joined_text()})];
                    let content = [images, text].concat();
                    json!({"role": role, "content": content})
                }
            }
        })
        .collect()
}

fn tools_json(kind: Kind, tools: &[ToolDef]) -> Vec<Value> {
    tools
        .iter()
        .map(|t| match kind {
            Kind::OpenAi => json!({
                "type": "function",
                "function": {"name": t.name, "description": t.description, "parameters": t.schema}
            }),
            Kind::Anthropic => json!({"name": t.name, "description": t.description, "input_schema": t.schema}),
        })
        .collect()
}

/// Titik cache untuk Anthropic: tool terakhir, system prompt, dan ujung percakapan. Awalan yang sama dipakai ulang
/// di tiap langkah tool, jadi request berikutnya jauh lebih cepat dan murah.
fn cache_breakpoints(body: &mut Value) {
    let mark = json!({"type": "ephemeral"});
    if let Some(t) = body["tools"].as_array_mut().and_then(|t| t.last_mut()) {
        t["cache_control"] = mark.clone();
    }
    if let Some(s) = body["system"].as_str().filter(|s| !s.is_empty()).map(str::to_string) {
        body["system"] = json!([{"type": "text", "text": s, "cache_control": mark}]);
    }
    if let Some(last) = body["messages"].as_array_mut().and_then(|m| m.last_mut()) {
        if let Some(s) = last["content"].as_str().map(str::to_string) {
            last["content"] = json!([{"type": "text", "text": s}]);
        }
        if let Some(block) = last["content"].as_array_mut().and_then(|c| c.last_mut()) {
            block["cache_control"] = mark;
        }
    }
}

/// Streaming chat. Berhenti normal (`cancelled = true`) kalau `cancel` di-notify.
#[allow(clippy::too_many_arguments)]
pub async fn stream_chat(
    client: &Client,
    kind: Kind,
    base: &str,
    key: &str,
    model: &str,
    system: &str,
    messages: &[ChatMessage],
    tools: &[ToolDef],
    cancel: &Notify,
    on: &mut (dyn FnMut(Event) + Send),
) -> Result<StreamResult> {
    let base = base.trim_end_matches('/');
    let (url, mut body) = match kind {
        Kind::OpenAi => (
            format!("{base}/chat/completions"),
            json!({
                "model": model,
                "stream": true,
                "stream_options": {"include_usage": true},
                "messages": openai_messages(system, messages),
            }),
        ),
        Kind::Anthropic => (
            format!("{base}/v1/messages"),
            json!({
                "model": model,
                "max_tokens": MAX_OUTPUT_TOKENS,
                "stream": true,
                "system": system,
                "messages": anthropic_messages(messages),
            }),
        ),
    };
    if !tools.is_empty() {
        body["tools"] = json!(tools_json(kind, tools));
    }

    if kind == Kind::Anthropic {
        cache_breakpoints(&mut body);
    }

    let send = auth(kind, client.post(url), key).json(&body).send();
    let resp = tokio::select! {
        r = tokio::time::timeout(HEADERS_TIMEOUT, send) => check(r.map_err(|_| Error::msg("stream stalled: no response from the server"))??, key).await?,
        _ = cancel.notified() => return Ok(StreamResult { cancelled: true, ..Default::default() }),
    };

    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    let mut parser = SseParser::new(kind);
    'outer: loop {
        let chunk = tokio::select! {
            // provider yang berhenti mengirim data jangan sampai membuat giliran menggantung selamanya
            c = tokio::time::timeout(IDLE_TIMEOUT, stream.next()) => c.map_err(|_| Error::msg("stream stalled: no data received for 300 s"))?,
            _ = cancel.notified() => return Ok(StreamResult { cancelled: true, ..Default::default() }),
        };
        let Some(chunk) = chunk else { break };
        buf.extend_from_slice(&chunk?);
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:") else { continue };
            let data = data.trim();
            if data == "[DONE]" {
                break 'outer;
            }
            for ev in parser.feed(data)? {
                on(ev);
            }
        }
    }
    for ev in parser.flush() {
        on(ev);
    }
    let mut rest = vec![];
    if !parser.truncated {
        parser.emit_before(u64::MAX, &mut rest);
    }
    rest.into_iter().for_each(&mut *on);
    Ok(StreamResult { truncated: parser.truncated, calls: parser.finish(), cancelled: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_cache_breakpoints_for_anthropic() {
        let mut b = json!({"system": "sys", "tools": [{"name": "a"}, {"name": "b"}],
            "messages": [{"role": "user", "content": "hi"}, {"role": "user", "content": "yo"}]});
        cache_breakpoints(&mut b);
        assert!(b["tools"][0].get("cache_control").is_none() && b["tools"][1]["cache_control"]["type"] == "ephemeral");
        assert_eq!(b["system"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(b["messages"][1]["content"][0]["text"], "yo");
        assert_eq!(b["messages"][1]["content"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(b["messages"][0]["content"], "hi");
    }

    #[test]
    fn reports_each_tool_call_as_soon_as_it_is_complete() {
        let calls = |evs: Vec<Event>| evs.into_iter().filter_map(|e| if let Event::Call(c) = e { Some(c.name) } else { None }).collect::<Vec<_>>();
        let mut o = SseParser::new(Kind::OpenAi);
        let a = o.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read","arguments":"{\"path\":\"x\"}"}}]}}]}"#).unwrap();
        assert!(calls(a).is_empty(), "belum ada yang lengkap");
        let b = o.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":1,"id":"b","function":{"name":"grep","arguments":"{}"}}]}}]}"#).unwrap();
        assert_eq!(calls(b), ["read"]);
        let c = o.feed(r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#).unwrap();
        assert_eq!(calls(c), ["grep"]);
        assert_eq!(o.finish().len(), 2);

        let mut a = SseParser::new(Kind::Anthropic);
        a.feed(r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t","name":"glob"}}"#).unwrap();
        a.feed(r#"{"type":"content_block_delta","index":1,"delta":{"partial_json":"{}"}}"#).unwrap();
        assert_eq!(calls(a.feed(r#"{"type":"content_block_stop","index":1}"#).unwrap()), ["glob"]);
        let mut rest = vec![];
        a.emit_before(u64::MAX, &mut rest);
        assert!(rest.is_empty(), "tidak dilaporkan dua kali");
    }

    #[test]
    fn detects_output_limit_cut() {
        let mut o = SseParser::new(Kind::OpenAi);
        o.feed(r#"{"choices":[{"delta":{"content":"a"},"finish_reason":"length"}]}"#).unwrap();
        let mut a = SseParser::new(Kind::Anthropic);
        a.feed(r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":9}}"#).unwrap();
        let mut ok = SseParser::new(Kind::Anthropic);
        ok.feed(r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":9}}"#).unwrap();
        assert!(o.truncated && a.truncated && !ok.truncated);
    }

    #[test]
    fn parses_openai_models_with_and_without_window() {
        let v = json!({"data":[{"id":"b","context_length":200000},{"id":"a"},{"id":"a"}]});
        let m = parse_models(&v);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].id, "a");
        assert_eq!(m[0].context_window, None);
        assert_eq!(m[1].context_window, Some(200000));
    }

    #[test]
    fn openai_stream() {
        let mut p = SseParser::new(Kind::OpenAi);
        let e = p.feed(r#"{"choices":[{"delta":{"content":"hai"}}]}"#).unwrap();
        assert_eq!(e, vec![Event::Delta("hai".into())]);
        let e = p.feed(r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3}}"#).unwrap();
        assert_eq!(e, vec![Event::Usage { input: 10, output: 3 }]);
        assert!(p.feed(r#"{"error":{"message":"boom"}}"#).is_err());
        assert!(p.feed(r#"{"choices":[],"error":null}"#).is_ok());
    }

    #[test]
    fn reasoning_fields_and_think_tags_are_separated() {
        let chunk = |k: &str, t: &str| json!({"choices":[{"delta":{k: t}}]}).to_string();
        let mut p = SseParser::new(Kind::OpenAi);
        assert_eq!(p.feed(&chunk("reasoning_content", "a")).unwrap(), vec![Event::Reasoning("a".into())]);
        assert_eq!(p.feed(&chunk("reasoning", "b")).unwrap(), vec![Event::Reasoning("b".into())]);

        let run = |parts: &[&str]| {
            let mut p = SseParser::new(Kind::OpenAi);
            let mut evs: Vec<Event> = parts.iter().flat_map(|t| p.feed(&chunk("content", t)).unwrap()).collect();
            evs.extend(p.flush());
            let mut got = (String::new(), String::new());
            for e in evs {
                match e {
                    Event::Reasoning(t) => got.0.push_str(&t),
                    Event::Delta(t) => got.1.push_str(&t),
                    _ => {}
                }
            }
            got
        };
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(run(&["<thi", "nk>pikir", " dulu</th", "ink>\n\nja", "wab"]), s("pikir dulu", "jawab"));
        assert_eq!(run(&["<", "p>halo <think>x</think>"]), s("", "<p>halo <think>x</think>"));
        assert_eq!(run(&["<think>belum selesai </"]), s("belum selesai </", ""));
    }

    #[test]
    fn openai_tool_calls_assembled_across_chunks() {
        let mut p = SseParser::new(Kind::OpenAi);
        p.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read","arguments":""}}]}}]}"#).unwrap();
        p.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":"}}]}}]}"#).unwrap();
        p.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"a.rs\"}"}},{"index":1,"id":"c2","function":{"name":"glob","arguments":"{\"pattern\":\"*\"}"}}]}}]}"#).unwrap();
        let calls = p.finish();
        assert_eq!(calls.len(), 2);
        assert_eq!((calls[0].id.as_str(), calls[0].name.as_str(), &calls[0].args), ("c1", "read", &json!({"path": "a.rs"})));
        assert_eq!(calls[1].name, "glob");
    }

    #[test]
    fn bad_tool_args_survive_as_string() {
        let mut p = SseParser::new(Kind::OpenAi);
        p.feed(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"x","function":{"name":"read","arguments":"{oops"}}]}}]}"#).unwrap();
        assert_eq!(p.finish()[0].args, Value::String("{oops".into()));
    }

    #[test]
    fn anthropic_stream_with_tool_use() {
        let mut p = SseParser::new(Kind::Anthropic);
        p.feed(r#"{"type":"message_start","message":{"usage":{"input_tokens":7,"cache_read_input_tokens":3}}}"#).unwrap();
        let e = p.feed(r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x"}}"#).unwrap();
        assert_eq!(e, vec![Event::Delta("x".into())]);
        p.feed(r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"tu1","name":"grep"}}"#).unwrap();
        p.feed(r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"pattern\":"}}"#).unwrap();
        p.feed(r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"fn\"}"}}"#).unwrap();
        let e = p.feed(r#"{"type":"message_delta","usage":{"output_tokens":5}}"#).unwrap();
        assert_eq!(e, vec![Event::Usage { input: 10, output: 5 }]);
        let calls = p.finish();
        assert_eq!(calls, vec![ToolCall { id: "tu1".into(), name: "grep".into(), args: json!({"pattern": "fn"}) }]);
    }

    fn convo() -> Vec<ChatMessage> {
        vec![
            ChatMessage::text("user", "cari"),
            ChatMessage {
                role: "assistant".into(),
                parts: vec![
                    Part::Text { text: "oke".into() },
                    Part::ToolCall { id: "c1".into(), name: "grep".into(), args: json!({"pattern": "x"}) },
                ],
            },
            ChatMessage { role: "tool".into(), parts: vec![Part::ToolResult { id: "c1".into(), content: "a:1".into(), is_error: false, duration_ms: None }] },
        ]
    }

    #[test]
    fn openai_message_shapes() {
        let m = openai_messages("sys", &convo());
        assert_eq!(m[0]["role"], "system");
        assert_eq!(m[2]["tool_calls"][0]["function"]["arguments"], "{\"pattern\":\"x\"}");
        assert_eq!(m[3], json!({"role": "tool", "tool_call_id": "c1", "content": "a:1"}));
    }

    #[test]
    fn anthropic_message_shapes() {
        let m = anthropic_messages(&convo());
        assert_eq!(m[1]["content"][1]["type"], "tool_use");
        assert_eq!(m[2]["role"], "user");
        assert_eq!(m[2]["content"][0]["tool_use_id"], "c1");
    }

    #[test]
    fn part_json_is_backward_compatible() {
        let p: Part = serde_json::from_str(r#"{"type":"text","text":"lama"}"#).unwrap();
        assert_eq!(p, Part::Text { text: "lama".into() });
        let r = serde_json::to_value(Part::ToolResult { id: "i".into(), content: "c".into(), is_error: true, duration_ms: None }).unwrap();
        assert_eq!(r, json!({"type": "tool_result", "id": "i", "content": "c", "isError": true}));
    }
}
