//! Browser di panel kanan: satu WebView asli per tab (label `browser-<id>`); tiap sesi punya tab `agent-<sesi>`.
//! Juga jembatan `terminal_read`: isi terminal hanya ada di xterm milik UI.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{future::Future, pin::Pin, sync::Mutex, time::Duration};
use tauri::ipc::Channel;
use tauri::webview::{PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Url, Webview, WebviewUrl};
use zcode_core::browser::Output;
use zcode_core::provider::Part;

const OFFSCREEN: LogicalPosition<f64> = LogicalPosition::new(-20000.0, 0.0);

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    /// `agent` = model baru membuka halaman, UI perlu menampilkannya.
    Page { id: String, url: String, agent: bool },
    /// Minta isi terminal; dijawab lewat `terminal_reply`.
    Terminal { request: u32, session: String, terminal: Option<u64>, lines: u64 },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Op {
    /// `rect` = [x, y, lebar, tinggi]; kosong = sembunyikan.
    Place { url: String, rect: Option<[f64; 4]> },
    Go { url: String },
    Back,
    Forward,
    Reload,
    Close,
}

#[derive(Default)]
pub struct State {
    events: Mutex<Option<Channel<Event>>>,
    /// Tab yang sedang terlihat di panel.
    shown: Mutex<HashSet<String>>,
    replies: Mutex<HashMap<u32, tokio::sync::oneshot::Sender<String>>>,
    requests: AtomicU32,
    creating: tokio::sync::Mutex<()>,
}

fn agent_tab(session: &str) -> String {
    format!("agent-{session}")
}

fn label(id: &str) -> String {
    format!("browser-{id}")
}

fn parse(app: &AppHandle, url: &str) -> Result<Url, String> {
    let u = Url::parse(url).map_err(|_| "invalid URL".to_string())?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err("only http(s) URLs can be opened".into());
    }
    if is_app(app, &u) {
        return Err("the app's own page cannot be opened".into());
    }
    Ok(u)
}

/// Halaman aplikasi sendiri punya akses ke perintah backend, jadi tidak boleh dimuat di sini.
fn is_app(app: &AppHandle, u: &Url) -> bool {
    u.host_str() == Some("tauri.localhost")
        || (cfg!(debug_assertions) && app.config().build.dev_url.as_ref().is_some_and(|d| d.origin() == u.origin()))
}

fn send(app: &AppHandle, event: Event) {
    if let Some(ch) = &*app.state::<State>().events.lock().expect("events mutex") {
        let _ = ch.send(event);
    }
}

/// WebView untuk tab `id`; dibuat (tersembunyi) kalau belum ada. `true` = baru dibuat.
async fn ensure(app: &AppHandle, id: &str, url: &str) -> Result<(Webview, bool), String> {
    let state = app.state::<State>();
    let _guard = state.creating.lock().await;
    if let Some(w) = app.get_webview(&label(id)) {
        return Ok((w, false));
    }
    let url = parse(app, url)?;
    let (nav, load, tab) = (app.clone(), app.clone(), id.to_string());
    let builder = WebviewBuilder::new(label(id), WebviewUrl::External(url))
        .on_navigation(move |u| !is_app(&nav, u))
        .on_page_load(move |_, p| {
            if p.event() == PageLoadEvent::Finished {
                send(&load, Event::Page { id: tab.clone(), url: p.url().to_string(), agent: false });
            }
        });
    let window = app.get_window("main").ok_or("main window is gone")?;
    let w = window.add_child(builder, OFFSCREEN, LogicalSize::new(1024.0, 768.0)).map_err(|e| e.to_string())?;
    w.hide().map_err(|e| e.to_string())?;
    Ok((w, true))
}

#[tauri::command]
pub async fn browser_subscribe(app: AppHandle, on: Channel<Event>) {
    // UI dimuat ulang: WebView lama tidak lagi punya tab.
    for (name, w) in app.webviews() {
        if name.starts_with("browser-") {
            let _ = w.close();
        }
    }
    let state = app.state::<State>();
    state.shown.lock().expect("shown mutex").clear();
    *state.events.lock().expect("events mutex") = Some(on);
}

#[tauri::command]
pub fn terminal_reply(state: tauri::State<'_, State>, request: u32, text: String) {
    if let Some(tx) = state.replies.lock().expect("replies mutex").remove(&request) {
        let _ = tx.send(text);
    }
}

#[tauri::command]
pub async fn browser(app: AppHandle, id: String, op: Op) -> Result<(), String> {
    let state = app.state::<State>();
    let e = |e: tauri::Error| e.to_string();
    let existing = app.get_webview(&label(&id));
    match op {
        Op::Place { url, rect: Some([x, y, width, height]) } => {
            state.shown.lock().expect("shown mutex").insert(id.clone());
            let (w, _) = ensure(&app, &id, &url).await?;
            w.set_size(LogicalSize::new(width, height)).map_err(e)?;
            w.set_position(LogicalPosition::new(x, y)).map_err(e)?;
            w.show().map_err(e)?;
        }
        Op::Place { rect: None, .. } => {
            state.shown.lock().expect("shown mutex").remove(&id);
            if let Some(w) = existing {
                w.hide().map_err(e)?;
            }
        }
        Op::Go { url } => {
            let (w, created) = ensure(&app, &id, &url).await?;
            if !created {
                w.navigate(parse(&app, &url)?).map_err(e)?;
            }
        }
        Op::Close => {
            state.shown.lock().expect("shown mutex").remove(&id);
            if let Some(w) = existing {
                w.close().map_err(e)?;
            }
        }
        Op::Back | Op::Forward | Op::Reload => {
            if let Some(w) = existing {
                let js = match op {
                    Op::Back => "history.back()",
                    Op::Forward => "history.forward()",
                    _ => "location.reload()",
                };
                w.eval(js).map_err(e)?;
            }
        }
    }
    Ok(())
}

/// Panggil Chrome DevTools Protocol milik WebView2: input dan screenshot yang asli, tanpa menyuntik JS.
#[cfg(windows)]
async fn cdp(w: &Webview, method: &'static str, params: Value) -> Result<Value, String> {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler as Handler;
    use windows_core::HSTRING;

    let (tx, rx) = tokio::sync::oneshot::channel();
    w.with_webview(move |pw| {
        let handler = Handler::create(Box::new(move |status, json| {
            let _ = tx.send(status.map(|_| json).map_err(|e| e.to_string()));
            Ok(())
        }));
        // Kalau gagal, handler (beserta tx) ikut terbuang dan penerima mendapat error.
        unsafe {
            if let Ok(core) = pw.controller().CoreWebView2() {
                let _ = core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params.to_string()), &handler);
            }
        }
    })
    .map_err(|e| e.to_string())?;
    let out = tokio::time::timeout(Duration::from_secs(20), rx)
        .await
        .map_err(|_| format!("browser did not answer ({method}); is the window minimized?"))?
        .map_err(|_| format!("browser call failed ({method})"))??;
    serde_json::from_str(&out).map_err(|e| e.to_string())
}

/// Linux: tirukan sebagian CDP lewat JS + snapshot WebKitGTK (tidak ada CDP asli).
#[cfg(target_os = "linux")]
async fn cdp(w: &Webview, method: &str, params: Value) -> Result<Value, String> {
    use base64::Engine;
    match method {
        "Runtime.evaluate" => {
            let expression = params["expression"].as_str().unwrap_or("null");
            Ok(json!({"result": {"value": linux::run_js(w, expression).await?}}))
        }
        "Page.captureScreenshot" => {
            let (png, _w, _h) = linux::screenshot(w).await?;
            Ok(json!({"data": base64::engine::general_purpose::STANDARD.encode(&png)}))
        }
        "Input.dispatchMouseEvent" => {
            let x = params["x"].as_f64().unwrap_or(0.0);
            let y = params["y"].as_f64().unwrap_or(0.0);
            match params["type"].as_str().unwrap_or("") {
                "mouseWheel" => {
                    let dy = params["deltaY"].as_f64().unwrap_or(0.0);
                    linux::scroll(w, dy).await?;
                }
                "mousePressed" => linux::click(w, x, y).await?,
                "mouseMoved" | "mouseReleased" => {}
                _ => {}
            }
            Ok(json!({}))
        }
        "Input.insertText" => {
            let text = params["text"].as_str().unwrap_or("");
            linux::type_text(w, text, false).await?;
            Ok(json!({}))
        }
        _ => Err(format!("unsupported browser method on Linux: {method}")),
    }
}

/// OS lain (bukan Windows/Linux): belum ada jalur browser.
#[cfg(not(any(windows, target_os = "linux")))]
async fn cdp(_: &Webview, _: &'static str, _: Value) -> Result<Value, String> {
    Err("browser tools are only available on Windows".into())
}

/// Jalur Linux: WebKitGTK tidak punya CDP, jadi operasi dilakukan lewat JS + snapshot asli.
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};

    /// `run_javascript` callback-based; jembatan ke async lewat oneshot.
    /// Script dijalankan lewat `eval` sebagai string lalu di-`JSON.stringify`, jadi
    /// objek/array kembali sebagai JSON valid.
    pub(super) async fn run_js(w: &Webview, script: &str) -> Result<Value, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let lit = serde_json::to_string(script).map_err(|e| e.to_string())?;
        let wrapped = format!("JSON.stringify((0,eval)({lit}))");
        w.with_webview(move |pw| {
            let inner = pw.inner();
            #[allow(deprecated)]
            inner.run_javascript(&wrapped, None::<&webkit2gtk::gio::Cancellable>, move |res| {
                let out = res
                    .map_err(|e| e.to_string())
                    .and_then(|r| {
                        r.js_value()
                            .ok_or_else(|| "javascript returned no value".to_string())
                    })
                    .and_then(|v| to_json(&v));
                let _ = tx.send(out);
            });
        })
        .map_err(|e| e.to_string())?;
        tokio::time::timeout(Duration::from_secs(20), rx)
            .await
            .map_err(|_| "browser did not answer; is the window minimized?".to_string())?
            .map_err(|_| "browser call failed".to_string())?
    }

    /// Nilai JSC -> JSON: hasil script sudah berupa string JSON.
    fn to_json(v: &javascriptcore::Value) -> Result<Value, String> {
        use javascriptcore::ValueExt;
        if v.is_null() || v.is_undefined() {
            return Ok(Value::Null);
        }
        let text = v.to_str().to_string();
        if text.is_empty() || text == "undefined" {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// Snapshot area terlihat -> PNG mentah (cairo Surface -> PNG).
    pub(super) async fn screenshot(w: &Webview) -> Result<(Vec<u8>, i32, i32), String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        w.with_webview(move |pw| {
            let inner = pw.inner();
            inner.snapshot(
                SnapshotRegion::Visible,
                SnapshotOptions::NONE,
                None::<&webkit2gtk::gio::Cancellable>,
                move |res| {
                    let out = res
                        .map_err(|e| e.to_string())
                        .and_then(|surface| {
                            let (w, h) = {
                                let img = surface
                                    .map_to_image(None)
                                    .map_err(|e| e.to_string())?;
                                (img.width(), img.height())
                            };
                            let mut buf = Vec::new();
                            surface
                                .write_to_png(&mut buf)
                                .map_err(|e| e.to_string())?;
                            Ok((buf, w, h))
                        });
                    let _ = tx.send(out);
                },
            );
        })
        .map_err(|e| e.to_string())?;
        tokio::time::timeout(Duration::from_secs(20), rx)
            .await
            .map_err(|_| "browser did not answer; is the window minimized?".to_string())?
            .map_err(|_| "browser call failed".to_string())?
    }

    /// Klik tanpa event OS: cari elemen di titik, lalu kirim MouseEvent sintetis.
    pub(super) async fn click(w: &Webview, x: f64, y: f64) -> Result<(), String> {
        let script = format!(
            r#"(() => {{
              const el = document.elementFromPoint({x}, {y});
              if (!el) return {{ error: 'no element at point' }};
              for (const type of ['mouseover','mouseenter','mousemove','mousedown','mouseup','click']) {{
                el.dispatchEvent(new MouseEvent(type, {{bubbles:true, cancelable:true, view:window, clientX:{x}, clientY:{y}, button:0}}));
              }}
              return {{ ok: true }};
            }})()"#
        );
        let out = run_js(w, &script).await?;
        match out["error"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(()),
        }
    }

    /// Ketik tanpa event OS: fokuskan input yang aktif (atau input pertama yang terlihat),
    /// sisipkan teks, lalu submit bila diminta.
    pub(super) async fn type_text(w: &Webview, text: &str, submit: bool) -> Result<(), String> {
        let payload = serde_json::to_string(text).map_err(|e| e.to_string())?;
        let script = format!(
            r#"(() => {{
              const text = {payload};
              let el = document.activeElement;
              const editable = (e) => e && (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA' || e.isContentEditable);
              if (!editable(el)) {{
                // Event sintetis tidak memberi fokus OS; ambil input pertama yang terlihat.
                el = Array.from(document.querySelectorAll('input, textarea, [contenteditable]')).find(e => {{
                  const r = e.getBoundingClientRect();
                  return r.width > 0 && r.height > 0 && r.top < innerHeight && r.bottom > 0;
                }}) || null;
              }}
              if (!el) return {{ error: 'no focused element' }};
              el.focus();
              if (typeof el.setRangeText === 'function') {{
                const s = el.selectionStart ?? el.value.length, e = el.selectionEnd ?? s;
                el.setRangeText(text, s, e, 'end');
              }} else if (el.isContentEditable) {{
                el.textContent += text;
              }} else {{
                el.value += text;
              }}
              el.dispatchEvent(new InputEvent('input', {{bubbles:true, composed:true, inputType:'insertText', data:text}}));
              el.dispatchEvent(new Event('change', {{bubbles:true}}));
              if ({submit}) {{
                const form = el.form || el.closest('form');
                if (form) {{ form.requestSubmit(); }}
                else {{ el.dispatchEvent(new KeyboardEvent('keydown', {{bubbles:true, key:'Enter', code:'Enter', keyCode:13, which:13}})); }}
              }}
              return {{ ok: true }};
            }})()"#
        );
        let out = run_js(w, &script).await?;
        match out["error"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(()),
        }
    }

    /// Scroll window; kontainer yang di-hover tidak bisa di-scroll (tidak ada event wheel).
    pub(super) async fn scroll(w: &Webview, pixels: f64) -> Result<(), String> {
        let script = format!("(() => {{ window.scrollBy(0, {pixels}); return {{ ok: true }}; }})()");
        run_js(w, &script).await?;
        Ok(())
    }

    /// Ukuran viewport & URL untuk teks keterangan screenshot.
    pub(super) async fn metrics(w: &Webview) -> Result<(f64, f64, String), String> {
        let v = run_js(w, "[scrollX, scrollY, innerWidth, innerHeight, devicePixelRatio, location.href]").await?;
        let n = |i: usize| v.get(i).and_then(|x| x.as_f64()).unwrap_or(1.0);
        Ok((n(2), n(3), v.get(5).and_then(|x| x.as_str()).unwrap_or("").to_string()))
    }
}

#[cfg(windows)]
async fn eval(w: &Webview, expression: &str) -> Result<Value, String> {
    let r = cdp(w, "Runtime.evaluate", json!({"expression": expression, "returnByValue": true})).await?;
    Ok(r["result"]["value"].clone())
}

#[cfg(target_os = "linux")]
async fn eval(w: &Webview, expression: &str) -> Result<Value, String> {
    linux::run_js(w, expression).await
}

async fn loaded(w: &Webview) {
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if eval(w, "document.readyState").await.is_ok_and(|v| v == "complete") {
            break;
        }
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
}

#[cfg(windows)]
async fn act(w: &Webview, name: &str, args: &Value) -> Output {
    let num = |k: &str| args[k].as_f64().ok_or_else(|| format!("{k} must be a number"));
    let mouse = |kind: &str, x: f64, y: f64| json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1});
    match name {
        "browser_screenshot" => {
            let v = eval(w, "[scrollX, scrollY, innerWidth, innerHeight, devicePixelRatio, location.href]").await?;
            let n = |i: usize| v[i].as_f64().unwrap_or(1.0);
            // skala 1/dpr: piksel gambar = koordinat yang dipakai browser_click
            let clip = json!({"x": n(0), "y": n(1), "width": n(2), "height": n(3), "scale": 1.0 / n(4)});
            let shot = cdp(w, "Page.captureScreenshot", json!({"format": "jpeg", "quality": 80, "clip": clip})).await?;
            let data = shot["data"].as_str().ok_or("screenshot failed")?.to_string();
            let text = format!("Screenshot of {} ({}x{}), shown below.", v[5].as_str().unwrap_or(""), n(2), n(3));
            Ok((text, Some(Part::Image { name: "screenshot.jpg".into(), media_type: "image/jpeg".into(), data })))
        }
        "browser_click" => {
            let (x, y) = (num("x")?, num("y")?);
            for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
                cdp(w, "Input.dispatchMouseEvent", mouse(kind, x, y)).await?;
            }
            loaded(w).await;
            Ok((format!("Clicked at {x},{y}."), None))
        }
        "browser_type" => {
            let text = args["text"].as_str().ok_or("text must be a string")?;
            cdp(w, "Input.insertText", json!({"text": text})).await?;
            if args["submit"] == true {
                for kind in ["keyDown", "keyUp"] {
                    let key = json!({"type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": "\r"});
                    cdp(w, "Input.dispatchKeyEvent", key).await?;
                }
                loaded(w).await;
            }
            Ok(("Typed.".into(), None))
        }
        "browser_scroll" => {
            let pixels = num("pixels")?;
            let wheel = json!({"type": "mouseWheel", "x": 10, "y": 10, "deltaX": 0, "deltaY": pixels});
            cdp(w, "Input.dispatchMouseEvent", wheel).await?;
            tokio::time::sleep(Duration::from_millis(300)).await;
            Ok((format!("Scrolled {pixels} px."), None))
        }
        _ => Err(format!("unknown browser tool: {name}")),
    }
}

/// Linux: tanpa CDP asli, jadi klik/ketik/scroll disintesis lewat JS.
#[cfg(target_os = "linux")]
async fn act(w: &Webview, name: &str, args: &Value) -> Output {
    let num = |k: &str| args[k].as_f64().ok_or_else(|| format!("{k} must be a number"));
    match name {
        "browser_screenshot" => {
            let (width, height, url) = linux::metrics(w).await?;
            let shot = cdp(w, "Page.captureScreenshot", json!({})).await?;
            let data = shot["data"].as_str().ok_or("screenshot failed")?.to_string();
            let text = format!("Screenshot of {url} ({width}x{height}), shown below.");
            Ok((text, Some(Part::Image { name: "screenshot.png".into(), media_type: "image/png".into(), data })))
        }
        "browser_click" => {
            let (x, y) = (num("x")?, num("y")?);
            linux::click(w, x, y).await?;
            loaded(w).await;
            Ok((format!("Clicked at {x},{y}."), None))
        }
        "browser_type" => {
            let text = args["text"].as_str().ok_or("text must be a string")?;
            linux::type_text(w, text, args["submit"] == true).await?;
            if args["submit"] == true {
                loaded(w).await;
            }
            Ok(("Typed.".into(), None))
        }
        "browser_scroll" => {
            let pixels = num("pixels")?;
            linux::scroll(w, pixels).await?;
            tokio::time::sleep(Duration::from_millis(300)).await;
            Ok((format!("Scrolled {pixels} px."), None))
        }
        _ => Err(format!("unknown browser tool: {name}")),
    }
}

/// Sisi model: tiap sesi bekerja di tab Agent-nya sendiri.
pub struct Agent(pub AppHandle);

impl Agent {
    async fn call(&self, session: &str, name: &str, args: &Value) -> Output {
        if name == "terminal_read" {
            return self.terminal(session, args).await;
        }
        let app = &self.0;
        let id = agent_tab(session);
        let shown = || app.state::<State>().shown.lock().expect("shown mutex").contains(&id);
        let w = if name == "browser_open" {
            let url = args["url"].as_str().ok_or("url must be a string")?;
            let (w, created) = ensure(app, &id, url).await?;
            if !created {
                w.navigate(parse(app, url)?).map_err(|e| e.to_string())?;
            }
            send(app, Event::Page { id: id.clone(), url: url.to_string(), agent: true });
            w
        } else {
            app.get_webview(&label(&id)).ok_or("no page is open; call browser_open first")?
        };
        // Panel tertutup: WebView tetap harus hidup untuk bisa difoto, jadi taruh di luar layar.
        if !shown() {
            let _ = w.set_position(OFFSCREEN);
            let _ = w.show();
        }
        let out = if name == "browser_open" {
            loaded(&w).await;
            Ok((format!("Opened {}. Use browser_screenshot to look at it.", self.url_now(session)), None))
        } else {
            act(&w, name, args).await
        };
        if !shown() {
            let _ = w.hide();
        }
        out
    }

    async fn terminal(&self, session: &str, args: &Value) -> Output {
        let state = self.0.state::<State>();
        let request = state.requests.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = tokio::sync::oneshot::channel();
        state.replies.lock().expect("replies mutex").insert(request, tx);
        let lines = args["lines"].as_u64().unwrap_or(100).clamp(1, 500);
        send(&self.0, Event::Terminal { request, session: session.into(), terminal: args["terminal"].as_u64(), lines });
        let text = tokio::time::timeout(Duration::from_secs(5), rx).await;
        state.replies.lock().expect("replies mutex").remove(&request);
        match text {
            Ok(Ok(text)) => Ok((text, None)),
            _ => Err("the app did not answer".into()),
        }
    }

    fn url_now(&self, session: &str) -> String {
        let w = self.0.get_webview(&label(&agent_tab(session)));
        w.and_then(|w| w.url().ok()).map(String::from).unwrap_or_default()
    }
}

impl zcode_core::browser::Browser for Agent {
    fn url(&self, session: &str) -> String {
        self.url_now(session)
    }
    fn run<'a>(&'a self, session: &'a str, name: &'a str, args: &'a Value) -> Pin<Box<dyn Future<Output = Output> + Send + 'a>> {
        Box::pin(self.call(session, name, args))
    }
}
