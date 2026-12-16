#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
fn set_session_folder(s: State<'_, AppState>, id: String, folder: String) -> Res<()> {
    s.core.set_session_folder(&id, &folder)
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
    let folder = folder.filter(|f| !f.trim().is_empty());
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
    let folder = folder.filter(|f| !f.trim().is_empty());
    zcode_core::skills::create(folder.as_deref().map(std::path::Path::new), &scope, &name, &description, &body)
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
    let core = s.core.clone();
    let res = core.run_turn_with(&session_id, &text, &attachments, &pasted, &cancel, |ev| { let _ = on_event.send(ev); }).await;
    end(&s, &session_id);
    res
}

#[tauri::command]
async fn compact_session(s: State<'_, AppState>, session_id: String, on_event: Channel<TurnEvent>) -> Res<()> {
    let cancel = begin(&s, &session_id)?;
    let core = s.core.clone();
    let res = core.compact_session(&session_id, &cancel, |ev| { let _ = on_event.send(ev); }).await;
    end(&s, &session_id);
    res
}

#[tauri::command]
fn respond_permission(s: State<'_, AppState>, request_id: String, decision: String) -> Res<()> {
    let d: Decision = serde_json::from_value(serde_json::Value::String(decision))?;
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
fn git_branch(folder: String) -> Option<String> {
    zcode_core::git::branch(std::path::Path::new(&folder))
}

#[tauri::command]
fn stop_generation(s: State<'_, AppState>, session_id: String) {
    if let Some(n) = s.running.lock().expect("running mutex").get(&session_id) {
        n.notify_one();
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
async fn preview_file(folder: String, path: String) -> Res<String> {
    zcode_core::tools::read_attachment(std::path::Path::new(&folder), &path).map(|(_, content)| content)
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
async fn git_diff(folder: String, path: String, old_path: Option<String>, untracked: bool) -> Res<String> {
    blocking(move || gitview::diff(folder.as_ref(), &path, old_path.as_deref(), untracked)).await
}

#[tauri::command]
async fn git_log(folder: String, limit: u32) -> Res<Vec<Commit>> {
    blocking(move || gitview::log(folder.as_ref(), limit)).await
}

#[tauri::command]
async fn git_show(folder: String, hash: String) -> Res<String> {
    blocking(move || gitview::show(folder.as_ref(), &hash)).await
}

// ---------- edit pesan ----------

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

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            let core = Core::open(&dir.join("zcode.db")).map_err(|e| e.to_string())?;
            app.manage(AppState { core: Arc::new(core), running: Mutex::new(HashMap::new()), terminals: Default::default() });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_providers,
            add_provider,
            delete_provider,
            list_models,
            refresh_models,
            set_model_window,
            list_sessions,
            create_session,
            rename_session,
            delete_session,
            set_session_model,
            set_session_folder,
            list_project_files,
            list_tools,
            list_commands,
            create_command,
            list_skills,
            create_skill,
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
            stop_generation,
            compact_session,
            respond_permission,
            reset_permissions,
            set_session_permission,
            git_branch,
            rewind_preview,
            rewind,
            git_status,
            git_diff,
            git_log,
            git_show,
            list_dir,
            preview_file,
            term_open,
            term_write,
            term_resize,
            term_close,
        ])
        .run(tauri::generate_context!())
        .expect("error while running zcode");
}
