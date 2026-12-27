//! Everything the window (gui/) asks of the backend. Kept thin: they validate input and delegate to the
//! modules; long-running work is spawned and reports back through events (host.rs).

use serde_json::{json, Value};
use std::sync::Arc;
use crate::host::{AppHandle, Manager, State};

use crate::chat::{self, SendOpts};
use crate::state::{default_title, AppState, Settings};
use crate::{models, rag, runtime, server, tools, updater};

type S<'a> = State<'a, Arc<AppState>>;
type R<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

pub fn set_settings(app: AppHandle, state: S, mut settings: Settings) -> R<()> {
    crate::mcp::parse_config(&settings.mcp_config).map_err(e)?;
    let mcp_changed = {
        let mut cur = state.settings.write();
        // the backend's to set; the window's copy may be older (changing any setting after switching models used to
        // bring the previous model back at the next load)
        settings.last_n_ctx = cur.last_n_ctx;
        settings.last_model = cur.last_model.clone();
        let changed = cur.mcp_config != settings.mcp_config;
        let api_changed = (cur.api_enabled, cur.api_port, &cur.api_key, cur.api_lan) != (settings.api_enabled, settings.api_port, &settings.api_key, settings.api_lan);
        *cur = settings;
        (changed, api_changed)
    };
    let (mcp_changed, api_changed) = mcp_changed;
    if api_changed {
        crate::api::restart(&app);
    }
    if mcp_changed {
        // the servers restart with the new configuration
        state.mcp.reset();
        let app = app.clone();
        crate::host::async_runtime::spawn(async move { crate::mcp::connect(&app, true).await });
    }
    state.save_settings();
    Ok(())
}

/// MCP servers from Settings and how they are doing (`mcp-status` events follow changes).
pub fn mcp_status(state: S) -> Value {
    state.mcp.statuses(&state)
}

/// Restarts the MCP servers (Settings → Reconnect); the result comes as an `mcp-status` event.
pub fn mcp_reconnect(app: AppHandle, state: S) {
    state.mcp.reset();
    crate::host::async_runtime::spawn(async move { crate::mcp::connect(&app, true).await });
}

pub async fn delete_model(app: AppHandle, file: String) -> R<()> {
    models::delete_model(&app, &file).await.map_err(e)
}

pub async fn download_model(app: AppHandle, repo: String, path: String) -> R<String> {
    models::download_model(&app, &repo, &path).await.map_err(e)
}

pub fn cancel_download(state: S, id: String) {
    models::cancel_download(&state, &id);
}

pub async fn list_repo(state: S<'_>, input: String) -> R<Value> {
    models::list_repo(&state, &input).await.map_err(e)
}

pub async fn search_hf(state: S<'_>, query: String) -> R<Value> {
    models::search_hf(&state, &query).await.map_err(e)
}

pub async fn load_model(app: AppHandle, file: String) -> R<()> {
    // switching models ends running replies (they are stopped, not mistaken for a crash)
    chat::stop_all(&app.state::<Arc<AppState>>());
    server::start_llm(&app, &file).await.map_err(e)
}

pub async fn unload_model(app: AppHandle) {
    chat::stop_all(&app.state::<Arc<AppState>>());
    server::stop_llm(&app).await;
}

pub async fn update_runtime(app: AppHandle) -> R<String> {
    runtime::update(&app).await.map_err(e)
}

/// Checks GitHub for a newer Lumen and llama.cpp now (the background check runs every few hours).
pub async fn check_updates(app: AppHandle) -> Value {
    json!(updater::check(&app).await)
}

/// Downloads, verifies and installs the offered Lumen release; the app restarts when it succeeds.
pub async fn install_update(app: AppHandle) -> R<()> {
    updater::install_app(&app).await.map_err(e)
}

pub fn get_logs(state: S) -> Vec<String> {
    state.logs.lock().clone()
}

// ---------------- chats ----------------

pub fn create_chat(state: S, project_id: Option<String>, assistant_id: Option<String>) -> R<Value> {
    let title = default_title();
    let default = {
        let s = state.settings.read();
        // (the default assistant, while it still exists)
        s.default_assistant.clone().filter(|d| s.assistants.iter().any(|a| &a.id == d))
    };
    let assistant_id = assistant_id.or(default);
    let mut c = state.db.create_chat(project_id.as_deref(), title).map_err(e)?;
    if assistant_id.is_some() {
        state.db.set_chat_assistant(&c.id, assistant_id.as_deref()).map_err(e)?;
        c.assistant_id = assistant_id;
    }
    Ok(json!(c))
}

/// Picks the saved assistant a chat talks to (None: the default). Applies from the next message.
pub fn set_chat_assistant(state: S, id: String, assistant_id: Option<String>) -> R<()> {
    if state.generations.lock().contains_key(&id) {
        return Err("Wait until the reply is finished, then change the assistant.".into());
    }
    state.db.set_chat_assistant(&id, assistant_id.as_deref()).map_err(e)
}

/// Ids of chats whose messages contain `query` (the sidebar search also matches titles itself).
pub fn search_chats(state: S, query: String) -> R<Vec<String>> {
    let q = query.trim();
    if q.chars().count() < 2 {
        return Ok(vec![]);
    }
    state.db.search_chats(q).map_err(e)
}

/// Asks where to save, then writes the chat as Markdown. Returns the saved path (None if cancelled).
pub async fn export_chat(app: AppHandle, id: String) -> R<Option<String>> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let chat = state.db.chat(&id).map_err(e)?.ok_or("chat not found")?;
    let md = chat::export_markdown(&chat, &state.db.messages(&id).map_err(e)?);
    let name: String = chat
        .title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect::<String>()
        .trim()
        .to_string();
    let name = if name.is_empty() { "chat".to_string() } else { name };
    let picked = rfd::AsyncFileDialog::new().set_file_name(format!("{name}.md")).add_filter("Markdown", &["md"]).save_file().await;
    let Some(path) = picked.map(|h| h.path().to_path_buf()) else { return Ok(None) };
    std::fs::write(&path, md).map_err(e)?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

pub fn get_chat(state: S, id: String) -> R<Value> {
    let chat = state.db.chat(&id).map_err(e)?.ok_or("chat not found")?;
    let messages = state.db.messages(&id).map_err(e)?;
    let budget = chat::known_budget(&state, &chat);
    let busy = state.generations.lock().contains_key(&id);
    // a reply still being written (or a tool running): the window shows it live again
    let live = if busy { state.live.lock().get(&id).cloned() } else { None };
    Ok(json!({"chat": chat, "messages": messages, "budget": budget, "busy": busy, "live": live}))
}

pub fn rename_chat(state: S, id: String, title: String) -> R<()> {
    // your own name wins over the model's title that may still come after a running reply
    state.provisional_titles.lock().remove(&id);
    state.db.rename_chat(&id, title.trim()).map_err(e)
}

pub fn pin_chat(state: S, id: String, pinned: bool) -> R<()> {
    state.db.pin_chat(&id, pinned).map_err(e)
}

/// A chat's own context limit (0 = the model's whole window); returns the new budget for the meter.
pub fn set_chat_limit(state: S, id: String, limit: u32) -> R<u32> {
    state.db.set_chat_limit(&id, limit).map_err(e)?;
    let chat = state.db.chat(&id).map_err(e)?.ok_or("chat not found")?;
    Ok(chat::known_budget(&state, &chat))
}

/// Links a chat to a project (its files and tools become available from the next message) or unlinks it.
pub fn set_chat_project(state: S, id: String, project_id: Option<String>) -> R<()> {
    if state.generations.lock().contains_key(&id) {
        return Err("Wait until the reply is finished, then move the chat.".into());
    }
    if let Some(p) = &project_id {
        state.db.project(p).map_err(e)?.ok_or("project not found")?;
    }
    state.db.set_chat_project(&id, project_id.as_deref()).map_err(e)
}

pub fn delete_chat(state: S, id: String) -> R<()> {
    chat::stop(&state, &id);
    let files = chat::image_files(&state.db.messages(&id).unwrap_or_default());
    state.db.delete_chat(&id).map_err(e)?;
    chat::drop_files(&state, files);
    Ok(())
}

/// Deletes one question and its whole answer (tool steps included). Returns the chat's new context
/// estimate for the meter. Not while the chat is answering.
pub fn delete_exchange(state: S, chat_id: String, message_id: String) -> R<u32> {
    if state.generations.lock().contains_key(&chat_id) {
        return Err("wait until the reply is finished (or stop it) before deleting messages".into());
    }
    let msgs = state.db.messages(&chat_id).map_err(e)?;
    let m = msgs.iter().find(|m| m.id == message_id).ok_or("message not found")?;
    if m.role != "user" {
        return Err("only a question (with its answer) can be deleted".into());
    }
    let end = msgs.iter().filter(|x| x.role == "user" && x.seq > m.seq).map(|x| x.seq).min().unwrap_or(i64::MAX);
    let gone: Vec<_> = msgs.iter().filter(|x| x.seq >= m.seq && x.seq < end).cloned().collect();
    state.db.delete_exchange(&chat_id, m.seq).map_err(e)?;
    chat::drop_files(&state, chat::image_files(&gone));
    chat::refresh_ctx_estimate(&state, &chat_id).map_err(e)
}

/// `restore`: sent from the window, which takes a message back that can't be sent.
#[allow(clippy::too_many_arguments)]
pub fn send_message(app: AppHandle, chat_id: String, text: String, think: bool, web: bool, research: bool, attachments: Option<Vec<chat::Attachment>>, restore: bool) {
    crate::host::async_runtime::spawn(async move {
        let attachments = attachments.unwrap_or_default();
        let _ = chat::send(app, SendOpts { chat_id, text, think, web, research, attachments, keep: None, restore }).await;
    });
}

pub fn stop_generation(state: S, chat_id: String) {
    chat::stop(&state, &chat_id);
}

pub fn regenerate(app: AppHandle, chat_id: String, think: bool, web: bool) {
    // (errors are shown in the chat by chat::regenerate / chat::send themselves)
    crate::host::async_runtime::spawn(async move {
        let _ = chat::regenerate(app, chat_id, think, web).await;
    });
}

pub fn edit_and_resend(app: AppHandle, state: S, chat_id: String, message_id: String, text: String, think: bool, web: bool) -> R<()> {
    // (the running reply would keep writing into the messages deleted here)
    if state.generations.lock().contains_key(&chat_id) {
        return Err("wait until the reply is finished (or stop it) before editing a message".into());
    }
    let msgs = state.db.messages(&chat_id).map_err(e)?;
    let m = msgs.iter().find(|m| m.id == message_id).ok_or("message not found")?;
    let research = m.meta["research"].as_bool().unwrap_or(false);
    // (the edited message keeps its attachments)
    let keep = Some(m.meta.clone());
    chat::truncate(&state, &chat_id, m.seq).map_err(e)?;
    crate::host::async_runtime::spawn(async move {
        let _ = chat::send(app, SendOpts { chat_id, text, think, web, research, attachments: vec![], keep, restore: false }).await;
    });
    Ok(())
}

pub fn compress_chat(app: AppHandle, chat_id: String) {
    crate::host::async_runtime::spawn(async move {
        if let Err(err) = chat::compress_now(app.clone(), chat_id.clone()).await {
            chat::emit(&app, &chat_id, "error", json!({"error": err.to_string()}));
        }
    });
}

pub fn undo_change(state: S, backup_id: String) -> R<String> {
    tools::undo(&state, &backup_id).map_err(e)
}

/// The user's answer to a tool that wants to run a process: "allow", "always" (this chat) or "deny".
pub fn confirm_tool(state: S, id: String, decision: String) -> bool {
    let ask = state.approvals.lock().remove(&id);
    ask.is_some_and(|a| a.answer.send(decision).is_ok())
}

// ---------------- projects ----------------

pub async fn pick_folder() -> Option<String> {
    rfd::AsyncFileDialog::new().pick_folder().await.map(|h| h.path().to_string_lossy().into_owned())
}

pub fn create_project(app: AppHandle, state: S, name: String, folder: String) -> R<Value> {
    if !std::path::Path::new(&folder).is_dir() {
        return Err("folder does not exist".into());
    }
    let name = if name.trim().is_empty() {
        std::path::Path::new(&folder).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or("Project".into())
    } else {
        name.trim().to_string()
    };
    let p = state.db.create_project(&name, &folder).map_err(e)?;
    let id = p.id.clone();
    crate::host::async_runtime::spawn(async move {
        let _ = rag::index_project(&app, &id).await;
    });
    Ok(json!(p))
}

pub fn get_project(state: S, id: String) -> R<Value> {
    let p = state.db.project(&id).map_err(e)?.ok_or("project not found")?;
    let indexing = state.indexing.lock().contains_key(&id);
    Ok(json!({"project": p, "stats": rag::stats(&state, &id), "indexing": indexing}))
}

pub fn update_project(state: S, id: String, name: String, instructions: String) -> R<()> {
    state.db.update_project(&id, &name, &instructions).map_err(e)
}

pub fn delete_project(state: S, id: String) -> R<()> {
    state.indexes.lock().remove(&id);
    state.maps.lock().remove(&id);
    state.db.delete_project(&id).map_err(e)
}

pub fn reindex_project(app: AppHandle, id: String) {
    crate::host::async_runtime::spawn(async move {
        let _ = rag::index_project(&app, &id).await;
    });
}

/// "Work in this folder": the project for `folder` – the existing one, or a new one named after the
/// folder (indexed in the background). Like a project made in the Projects tab: the model's file tools
/// stay inside the folder and every change can be undone.
pub fn open_folder(app: AppHandle, state: S, folder: String) -> R<Value> {
    let path = std::path::Path::new(&folder);
    if !path.is_dir() {
        return Err("that is not a folder".into());
    }
    let same = |a: &str| {
        let norm = |s: &str| s.trim_end_matches(['/', '\\']).replace('\\', "/");
        if cfg!(windows) { norm(a).eq_ignore_ascii_case(&norm(&folder)) } else { norm(a) == norm(&folder) }
    };
    if let Some(p) = state.db.projects().map_err(e)?.into_iter().find(|p| same(&p.folder)) {
        return Ok(json!({"project": p, "created": false}));
    }
    let p = create_project(app, state, String::new(), folder)?;
    Ok(json!({"project": p, "created": true}))
}

/// Where "New project" makes its folder unless the user picks another place.
pub fn projects_dir(state: S) -> String {
    let saved = state.settings.read().projects_dir.trim().to_string();
    if !saved.is_empty() {
        return saved;
    }
    // (not in LumenData: uninstalling can delete that)
    let docs = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| state.paths.root.clone());
    docs.join("Lumen Projects").to_string_lossy().into_owned()
}

/// Checks a new project's name: it becomes a folder name.
fn folder_name(name: &str) -> R<&str> {
    let n = name.trim();
    if n.is_empty() {
        return Err("Give the project a name.".into());
    }
    let device = n.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&device.as_str()) || (device.len() == 4 && (device.starts_with("COM") || device.starts_with("LPT")) && device.ends_with(|c: char| c.is_ascii_digit()));
    if n.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || n.chars().any(char::is_control) || n.ends_with('.') || reserved {
        return Err("That name can't be a folder name: leave out / \\ : * ? \" < > | and a dot at the end.".into());
    }
    Ok(n)
}

/// "New project": makes the folder `parent/name` and a project for it.
pub fn new_project(app: AppHandle, state: S, parent: String, name: String) -> R<Value> {
    let name = folder_name(&name)?;
    let dir = std::path::Path::new(&parent).join(name);
    if dir.exists() {
        return Err(format!("{} already exists. Pick another name, or use the existing folder.", dir.display()));
    }
    std::fs::create_dir_all(&dir).map_err(|x| format!("{}: {x}", dir.display()))?;
    open_folder(app, state, dir.to_string_lossy().into_owned())
}

/// Copies generated images (their file in data/attachments and a name) to `dir`.
pub fn save_images(state: S, images: Vec<(String, String)>, dir: String) -> R<()> {
    for (file, name) in images {
        let png = std::fs::read(state.paths.attachments.join(&file)).map_err(e)?;
        crate::imagesave::save(std::path::Path::new(&dir), &name, &png).map_err(e)?;
    }
    Ok(())
}

/// Writes the prompts of generated images (a file name without ending, and the text) as .txt files to `dir`.
pub fn save_prompts(prompts: Vec<(String, String)>, dir: String) -> R<()> {
    for (name, text) in prompts {
        crate::imagesave::save_as(std::path::Path::new(&dir), &name, "txt", text.as_bytes()).map_err(e)?;
    }
    Ok(())
}

/// The composer's attach button: files to send with the next message (paths; None if cancelled).
pub async fn pick_files() -> Option<Vec<String>> {
    rfd::AsyncFileDialog::new()
        .pick_files()
        .await
        .map(|v| v.into_iter().map(|h| h.path().to_string_lossy().into_owned()).collect())
}

/// Downloads the vision projector of an installed model so it can read images (reload to use it).
pub async fn add_vision(app: AppHandle, file: String) -> R<String> {
    models::add_vision(&app, &file).await.map_err(e)
}

/// The local API server's state for Settings ("" when off).
pub fn api_status(state: S) -> String {
    state.api_status.read().clone()
}

// ---------------- misc ----------------

pub fn open_url(url: String) -> R<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only web links can be opened".into());
    }
    open::that_detached(url).map_err(e)
}

pub fn open_path(path: String) -> R<()> {
    // only folders (Lumen's data, a project): opening a file would run it with its default program
    if !std::path::Path::new(&path).is_dir() {
        return Err("only folders can be opened".into());
    }
    open::that_detached(path).map_err(e)
}

#[cfg(test)]
mod tests {
    use super::folder_name;

    #[test]
    fn project_names_are_folder_names() {
        assert_eq!(folder_name(" My game 2.0 ").unwrap(), "My game 2.0");
        for bad in ["", "  ", "a/b", "a\\b", "..", "c:", "what?", "NUL", "com1.x", "end."] {
            assert!(folder_name(bad).is_err(), "{bad}");
        }
    }
}
