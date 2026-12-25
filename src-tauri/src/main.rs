#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod browser;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::{Manager, State};
use tokio::sync::Notify;
use zcode_core::chat::{Decision, TurnEvent};
use zcode_core::gitview::{self, Change, Commit};
use zcode_core::mcp::McpStatus;
use zcode_core::rewind::RewindPreview;
use zcode_core::types::*;
use zcode_core::workspace::{self, Entry, TermEvent, Terminal};
use zcode_core::{Core, Error};

type Res<T> = Result<T, Error>;

struct AppState {
    core: Arc<Core>,
    /// Giliran yang sedang berjalan per sesi, untuk tombol Stop.
    running: Mutex<HashMap<String, Arc<Notify>>>,
    /// Terminal panel per sesi.
    terminals: Mutex<HashMap<String, Terminal>>,
}

// ---------- providers ----------

#[tauri::command]
fn list_providers(s: State<'_, AppState>) -> Res<Vec<Provider>> {
    s.core.list_providers()
}

#[tauri::command]
fn add_provider(s: State<'_, AppState>, name: String, kind: String, base_url: String, api_key: String) -> Res<Provider> {
    s.core.add_provider(&name, Kind::parse(&kind)?, &base_url, &api_key)
}

#[tauri::command]
fn delete_provider(s: State<'_, AppState>, id: String) -> Res<()> {
    s.core.delete_provider(&id)
}

#[tauri::command]
fn update_provider_key(s: State<'_, AppState>, id: String, api_key: String) -> Res<()> {
    s.core.update_provider_key(&id, &api_key)
}

#[tauri::command]
fn list_models(s: State<'_, AppState>, provider_id: String) -> Res<Vec<Model>> {
    s.core.list_models(&provider_id)
}

#[tauri::command]
async fn refresh_models(s: State<'_, AppState>, provider_id: String) -> Res<Vec<Model>> {
    let core = s.core.clone();
    core.refresh_models(&provider_id).await
}

#[tauri::command]
fn set_model_window(s: State<'_, AppState>, provider_id: String, model: String, window: u32) -> Res<()> {
    s.core.set_model_window(&provider_id, &model, window)
}

// ---------- sessions ----------

#[tauri::command]
fn list_sessions(s: State<'_, AppState>) -> Res<Vec<Session>> {
    s.core.list_sessions()
}

#[tauri::command]
fn create_session(
    s: State<'_, AppState>,
    kind: String,
    folder: Option<String>,
    provider_id: Option<String>,
    model: Option<String>,
) -> Res<Session> {
    s.core.create_session(&kind, folder.as_deref(), provider_id.as_deref(), model.as_deref())
}

#[tauri::command]
async fn set_session_folder(s: State<'_, AppState>, id: String, folder: String) -> Res<()> {
    let core = s.core.clone(); // folder SSH diuji lewat jaringan, jangan di thread UI
    blocking(move || core.set_session_folder(&id, &folder)).await
}

fn remote(host: &str) -> Res<zcode_core::ssh::Remote> {
    zcode_core::ssh::Remote::parse(&format!("ssh://{host}/")).ok_or_else(|| Error::msg("alamat SSH tidak valid"))
}

/// Login ke server; hasilnya folder awal (home) untuk memilih project.
#[tauri::command]
async fn ssh_connect(host: String, password: String, remember: bool) -> Res<String> {
    blocking(move || {
        let r = remote(&host)?;
        if !password.is_empty() {
            r.set_password(&password, remember)?;
        }
        match r.run("pwd -P", None) {
            Ok(home) => Ok(String::from_utf8_lossy(&home).trim().to_string()),
            Err(e) => {
                if !password.is_empty() {
                    r.forget_password()?; // jangan simpan password yang ternyata salah
                }
                Err(e)
            }
        }
    })
    .await
}

/// Nama folder di dalam `path` di server.
#[tauri::command]
async fn ssh_dirs(host: String, path: String) -> Res<Vec<String>> {
    blocking(move || {
        let zcode_core::ssh::Read::Dir(names) = remote(&host)?.read(&path, 0)? else { return Err(Error::msg("bukan folder")) };
        let mut dirs: Vec<String> = names.iter().filter_map(|n| n.strip_suffix('/')).map(str::to_string).collect();
        dirs.sort_by_key(|n| n.to_lowercase());
        Ok(dirs)
    })
    .await
}

#[tauri::command]
async fn ssh_needs_password(folder: String) -> Res<bool> {
    blocking(move || Ok(zcode_core::ssh::Remote::parse(&folder).is_some_and(|r| r.needs_password()))).await
}

#[tauri::command]
async fn ssh_disconnect(host: String) -> Res<()> {
    blocking(move || remote(&host)?.disconnect()).await
}

#[tauri::command]
async fn read_attachments(paths: Vec<String>) -> Res<Vec<zcode_core::paste::Pasted>> {
    blocking(move || zcode_core::paste::from_paths(&paths)).await
}

#[tauri::command]
async fn list_project_files(folder: String) -> Res<Vec<String>> {
    // Jalan di thread terpisah supaya UI tidak macet di project besar.
    tokio::task::spawn_blocking(move || zcode_core::tools::list_files(std::path::Path::new(&folder)))
        .await
        .map_err(|e| zcode_core::Error::Msg(e.to_string()))?
}

#[tauri::command]
fn list_tools() -> Vec<zcode_core::tools::ToolInfo> {
    zcode_core::tools::info()
}

#[tauri::command]
fn list_commands(folder: Option<String>) -> Vec<zcode_core::custom::CustomCommand> {
    let folder = folder.filter(|f| !f.trim().is_empty());
    zcode_core::custom::list(folder.as_deref().map(std::path::Path::new))
}

#[tauri::command]
fn create_command(
    folder: Option<String>,
    scope: String,
    name: String,
    description: String,
    body: String,
) -> Res<String> {
    let folder = folder.filter(|f| !f.trim().is_empty() && !f.starts_with("ssh://"));
    zcode_core::custom::create(folder.as_deref().map(std::path::Path::new), &scope, &name, &description, &body)
}

#[tauri::command]
fn mcp_list(s: State<'_, AppState>) -> Res<Vec<McpStatus>> {
    s.core.list_mcp()
}

#[tauri::command]
async fn mcp_add(
    s: State<'_, AppState>,
    name: String,
    transport: String,
    target: String,
    vars: Vec<(String, String)>,
) -> Res<McpStatus> {
    let core = s.core.clone();
    let id = core.add_mcp(&name, &transport, &target, &vars)?;
    core.connect_mcp(&id).await
}

#[tauri::command]
async fn mcp_connect(s: State<'_, AppState>, id: String) -> Res<McpStatus> {
    let core = s.core.clone();
    core.connect_mcp(&id).await
}

#[tauri::command]
fn mcp_set_enabled(s: State<'_, AppState>, id: String, enabled: bool) -> Res<()> {
    s.core.set_mcp_enabled(&id, enabled)
}

#[tauri::command]
fn mcp_remove(s: State<'_, AppState>, id: String) -> Res<()> {
    s.core.remove_mcp(&id)
}

#[tauri::command]
fn list_skills(folder: Option<String>) -> Vec<zcode_core::skills::Skill> {
    let folder = folder.filter(|f| !f.trim().is_empty());
    zcode_core::skills::list(folder.as_deref().map(std::path::Path::new))
}

#[tauri::command]
fn create_skill(folder: Option<String>, scope: String, name: String, description: String, body: String) -> Res<String> {
    let folder = folder.filter(|f| !f.trim().is_empty() && !f.starts_with("ssh://"));
    zcode_core::skills::create(folder.as_deref().map(std::path::Path::new), &scope, &name, &description, &body)
}

#[tauri::command]
async fn skills_find(repo: String) -> Res<zcode_core::skills::Found> {
    zcode_core::skills::find(&repo).await
}

#[tauri::command]
fn skills_install(folder: Option<String>, scope: String, id: String, paths: Vec<String>) -> Res<Vec<String>> {
    let folder = folder.filter(|f| !f.trim().is_empty() && !f.starts_with("ssh://"));
    zcode_core::skills::install(folder.as_deref().map(std::path::Path::new), &scope, &id, &paths)
}

#[tauri::command]
fn skills_discard(id: String) {
    zcode_core::skills::discard(&id);
}

#[tauri::command]
fn get_setting(s: State<'_, AppState>, key: String) -> Res<Option<String>> {
    s.core.get_setting(&key)
}

#[tauri::command]
fn set_setting(s: State<'_, AppState>, key: String, value: String) -> Res<()> {
    s.core.set_setting(&key, &value)
}

#[tauri::command]
fn rename_session(s: State<'_, AppState>, id: String, title: String) -> Res<()> {
    s.core.rename_session(&id, &title)
}

#[tauri::command]
fn delete_session(s: State<'_, AppState>, id: String) -> Res<()> {
    s.core.delete_session(&id)
}

#[tauri::command]
fn set_session_model(s: State<'_, AppState>, id: String, provider_id: String, model: String) -> Res<()> {
    s.core.set_session_model(&id, &provider_id, &model)
}

#[tauri::command]
fn get_messages(s: State<'_, AppState>, session_id: String) -> Res<Vec<Message>> {
    s.core.get_messages(&session_id)
}

#[tauri::command]
fn context_usage(s: State<'_, AppState>, session_id: String) -> Res<ContextUsage> {
    s.core.context_usage(&session_id)
}

// ---------- chat ----------

#[tauri::command]
async fn send_message(
    s: State<'_, AppState>,
    session_id: String,
    text: String,
    attachments: Vec<String>,
    pasted: Vec<zcode_core::paste::Pasted>,
    on_event: Channel<TurnEvent>,
) -> Res<()> {
    let cancel = begin(&s, &session_id)?;
    let (core, ch, id) = (s.core.clone(), on_event.clone(), session_id.clone());
    guarded(&s, &session_id, &on_event, async move {
        core.run_turn_with(&id, &text, &attachments, &pasted, &cancel, move |ev| sink(&ch, ev)).await
    })
    .await
}

#[tauri::command]
async fn suggest_next(s: State<'_, AppState>, session_id: String) -> Res<String> {
    s.core.clone().suggest_next(&session_id).await
}

#[tauri::command]
async fn compact_session(s: State<'_, AppState>, session_id: String, on_event: Channel<TurnEvent>) -> Res<()> {
    let cancel = begin(&s, &session_id)?;
    let (core, ch, id) = (s.core.clone(), on_event.clone(), session_id.clone());
    guarded(&s, &session_id, &on_event, async move { core.compact_session(&id, &cancel, move |ev| sink(&ch, ev)).await }).await
}

#[tauri::command]
fn respond_permission(s: State<'_, AppState>, request_id: String, decision: serde_json::Value) -> Res<()> {
    let d: Decision = serde_json::from_value(decision)?;
    s.core.respond_permission(&request_id, d);
    Ok(())
}

#[tauri::command]
fn reset_permissions(s: State<'_, AppState>, session_id: String) {
    s.core.reset_permissions(&session_id);
}

#[tauri::command]
fn set_session_permission(s: State<'_, AppState>, id: String, mode: String) -> Res<()> {
    s.core.set_session_permission(&id, &mode)
}

#[tauri::command]
async fn git_branch(folder: String) -> Res<Option<String>> {
    blocking(move || Ok(zcode_core::git::branch(std::path::Path::new(&folder)))).await
}

#[tauri::command]
fn steer_message(s: State<'_, AppState>, session_id: String, text: String) {
    s.core.steer(&session_id, &text);
}

#[tauri::command]
fn stop_generation(s: State<'_, AppState>, session_id: String) {
    s.core.clear_steers(&session_id);
    if let Some(n) = s.running.lock().expect("running mutex").get(&session_id) {
        n.notify_waiters(); // semua tool yang sedang menunggu (berjalan bersamaan)
        n.notify_one(); // dan yang belum sempat menunggu
    }
}

static LOG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Catatan di `zcode.log` (folder data aplikasi): aplikasi dibuka dari launcher, jadi stderr tidak terlihat.
fn log(msg: impl std::fmt::Display) {
    use std::io::Write;
    let Some(path) = LOG.get() else { return };
    // file yang membengkak dibuang saja; yang dicari hanya kejadian terbaru
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::remove_file(path);
    }
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{at} {msg}");
    }
}

/// Kirim event ke UI; error giliran ikut dicatat di log.
fn sink(ch: &Channel<TurnEvent>, ev: TurnEvent) {
    if let TurnEvent::Error { message } = &ev {
        log(format!("turn error: {message}"));
    }
    let _ = ch.send(ev);
}

/// Jalankan satu giliran di task sendiri: kalau task itu panic, UI mendapat pesan error (bukan menggantung
/// selamanya) dan sesi dilepas dari status sibuk.
async fn guarded(
    s: &AppState,
    session_id: &str,
    on_event: &Channel<TurnEvent>,
    turn: impl std::future::Future<Output = Res<()>> + Send + 'static,
) -> Res<()> {
    let res = tauri::async_runtime::spawn(turn).await;
    end(s, session_id);
    match res {
        Ok(r) => r,
        Err(e) => {
            log(format!("turn task failed: {e}"));
            let _ = on_event.send(TurnEvent::Error { message: format!("Internal error, the turn stopped: {e}. Details are in zcode.log in the app data folder.") });
            Ok(())
        }
    }
}

/// Tandai sesi sedang berjalan (satu giliran per sesi). Mengembalikan handle pembatalan.
fn begin(s: &AppState, session_id: &str) -> Res<Arc<Notify>> {
    let mut running = s.running.lock().expect("running mutex");
    if running.contains_key(session_id) {
        return Err(Error::msg("sesi ini masih bekerja"));
    }
    let cancel = Arc::new(Notify::new());
    running.insert(session_id.to_string(), cancel.clone());
    Ok(cancel)
}

fn end(s: &AppState, session_id: &str) {
    s.running.lock().expect("running mutex").remove(session_id);
}

// ---------- panel samping: file explorer & terminal ----------

#[tauri::command]
async fn list_dir(folder: String, path: String) -> Res<Vec<Entry>> {
    workspace::list_dir(std::path::Path::new(&folder), &path)
}

#[tauri::command]
async fn read_file(folder: String, path: String) -> Res<String> {
    blocking(move || zcode_core::workspace::read_file(folder.as_ref(), &path)).await
}

#[tauri::command]
async fn write_file(folder: String, path: String, content: String, expected: Option<String>) -> Res<()> {
    blocking(move || zcode_core::workspace::write_file(folder.as_ref(), &path, &content, expected.as_deref())).await
}

#[tauri::command]
async fn create_path(folder: String, path: String, dir: bool) -> Res<()> {
    blocking(move || zcode_core::workspace::create(folder.as_ref(), &path, dir)).await
}

#[tauri::command]
async fn rename_path(folder: String, from: String, to: String) -> Res<()> {
    blocking(move || zcode_core::workspace::rename(folder.as_ref(), &from, &to)).await
}

#[tauri::command]
async fn delete_path(folder: String, path: String) -> Res<()> {
    blocking(move || zcode_core::workspace::delete(folder.as_ref(), &path)).await
}

#[tauri::command]
async fn term_open(
    s: State<'_, AppState>,
    id: String,
    folder: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TermEvent>,
) -> Res<()> {
    let term = Terminal::spawn(std::path::Path::new(&folder), cols, rows, move |e| {
        let _ = on_event.send(e);
    })?;
    s.terminals.lock().expect("lock").insert(id, term);
    Ok(())
}

#[tauri::command]
async fn term_write(s: State<'_, AppState>, id: String, data: String) -> Res<()> {
    match s.terminals.lock().expect("lock").get(&id) {
        Some(t) => t.write(&data),
        None => Err(Error::Msg("terminal belum dibuka".into())),
    }
}

#[tauri::command]
fn term_resize(s: State<'_, AppState>, id: String, cols: u16, rows: u16) -> Res<()> {
    match s.terminals.lock().expect("lock").get(&id) {
        Some(t) => t.resize(cols, rows),
        None => Ok(()),
    }
}

#[tauri::command]
fn term_close(s: State<'_, AppState>, id: String) {
    s.terminals.lock().expect("lock").remove(&id); // Drop mematikan proses
}

// ---------- panel git (read-only) ----------

/// git dijalankan di thread terpisah supaya repo besar tidak membekukan UI.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Error::Msg(e.to_string()))?
}

#[tauri::command]
async fn git_status(folder: String) -> Res<Vec<Change>> {
    blocking(move || gitview::status(folder.as_ref())).await
}

#[tauri::command]
async fn git_diff(folder: String, path: String, old_path: Option<String>, untracked: bool, staged: bool) -> Res<String> {
    blocking(move || gitview::diff(folder.as_ref(), &path, old_path.as_deref(), untracked, staged)).await
}

#[tauri::command]
async fn git_info(folder: String) -> Res<gitview::Info> {
    blocking(move || gitview::info(folder.as_ref())).await
}

#[tauri::command]
async fn git_op(folder: String, op: gitview::Op) -> Res<()> {
    blocking(move || gitview::run(folder.as_ref(), op)).await
}

#[tauri::command]
async fn git_ssh_status(folder: String) -> Res<gitview::SshStatus> {
    blocking(move || gitview::ssh_status(folder.as_ref())).await
}

#[tauri::command]
async fn git_push_with_unlock(folder: String, key_path: String, passphrase: String, remember: bool) -> Res<()> {
    blocking(move || {
        gitview::push_with_unlock(
            folder.as_ref(),
            gitview::Unlock { key_path, passphrase, remember },
        )
    })
    .await
}

#[tauri::command]
async fn git_commit_message(s: State<'_, AppState>, id: String) -> Res<String> {
    s.core.clone().commit_message(&id).await
}

#[tauri::command]
async fn git_log(folder: String, limit: u32) -> Res<Vec<Commit>> {
    blocking(move || gitview::log(folder.as_ref(), limit)).await
}

#[tauri::command]
async fn git_show(folder: String, hash: String) -> Res<String> {
    blocking(move || gitview::show(folder.as_ref(), &hash)).await
}

// ---------- api tester ----------

#[tauri::command]
async fn api_load(folder: String) -> Res<zcode_core::apitester::ApiStoreData> {
    blocking(move || zcode_core::apitester::load(folder.as_ref())).await
}

#[tauri::command]
async fn api_save(folder: String, data: zcode_core::apitester::ApiStoreData) -> Res<()> {
    blocking(move || zcode_core::apitester::save(folder.as_ref(), &data)).await
}

#[tauri::command]
async fn api_reveal_secret(env_id: String, var_id: String) -> Res<String> {
    blocking(move || zcode_core::apitester::reveal_secret(&env_id, &var_id)).await
}

#[tauri::command]
async fn api_send(
    s: State<'_, AppState>,
    folder: String,
    env_id: Option<String>,
    request: zcode_core::apitester::ApiRequest,
) -> Res<zcode_core::apitester::ApiResponse> {
    let http = s.core.http_client();
    zcode_core::apitester::send(&http, folder.as_ref(), env_id.as_deref(), request).await
}

// ---------- edit pesan ----------

#[tauri::command]
fn clear_session(s: State<'_, AppState>, session_id: String) -> Res<()> {
    begin(&s, &session_id)?;
    let res = s.core.clear_session(&session_id);
    end(&s, &session_id);
    res
}

#[tauri::command]
fn rewind_preview(s: State<'_, AppState>, session_id: String, message_id: String) -> Res<RewindPreview> {
    s.core.rewind_preview(&session_id, &message_id)
}

#[tauri::command]
fn rewind(s: State<'_, AppState>, session_id: String, message_id: String, restore_files: bool) -> Res<()> {
    // Tidak boleh memotong riwayat selagi giliran berjalan.
    begin(&s, &session_id)?;
    let res = s.core.rewind(&session_id, &message_id, restore_files);
    end(&s, &session_id);
    res
}

/// Halaman di panel browser juga punya jembatan IPC; hanya UI utama yang boleh memakainya.
fn guard(inner: impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static) -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync {
    move |invoke| {
        if invoke.message.webview_ref().label() != "main" {
            invoke.resolver.reject("not allowed");
            return true;
        }
        inner(invoke)
    }
}

fn main() {
    zcode_core::init_tls();
    if let Some(code) = zcode_core::ssh::askpass() {
        std::process::exit(code);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            let _ = LOG.set(dir.join("zcode.log"));
            std::panic::set_hook(Box::new(|info| log(format!("panic: {info}\n{}", std::backtrace::Backtrace::force_capture()))));
            let core = Core::open(&dir.join("zcode.db")).map_err(|e| e.to_string())?;
            core.set_browser(Arc::new(browser::Agent(app.handle().clone())));
            app.manage(browser::State::default());
            app.manage(AppState { core: Arc::new(core), running: Mutex::new(HashMap::new()), terminals: Default::default() });
            Ok(())
        })
        .invoke_handler(guard(tauri::generate_handler![
            browser::browser,
            browser::browser_subscribe,
            browser::terminal_reply,
            list_providers,
            add_provider,
            delete_provider,
            update_provider_key,
            list_models,
            refresh_models,
            set_model_window,
            list_sessions,
            create_session,
            rename_session,
            delete_session,
            set_session_model,
            ssh_connect,
            ssh_dirs,
            ssh_disconnect,
            ssh_needs_password,
            set_session_folder,
            list_project_files,
            read_attachments,
            list_tools,
            list_commands,
            create_command,
            list_skills,
            create_skill,
            skills_find,
            skills_install,
            skills_discard,
            mcp_list,
            mcp_add,
            mcp_connect,
            mcp_set_enabled,
            mcp_remove,
            get_setting,
            set_setting,
            get_messages,
            context_usage,
            send_message,
            suggest_next,
            stop_generation,
            steer_message,
            compact_session,
            respond_permission,
            reset_permissions,
            set_session_permission,
            git_branch,
            clear_session,
            rewind_preview,
            rewind,
            git_status,
            git_diff,
            git_log,
            git_show,
            list_dir,
            read_file,
            write_file,
            delete_path,
            rename_path,
            create_path,
            git_info,
            git_op,
            git_ssh_status,
            git_push_with_unlock,
            git_commit_message,
            term_open,
            term_write,
            term_resize,
            term_close,
            api_load,
            api_save,
            api_reveal_secret,
            api_send,
        ]))
        .build(tauri::generate_context!())
        .expect("failed to start zcode")
        .run(|_, event| {
            if let tauri::RunEvent::Exit = event {
                zcode_core::ssh::kill_all();
            }
        });
}
