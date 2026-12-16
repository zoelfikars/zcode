//! Tool yang dijalankan aplikasi (browser dan baca terminal panel); di sini hanya definisi dan aturan izin.

use crate::provider::Part;
use crate::tools::ToolDef;
use serde_json::{json, Value};
use std::{future::Future, pin::Pin};

/// Hasil teks plus gambar (screenshot) kalau ada.
pub type Output = Result<(String, Option<Part>), String>;

pub trait Browser: Send + Sync {
    /// URL halaman di tab Agent milik sesi; kosong kalau belum ada.
    fn url(&self, session: &str) -> String;
    fn run<'a>(&'a self, session: &'a str, name: &'a str, args: &'a Value) -> Pin<Box<dyn Future<Output = Output> + Send + 'a>>;
}

pub fn handles(name: &str) -> bool {
    name.starts_with("browser_") || name == "terminal_read"
}

/// Halaman di komputer sendiri boleh diakses tanpa izin.
pub fn is_local(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.host_str().is_some_and(|h| h == "localhost" || h == "127.0.0.1" || h == "[::1]" || h.ends_with(".localhost"))
    })
}

pub fn definitions() -> Vec<ToolDef> {
    let def = |name: &'static str, description: &'static str, properties: Value, required: &[&str]| ToolDef {
        name: name.into(),
        description: description.into(),
        schema: json!({"type": "object", "properties": properties, "required": required}),
    };
    vec![
        def("browser_open", "Open a URL in the app's built-in browser (the user sees it too). Start dev servers \
yourself only in the background; otherwise ask the user to run them.", json!({"url": {"type": "string"}}), &["url"]),
        def("browser_screenshot", "See the current browser page as an image. Pixel coordinates in it are the ones \
browser_click expects.", json!({}), &[]),
        def("browser_click", "Click at a position of the current browser page.",
            json!({"x": {"type": "number"}, "y": {"type": "number"}}), &["x", "y"]),
        def("browser_type", "Type text into the focused element of the browser page (click it first).",
            json!({"text": {"type": "string"}, "submit": {"type": "boolean", "description": "Press Enter afterwards"}}), &["text"]),
        def("browser_scroll", "Scroll the browser page vertically; positive scrolls down.",
            json!({"pixels": {"type": "number"}}), &["pixels"]),
        def("terminal_read", "Read the output of a terminal the user has open in this session's Terminal panel, e.g. \
errors from a dev server they started. Read-only.",
            json!({"terminal": {"type": "integer", "description": "Terminal number; default: the one in front"},
                   "lines": {"type": "integer", "description": "Last lines to return (default 100)"}}), &[]),
    ]
}
