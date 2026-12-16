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

#[cfg(not(windows))]
async fn cdp(_: &Webview, _: &'static str, _: Value) -> Result<Value, String> {
    Err("browser tools are only available on Windows".into())
}

async fn eval(w: &Webview, expression: &str) -> Result<Value, String> {
    let r = cdp(w, "Runtime.evaluate", json!({"expression": expression, "returnByValue": true})).await?;
    Ok(r["result"]["value"].clone())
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
