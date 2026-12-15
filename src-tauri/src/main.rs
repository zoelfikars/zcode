#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::{Manager, State};
use tokio::sync::Notify;
use zcode_core::chat::{Decision, TurnEvent};
use zcode_core::types::*;
use zcode_core::{Core, Error};

type Res<T> = Result<T, Error>;

struct AppState {
    core: Arc<Core>,
    /// Giliran yang sedang berjalan per sesi, untuk tombol Stop.
    running: Mutex<HashMap<String, Arc<Notify>>>,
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
    folder: String,
    provider_id: Option<String>,
    model: Option<String>,
) -> Res<Session> {
    s.core.create_session(&folder, provider_id.as_deref(), model.as_deref())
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
fn set_session_tools(s: State<'_, AppState>, id: String, enabled: bool) -> Res<()> {
    s.core.set_session_tools(&id, enabled)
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
    on_event: Channel<TurnEvent>,
) -> Res<()> {
    let cancel = begin(&s, &session_id)?;
    let core = s.core.clone();
    let res = core.run_turn(&session_id, &text, &cancel, |ev| { let _ = on_event.send(ev); }).await;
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

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            let core = Core::open(&dir.join("zcode.db")).map_err(|e| e.to_string())?;
            app.manage(AppState { core: Arc::new(core), running: Mutex::new(HashMap::new()) });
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
            set_session_tools,
            get_messages,
            context_usage,
            send_message,
            stop_generation,
            compact_session,
            respond_permission,
            reset_permissions,
            set_session_permission,
            git_branch,
        ])
        .run(tauri::generate_context!())
        .expect("error while running zcode");
}
