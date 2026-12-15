//! Bicara ke provider: fetch daftar model (`GET /models`) dan streaming chat (SSE).
//!
//! Konvensi base URL:
//! - openai    : base sudah termasuk `/v1`, contoh `http://localhost:20128/v1`
//! - anthropic : base tanpa `/v1`, contoh `https://api.anthropic.com`

use crate::error::{Error, Result};
use crate::types::Kind;
use futures_util::StreamExt;
use reqwest::{Client, RequestBuilder};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::Notify;

#[derive(Clone, Debug)]
pub struct ModelInfo {
    pub id: String,
    pub context_window: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Delta(String),
    Usage { input: u32, output: u32 },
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

async fn check(resp: reqwest::Response) -> Result<reqwest::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().await.unwrap_or_default();
    let snippet: String = body.chars().take(500).collect();
    Err(Error::msg(format!("HTTP {status}: {snippet}")))
}

pub async fn fetch_models(client: &Client, kind: Kind, base: &str, key: &str) -> Result<Vec<ModelInfo>> {
    let base = base.trim_end_matches('/');
    let url = match kind {
        Kind::OpenAi => format!("{base}/models"),
        Kind::Anthropic => format!("{base}/v1/models?limit=1000"),
    };
    let resp = check(auth(kind, client.get(url), key).send().await?).await?;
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

/// Parser SSE per-provider. Menyimpan state kecil antar event.
pub struct SseParser {
    kind: Kind,
    anthropic_input: u32,
}

impl SseParser {
    pub fn new(kind: Kind) -> Self {
        Self { kind, anthropic_input: 0 }
    }

    /// `data` = isi baris `data: ...`. Mengembalikan event; Err kalau provider kirim error.
    pub fn feed(&mut self, data: &str) -> Result<Vec<Event>> {
        let Ok(v) = serde_json::from_str::<Value>(data) else { return Ok(vec![]) };
        if let Some(err) = v.get("error") {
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
                if let Some(t) = v.pointer("/choices/0/delta/content").and_then(Value::as_str) {
                    if !t.is_empty() {
                        out.push(Event::Delta(t.to_string()));
                    }
                }
                if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
                    let i = u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let o = u.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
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
                Some("content_block_delta") => {
                    if let Some(t) = v.pointer("/delta/text").and_then(Value::as_str) {
                        out.push(Event::Delta(t.to_string()));
                    }
                }
                Some("message_delta") => {
                    let o = v.pointer("/usage/output_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                    out.push(Event::Usage { input: self.anthropic_input, output: o });
                }
                _ => {}
            },
        }
        Ok(out)
    }
}

/// Streaming chat. Berhenti normal (Ok) kalau `cancel` di-notify.
pub async fn stream_chat(
    client: &Client,
    kind: Kind,
    base: &str,
    key: &str,
    model: &str,
    system: &str,
    messages: &[ChatMessage],
    cancel: &Notify,
    on: &mut (dyn FnMut(Event) + Send),
) -> Result<()> {
    let base = base.trim_end_matches('/');
    let (url, body) = match kind {
        Kind::OpenAi => {
            let mut msgs = Vec::with_capacity(messages.len() + 1);
            if !system.is_empty() {
                msgs.push(json!({"role": "system", "content": system}));
            }
            msgs.extend(messages.iter().map(|m| json!({"role": m.role, "content": m.content})));
            (
                format!("{base}/chat/completions"),
                json!({
                    "model": model,
                    "stream": true,
                    "stream_options": {"include_usage": true},
                    "messages": msgs,
                }),
            )
        }
        Kind::Anthropic => (
            format!("{base}/v1/messages"),
            json!({
                "model": model,
                "max_tokens": 8192,
                "stream": true,
                "system": system,
                "messages": messages,
            }),
        ),
    };

    let send = auth(kind, client.post(url), key).json(&body).send();
    let resp = tokio::select! {
        r = send => check(r?).await?,
        _ = cancel.notified() => return Ok(()),
    };

    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    let mut parser = SseParser::new(kind);
    loop {
        let chunk = tokio::select! {
            c = stream.next() => c,
            _ = cancel.notified() => return Ok(()),
        };
        let Some(chunk) = chunk else { return Ok(()) };
        buf.extend_from_slice(&chunk?);
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:") else { continue };
            let data = data.trim();
            if data == "[DONE]" {
                return Ok(());
            }
            for ev in parser.feed(data)? {
                on(ev);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    #[test]
    fn anthropic_stream() {
        let mut p = SseParser::new(Kind::Anthropic);
        p.feed(r#"{"type":"message_start","message":{"usage":{"input_tokens":7,"cache_read_input_tokens":3}}}"#).unwrap();
        let e = p.feed(r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"x"}}"#).unwrap();
        assert_eq!(e, vec![Event::Delta("x".into())]);
        let e = p.feed(r#"{"type":"message_delta","usage":{"output_tokens":5}}"#).unwrap();
        assert_eq!(e, vec![Event::Usage { input: 10, output: 5 }]);
    }
}
