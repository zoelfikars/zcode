//! Request ke model dengan coba-ulang otomatis untuk gangguan sementara (rate limit, server sibuk,
//! koneksi putus), dan pengenalan error "context penuh".

use crate::chat::TurnEvent;
use crate::error::{Error, Result};
use crate::provider::{self, ChatMessage, Event, StreamResult, ToolCall};
use crate::tools::ToolDef;
use crate::types::Kind;
use crate::Core;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::Notify;

const MAX_RETRIES: u32 = 10;
/// Jeda antar percobaan berlipat dua dari jeda dasar sampai batas ini.
const MAX_GAP: Duration = Duration::from_secs(10);
/// Batas permintaan tunggu dari server (`retry-after`), supaya header yang aneh tidak menahan giliran berjam-jam.
const MAX_ASKED: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    /// Layak dicoba lagi; boleh membawa waktu tunggu yang diminta server.
    Transient(Option<Duration>),
    /// Request melebihi context model.
    Overflow,
    Fatal,
}

pub(crate) fn classify(e: &Error) -> Failure {
    let text = e.to_string().to_lowercase();
    let overflow = [
        "context_length_exceeded", "maximum context length", "context length exceeded", "prompt is too long",
        "exceeds the context window", "context window exceeded", "input is too long", "too many tokens in",
    ];
    if overflow.iter().any(|m| text.contains(m)) {
        return Failure::Overflow;
    }
    match e {
        Error::Api { status, retry_after, .. } => match status {
            408 | 425 | 429 | 500 | 502 | 503 | 504 | 520..=524 | 529 => {
                Failure::Transient(retry_after.map(Duration::from_secs))
            }
            _ => Failure::Fatal,
        },
        Error::Http(h) if h.is_connect() || h.is_timeout() || h.is_request() || h.is_body() || h.is_decode() => {
            Failure::Transient(None)
        }
        // error yang dikirim di dalam stream (mis. lewat router)
        Error::Msg(_) if ["rate limit", "overloaded", "temporarily unavailable", "stream stalled"].iter().any(|m| text.contains(m)) => {
            Failure::Transient(None)
        }
        _ => Failure::Fatal,
    }
}

pub(crate) struct Attempt {
    pub result: Result<StreamResult>,
    /// Teks yang sudah diterima (bisa terisi walau `result` error).
    pub answer: String,
    pub reasoning: String,
    pub usage: Option<(u32, u32)>,
}

pub(crate) struct Request<'a> {
    pub kind: Kind,
    pub base: &'a str,
    pub key: &'a str,
    pub model: &'a str,
    pub system: &'a str,
    pub messages: &'a [ChatMessage],
    pub tools: &'a [ToolDef],
}

impl Core {
    /// Jeda dasar coba-ulang (default 1 detik, lalu berlipat dua). Dipakai tes untuk mempercepat.
    pub fn set_retry_base_ms(&self, ms: u64) {
        self.retry_base_ms.store(ms, Ordering::Relaxed);
    }

    /// Stream satu respons. `live` = teruskan teks ke UI. Hanya dicoba ulang selama belum ada teks
    /// yang diterima, supaya jawaban tidak pernah dobel.
    pub(crate) async fn stream_retry(
        &self,
        req: &Request<'_>,
        cancel: &Notify,
        live: bool,
        emit: &mut (impl FnMut(TurnEvent) + Send),
    ) -> Attempt {
        self.stream_retry_with(req, cancel, live, emit, &mut |_| {}).await
    }

    /// Seperti `stream_retry`; `on_call` dipanggil begitu satu tool call lengkap, sebelum stream selesai.
    pub(crate) async fn stream_retry_with(
        &self,
        req: &Request<'_>,
        cancel: &Notify,
        live: bool,
        emit: &mut (impl FnMut(TurnEvent) + Send),
        on_call: &mut (dyn FnMut(&ToolCall) + Send),
    ) -> Attempt {
        let mut tries = 0;
        loop {
            let mut answer = String::new();
            let mut reasoning = String::new();
            let mut usage = None;
            let result = provider::stream_chat(
                &self.http, req.kind, req.base, req.key, req.model, req.system, req.messages, req.tools, cancel,
                &mut |ev| match ev {
                    Event::Delta(t) => {
                        answer.push_str(&t);
                        if live {
                            emit(TurnEvent::Delta { text: t });
                        }
                    }
                    Event::Reasoning(t) => {
                        reasoning.push_str(&t);
                        if live {
                            emit(TurnEvent::Reasoning { text: t });
                        }
                    }
                    Event::Call(c) => on_call(&c),
                    Event::Usage { input, output } => {
                        usage = Some((input, output));
                        if live {
                            emit(TurnEvent::Usage { input, output });
                        }
                    }
                },
            )
            .await;

            let wait = match &result {
                Err(e) if answer.is_empty() && reasoning.is_empty() && tries < MAX_RETRIES => match classify(e) {
                    Failure::Transient(asked) => {
                        let base = Duration::from_millis(self.retry_base_ms.load(Ordering::Relaxed));
                        let gap = (base * 2u32.pow(tries)).min(MAX_GAP);
                        Some((asked.map_or(gap, |a| a.max(gap)).min(MAX_ASKED), e.to_string()))
                    }
                    _ => None,
                },
                _ => None,
            };
            let Some((wait, reason)) = wait else { return Attempt { result, answer, reasoning, usage } };
            tries += 1;
            let short: String = reason.lines().next().unwrap_or("").chars().take(90).collect();
            emit(TurnEvent::Status {
                text: format!("{short} — retrying in {:.0}s ({tries}/{MAX_RETRIES})…", wait.as_secs_f32().ceil()),
            });
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = cancel.notified() => {
                    return Attempt { result: Ok(StreamResult { cancelled: true, ..Default::default() }), answer, reasoning, usage };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(status: u16, message: &str) -> Error {
        Error::Api { status, message: message.into(), retry_after: None }
    }

    #[test]
    fn classifies_errors() {
        assert_eq!(classify(&api(429, "slow down")), Failure::Transient(None));
        assert_eq!(classify(&api(503, "")), Failure::Transient(None));
        assert_eq!(classify(&api(401, "bad key")), Failure::Fatal);
        assert_eq!(classify(&api(400, "context_length_exceeded")), Failure::Overflow);
        assert_eq!(classify(&api(400, "prompt is too long: 210000 tokens")), Failure::Overflow);
        assert_eq!(classify(&Error::msg("Overloaded")), Failure::Transient(None));
        assert_eq!(classify(&Error::msg("boom")), Failure::Fatal);
    }
}
