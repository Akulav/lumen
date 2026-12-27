//! Chat turns: prompt assembly, streaming to the UI, tool loop, context accounting and compression.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use crate::host::{AppHandle, Emitter, Manager};

use crate::db::{Chat, Message, Project};
use crate::llm::{self, Delta, StreamResult};
use crate::prompts;
use crate::state::{AppState, LiveReply, DEFAULT_TITLES};
use crate::tools::{self, ToolCtx};

pub fn emit(app: &AppHandle, chat_id: &str, kind: &str, mut payload: Value) {
    payload["chat_id"] = json!(chat_id);
    payload["kind"] = json!(kind);
    let _ = app.emit("chat-event", payload);
}

/// Today's date (UTC) as YYYY-MM-DD.
pub fn today() -> String {
    ymd(crate::state::now_ms() / 1000)
}

/// Unix seconds → YYYY-MM-DD (UTC), using the civil-from-days algorithm.
pub fn ymd(secs: i64) -> String {
    let z = secs.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

/// The context window the chat's next message gets, for the meter: a changed engine size or a chat limit above
/// the model's window counts at once, since the next message loads the model again with it (`reload_for`).
/// Otherwise the chat's limit bounded by the model's window – the loaded model's, or while none is loaded the
/// last one's (before, an unloaded model showed "40k / 2k"). 0 when nothing is known yet.
pub fn known_budget(state: &AppState, chat: &Chat) -> u32 {
    let (loaded, asked, key) = { let i = state.info.read(); (i.n_ctx, i.ctx_asked, i.engine_key.clone()) };
    let (size, last, now) = { let s = state.settings.read(); (s.ctx_size, s.last_n_ctx, crate::server::engine_key(&s)) };
    let model = if loaded > 0 && key == now {
        loaded
    } else if size > 0 {
        size // a size set since the model loaded, or the one the next load asks for
    } else if loaded > 0 {
        loaded
    } else {
        last
    };
    match (chat.ctx_limit, model) {
        (0, m) => m,
        (cap, 0) => cap,
        // above the window: the next message asks for it (once: a load that got less, out of VRAM, isn't redone)
        (cap, m) if cap > m && !(loaded > 0 && key == now && cap <= asked) => cap,
        (cap, m) => cap.min(m),
    }
}

/// The context window a chat actually has now (prompt fitting, compression): its limit bounded by the loaded
/// model's window (the last one's while none is loaded), at least 2048.
pub fn budget(state: &AppState, chat: &Chat) -> u32 {
    let loaded = state.info.read().n_ctx;
    if loaded == 0 {
        return known_budget(state, chat).max(2048);
    }
    match chat.ctx_limit {
        0 => loaded,
        cap => cap.min(loaded),
    }
    .max(2048)
}

/// Whether the chat's next message needs the loaded model loaded again, and the smallest context to ask for
/// (0: the engine's own size): the engine settings changed since it loaded, or the chat's limit is above its
/// window (and wasn't already asked for). None: use it as it is, or nothing is loaded.
pub fn reload_for(state: &AppState, chat: &Chat) -> Option<u32> {
    let (loaded, asked, key) = { let i = state.info.read(); (i.n_ctx, i.ctx_asked, i.engine_key.clone()) };
    if loaded == 0 {
        return None;
    }
    let (size, now) = { let s = state.settings.read(); (s.ctx_size, crate::server::engine_key(&s)) };
    let more = chat.ctx_limit > loaded && chat.ctx_limit > asked;
    if key == now && !more {
        return None;
    }
    Some(if chat.ctx_limit > size.max(if key == now { loaded } else { 0 }) { chat.ctx_limit } else { 0 })
}

/// Re-estimates what the chat occupies after its history changed outside a turn (a deleted
/// exchange), stores it for the context meter and returns it.
pub fn refresh_ctx_estimate(state: &AppState, chat_id: &str) -> Result<u32> {
    let chat = state.db.chat(chat_id)?.ok_or_else(|| anyhow!("chat not found"))?;
    let project = state.db.chat_project(&chat)?;
    let msgs = build_messages(state, &chat, project.as_ref(), false)?;
    let used = llm::estimate_tokens(&serde_json::to_string(&msgs)?);
    state.db.set_chat_ctx(chat_id, used)?;
    Ok(used)
}

/// The saved assistant a chat talks to (None: the default one, or it was deleted since).
pub fn chat_assistant(state: &AppState, chat: &Chat) -> Option<crate::state::Assistant> {
    let id = chat.assistant_id.as_deref()?;
    state.settings.read().assistants.iter().find(|a| a.id == id).cloned()
}

pub fn system_prompt(state: &AppState, chat: &Chat, project: Option<&Project>, web: bool) -> String {
    let custom = state.settings.read().custom_instructions.clone();
    let mut sys = prompts::base(&today());
    sys.push_str(&prompts::custom_instructions(&custom));
    if let Some(a) = chat_assistant(state, chat) {
        sys.push_str(&prompts::assistant(&a.name, &a.instructions));
    }
    sys.push_str(prompts::GENERAL_TOOLS);
    sys.push_str(prompts::ATTACHMENTS);
    sys.push_str(&prompts::images(&crate::imagegen::find_model(&state.settings.read().image_model)));
    sys.push_str(if web { prompts::WEB_TOOLS } else { prompts::LINKS_ONLY });
    if let Some(p) = project {
        // (made at the start of a turn; an estimate before the first message makes do with the file names)
        let map = crate::map::for_chat(state, &chat.id, &p.id).unwrap_or_else(|| tools::tree(Path::new(&p.folder), "", 3, 220, &|_| String::new()));
        sys.push_str(&prompts::project(&p.name, &p.folder, &map, &p.instructions));
    }
    if !chat.summary.trim().is_empty() {
        sys.push_str("\n\n# Summary of the earlier part of this conversation (it was compressed to save context)\n");
        sys.push_str(chat.summary.trim());
    }
    sys
}

/// OpenAI-style message list for the next request: system prompt (+ summary of compressed turns),
/// then every non-compressed message. Tool calls without a stored result (cancelled turns) are
/// dropped so the chat template never sees a dangling call.
/// A tool call's arguments as the model server accepts them. A call cut short is broken JSON, and llama-server
/// refuses every later request that contains it: the chat could never answer again.
fn valid_arguments(a: &Value) -> &str {
    a.as_str().filter(|s| serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object())).unwrap_or("{}")
}

/// Whether the model that will answer can see images: the loaded one, or (none loaded) the one that loads for it.
pub fn can_see(state: &AppState) -> bool {
    let i = state.info.read();
    if i.state == "ready" {
        return i.vision;
    }
    let m = i.model.clone().or_else(|| state.settings.read().last_model.clone());
    m.is_some_and(|m| crate::models::projector_path(state, &m).exists())
}

pub fn build_messages(state: &AppState, chat: &Chat, project: Option<&Project>, web: bool) -> Result<Vec<Value>> {
    let all = state.db.messages(&chat.id)?;
    let live: Vec<&Message> = all.iter().filter(|m| !m.compressed && m.role != "event").collect();
    let answered: HashSet<String> = live
        .iter()
        .filter(|m| m.role == "tool")
        .filter_map(|m| m.meta["tool_call_id"].as_str().map(String::from))
        .collect();
    let vision = state.info.read().vision;
    let mut out = vec![json!({"role": "system", "content": system_prompt(state, chat, project, web)})];
    for m in live {
        match m.role.as_str() {
            "user" => {
                let c = m.meta["prompt_content"].as_str().unwrap_or(&m.content);
                // attached images go along as data URLs (the same bytes every time: cache-friendly)
                // (a model loaded without its projector would refuse the request: it is told instead)
                let attached_images = m.meta["images"].as_array().map(Vec::len).unwrap_or(0);
                let images: Vec<Value> = if vision {
                    m.meta["images"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|i| image_data_url(state, i["file"].as_str()?))
                        .map(|url| json!({"type": "image_url", "image_url": {"url": url}}))
                        .collect()
                } else {
                    vec![]
                };
                if images.is_empty() {
                    let c = if attached_images > 0 && !vision {
                        format!("{c}\n\n[{attached_images} image(s) were attached here, but the model loaded now can't see images]")
                    } else {
                        c.to_string()
                    };
                    out.push(json!({"role": "user", "content": c}));
                } else {
                    let mut parts = vec![json!({"type": "text", "text": c})];
                    parts.extend(images);
                    out.push(json!({"role": "user", "content": parts}));
                }
            }
            "assistant" => {
                let calls: Vec<Value> = m.meta["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|t| t["id"].as_str().is_some_and(|id| answered.contains(id)))
                    .map(|t| json!({"id": t["id"], "type": "function", "function": {"name": t["name"], "arguments": valid_arguments(&t["arguments"])}}))
                    .collect();
                if m.content.is_empty() && calls.is_empty() {
                    continue;
                }
                let mut v = json!({"role": "assistant", "content": m.content});
                if !calls.is_empty() {
                    v["tool_calls"] = json!(calls);
                }
                out.push(v);
            }
            "tool" => out.push(json!({"role": "tool", "tool_call_id": m.meta["tool_call_id"], "content": m.content})),
            _ => {}
        }
    }
    Ok(out)
}

pub struct SendOpts {
    pub chat_id: String,
    pub text: String,
    pub think: bool,
    pub web: bool,
    pub research: bool,
    /// files and images dropped, picked or pasted into the composer
    pub attachments: Vec<Attachment>,
    /// regenerate / edit: the earlier message's attachments (`images`, `attached`, `files`) carried over
    pub keep: Option<Value>,
    /// typed in the window: what could not be sent goes back to its message box
    pub restore: bool,
}

/// A file from the composer: a path on disk (dropped or picked) or a pasted image (`data:` URL).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Attachment {
    pub name: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub data: Option<String>,
}

const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];
/// Biggest image accepted (bytes) and the text of all attached files together (characters).
const MAX_IMAGE: u64 = 20 << 20;
const MAX_ATTACHED_CHARS: usize = 240_000;

fn mime(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/png",
    }
}

/// An attached image (a file in data/attachments) as a `data:` URL for the model or the window.
pub fn image_data_url(state: &AppState, file: &str) -> Option<String> {
    use base64::Engine;
    // (only plain names inside the attachments folder)
    if file.contains(['/', '\\']) || file.starts_with('.') {
        return None;
    }
    let bytes = std::fs::read(state.paths.attachments.join(file)).ok()?;
    let ext = file.rsplit('.').next().unwrap_or("png").to_lowercase();
    Some(format!("data:{};base64,{}", mime(&ext), base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// Turns the composer's attachments into message meta: images are copied to data/attachments
/// (`meta.images`), the text of other files is read (`meta.attached`, sent with the message, and
/// `meta.files` for the chips the window shows). Fails with a clear message for an image when the
/// loaded model can't see, and for files that have no readable text.
/// A temporary file, deleted when dropped.
struct TempFile(std::path::PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn sent_file(state: &AppState, name: &str, data: &str) -> Result<TempFile> {
    use base64::Engine;
    let b64 = data.split_once(',').map(|x| x.1).ok_or_else(|| anyhow!("{name}: nothing to read"))?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim())?;
    // (only the ending of the name is used, it picks how the file is read)
    let ext: String = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("txt").chars().filter(char::is_ascii_alphanumeric).take(12).collect();
    let t = TempFile(state.paths.attachments.join(format!("{}.{ext}.part", crate::state::new_id())).with_extension(ext));
    std::fs::write(&t.0, bytes)?;
    Ok(t)
}

fn take_attachments(state: &AppState, list: &[Attachment], meta: &mut Value) -> Result<()> {
    use base64::Engine;
    if list.is_empty() {
        return Ok(());
    }
    let mut images: Vec<Value> = meta["images"].as_array().cloned().unwrap_or_default();
    let mut files: Vec<Value> = meta["files"].as_array().cloned().unwrap_or_default();
    let mut attached = meta["attached"].as_str().unwrap_or("").to_string();
    for a in list {
        let path = a.path.as_deref().map(Path::new);
        // a file sent by the web page: read through a temporary copy
        let sent = match &a.data {
            Some(d) if !d.starts_with("data:image/") => Some(sent_file(state, &a.name, d)?),
            _ => None,
        };
        let path = sent.as_ref().map(|t| t.0.as_path()).or(path);
        let ext = path.and_then(|p| p.extension()).and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let is_image = a.data.as_deref().is_some_and(|d| d.starts_with("data:image/")) || IMAGE_EXT.contains(&ext.as_str());
        if is_image {
            if !can_see(state) {
                return Err(anyhow!(
                    "The loaded model can't see images. Open Models and press \"Add image support\" on it (a ~1 GB download), then reload it."
                ));
            }
            let (bytes, ext) = match (&a.data, path) {
                (Some(d), _) => {
                    let (head, b64) = d.split_once(',').ok_or_else(|| anyhow!("bad pasted image"))?;
                    let ext = head.trim_start_matches("data:image/").split(';').next().unwrap_or("png").replace("jpeg", "jpg");
                    (base64::engine::general_purpose::STANDARD.decode(b64.trim())?, ext)
                }
                (None, Some(p)) => {
                    let size = std::fs::metadata(p)?.len();
                    if size > MAX_IMAGE {
                        return Err(anyhow!("{} is too big ({} MB; at most {} MB)", a.name, size >> 20, MAX_IMAGE >> 20));
                    }
                    (std::fs::read(p)?, ext.clone())
                }
                _ => return Err(anyhow!("{}: nothing to read", a.name)),
            };
            if bytes.len() as u64 > MAX_IMAGE {
                return Err(anyhow!("{} is too big (at most {} MB)", a.name, MAX_IMAGE >> 20));
            }
            let ext = if IMAGE_EXT.contains(&ext.as_str()) { ext } else { "png".into() };
            let file = format!("{}.{ext}", crate::state::new_id());
            std::fs::write(state.paths.attachments.join(&file), &bytes)?;
            images.push(json!({"name": a.name, "file": file}));
            continue;
        }
        let p = path.ok_or_else(|| anyhow!("{}: nothing to read", a.name))?;
        if p.is_dir() {
            return Err(anyhow!("{} is a folder: drop it on the window to work in it as a project", a.name));
        }
        let text = crate::extract::extract(p).map_err(|e| anyhow!("{} can't be read as text ({e})", a.name))?;
        let room = MAX_ATTACHED_CHARS.saturating_sub(attached.chars().count());
        let clipped = text.chars().count() > room;
        let body: String = text.chars().take(room).collect();
        attached.push_str(&format!(
            "\n\n<attached_file name=\"{}\">\n{}{}\n</attached_file>",
            a.name.replace('"', "'"),
            body,
            if clipped { "\n[… the rest of the file was cut: too long to attach whole]" } else { "" }
        ));
        files.push(json!({"name": a.name, "chars": text.chars().count(), "clipped": clipped}));
    }
    if !images.is_empty() {
        meta["images"] = json!(images);
    }
    if !files.is_empty() {
        meta["files"] = json!(files);
        meta["attached"] = json!(attached);
    }
    Ok(())
}

/// Marks the chat as busy. One reply (or compression) per chat at a time: a second one would replace
/// the first one's stop flag (Stop no longer reaching it) and clear the busy mark when it ends.
fn register_cancel(state: &AppState, chat_id: &str) -> Result<Arc<AtomicBool>> {
    let mut g = state.generations.lock();
    if g.contains_key(chat_id) {
        return Err(anyhow!("This chat is still answering. Wait for the reply or stop it first."));
    }
    let c = Arc::new(AtomicBool::new(false));
    g.insert(chat_id.to_string(), c.clone());
    Ok(c)
}

/// Shows an error that happened before a reply started (no model, chat busy…) in the chat.
fn report<T>(app: &AppHandle, chat_id: &str, r: Result<T>) -> Result<T> {
    if let Err(e) = &r {
        emit(app, chat_id, "error", json!({"error": e.to_string()}));
    }
    r
}

pub fn stop(state: &AppState, chat_id: &str) {
    if let Some(c) = state.generations.lock().get(chat_id) {
        c.store(true, Ordering::Relaxed);
    }
}

/// Stops every running reply. Called before the user unloads or switches the model (and at quit):
/// the reply then ends as stopped instead of looking like a crash, which used to restart the model
/// the user had just unloaded.
pub fn stop_all(state: &AppState) {
    for c in state.generations.lock().values() {
        c.store(true, Ordering::Relaxed);
    }
}

/// A message sent while the chat was answering: it reaches the model at its next step (`run_turn` takes it
/// between tool rounds) or starts the next turn when the reply ends.
pub struct Queued {
    pub text: String,
    pub think: bool,
    pub web: bool,
    pub attachments: Vec<Attachment>,
    /// see `SendOpts::restore`
    pub restore: bool,
}

/// A message that never got into the chat (an image the model can't see, an unreadable file, a stopped queue). It goes
/// back to the window's message box; one sent from the web page leaves a note in the chat, when it failed.
fn give_back(app: &AppHandle, state: &AppState, chat_id: &str, text: &str, attachments: &[Attachment], restore: bool, error: Option<&str>) {
    if let Some(e) = error {
        state.log(format!("[chat] a message was not sent: {e}"));
    }
    if restore {
        emit(app, chat_id, "unsent", json!({"text": text, "attachments": attachments, "error": error}));
    } else if let Some(e) = error {
        if let Ok(m) = state.db.add_message(chat_id, "event", "", "", &json!({"kind": "error", "unsent": true, "error": e})) {
            emit(app, chat_id, "message", json!({"message": m}));
        }
    }
}

/// Tells the window which messages wait in a chat's queue (shown under the reply until the model takes them).
fn emit_queue(app: &AppHandle, state: &AppState, chat_id: &str) {
    let texts: Vec<String> = state.queued.lock().get(chat_id).map(|q| q.iter().map(|m| m.text.clone()).collect()).unwrap_or_default();
    emit(app, chat_id, "queue", json!({"messages": texts}));
}

/// Takes the messages queued for a chat and stores them as user messages (the model sees them in its next
/// request). Returns how many were stored; one that can't be goes back to the user.
async fn take_queued(app: &AppHandle, state: &AppState, chat_id: &str, project: Option<&Project>) -> Result<usize> {
    let q = state.queued.lock().remove(chat_id).unwrap_or_default();
    let (any, mut n) = (!q.is_empty(), 0);
    for m in q {
        match store_user(app, state, chat_id, project, &m.text, &m.attachments, None, false).await {
            Ok(_) => n += 1,
            Err(e) => give_back(app, state, chat_id, &m.text, &m.attachments, m.restore, Some(&e.to_string())),
        }
    }
    if any {
        emit_queue(app, state, chat_id);
    }
    Ok(n)
}

/// Brings the chat model back when none is loaded (idle unload, unloaded by hand, stepped aside for an image), or
/// waits for one that is loading. The user's message is already in the chat while this runs.
async fn ensure_model(app: &AppHandle, state: &AppState, chat_id: &str, cancel: &AtomicBool) -> Result<()> {
    let chat = state.db.chat(chat_id)?;
    // another chat's picture is being made and the chat model stepped aside for it: loading it now would take the
    // GPU memory away from the image
    let painting = || !state.info.read().image_model.is_empty() && state.llm_url().is_none() && !loading(state);
    if painting() {
        emit(app, chat_id, "notice", json!({"key": "painting"}));
        while painting() && !cancel.load(Ordering::Relaxed) {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }
    if loading(state) {
        emit(app, chat_id, "notice", json!({"key": "waitingForModel"}));
        for _ in 0..2400 {
            if !loading(state) || cancel.load(Ordering::Relaxed) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(()); // (the turn sees the stop itself)
    }
    if state.llm_url().is_some() {
        // a new context size (or KV cache, MoE layers) applies from this message: load the model again with it,
        // unless another chat is answering right now (then it waits for a later message)
        let need = chat.as_ref().and_then(|c| reload_for(state, c));
        let model = state.info.read().model.clone();
        if let (Some(min), Some(m)) = (need, model) {
            if state.generations.lock().len() <= 1 {
                emit(app, chat_id, "notice", json!({"key": "resizing"}));
                crate::server::start_llm_with(app, &m, min).await.map_err(|e| anyhow!("The model could not be loaded again: {e}"))?;
            }
        }
        return Ok(());
    }
    let last = state.settings.read().last_model.clone().filter(|m| state.paths.models.join(m).exists());
    let m = last.ok_or_else(|| anyhow!("No model is loaded yet. Open Models and load one."))?;
    emit(app, chat_id, "notice", json!({"key": "reloading"}));
    // (a chat limit above the engine's size and the last window is asked for right away)
    let (size, last) = { let s = state.settings.read(); (s.ctx_size, s.last_n_ctx) };
    let min = chat.as_ref().map(|c| c.ctx_limit).filter(|&l| l > size && l > last).unwrap_or(0);
    crate::server::start_llm_with(app, &m, min).await.map_err(|e| anyhow!("The model could not be loaded: {e}"))?;
    if state.llm_url().is_none() {
        return Err(anyhow!("The model did not load: {}", state.info.read().message));
    }
    Ok(())
}

fn loading(state: &AppState) -> bool {
    matches!(state.info.read().state.as_str(), "starting" | "runtime")
}

/// Stores one user message (attachments, project retrieval, research flag) and shows it; names a new chat
/// from it. Returns the text the model will get (for the context estimate).
#[allow(clippy::too_many_arguments)]
async fn store_user(app: &AppHandle, state: &AppState, chat_id: &str, project: Option<&Project>, text: &str, attachments: &[Attachment], keep: Option<&Value>, research: bool) -> Result<String> {
    // attachments: the ones carried over from the message being regenerated / edited, plus new ones
    let mut meta = json!({});
    if let Some(k) = keep {
        for key in ["images", "files", "attached"] {
            if !k[key].is_null() {
                meta[key] = k[key].clone();
            }
        }
    }
    take_attachments(state, attachments, &mut meta)?;
    let full = format!("{}{}", text, meta["attached"].as_str().unwrap_or(""));
    if meta["attached"].is_string() {
        meta["prompt_content"] = json!(full);
    }
    // auto-retrieval for project chats
    if let Some(p) = project {
        crate::rag::freshen(app, p).await;
        if let Ok(mut hits) = crate::rag::search(app, &p.id, text, 8).await {
            // a small part of the window, and nothing the conversation already holds: the model has the map and can read more
            let window = state.db.chat(chat_id)?.map(|c| known_budget(state, &c)).unwrap_or(0).max(4096) as usize;
            let mut room = (window / 12 * 3).min(7000);
            let earlier: Vec<String> = state.db.messages(chat_id)?.iter().filter(|m| m.role == "user" && !m.compressed).filter_map(|m| m.meta["prompt_content"].as_str().map(str::to_string)).collect();
            let mut ctx = String::new();
            hits.retain(|h| {
                let t = h.text.trim_end();
                if t.len() > room || earlier.iter().any(|e| e.contains(t)) {
                    return false;
                }
                room -= t.len();
                ctx.push_str(&format!("\n--- {}:{}-{} ---\n{t}\n", h.path, h.line_start, h.line_end));
                true
            });
            if !hits.is_empty() {
                meta["prompt_content"] = json!(format!("{}\n\n<retrieved_context note=\"auto-retrieved excerpts from the project, may be partial\">{}</retrieved_context>", full, ctx));
                meta["retrieved"] = json!(hits.iter().map(|h| json!({"path": h.path, "lines": format!("{}-{}", h.line_start, h.line_end)})).collect::<Vec<_>>());
            }
        }
    }
    if research {
        meta["research"] = json!(true);
    }
    let user = state.db.add_message(chat_id, "user", text, "", &meta)?;
    emit(app, chat_id, "message", json!({"message": user}));
    // a name right away; the model's title replaces it when the reply is done
    if let Some(c) = state.db.chat(chat_id)? {
        if DEFAULT_TITLES.contains(&c.title.as_str()) {
            if let Some(t) = quick_title(text) {
                state.db.rename_chat(chat_id, &t)?;
                state.provisional_titles.lock().insert(chat_id.to_string());
                emit(app, chat_id, "title", json!({"title": t}));
            }
        }
    }
    Ok(meta["prompt_content"].as_str().unwrap_or(text).to_string())
}

/// Full user turn: store and show the message at once, load the model if it isn't (the message stays in view
/// meanwhile), compress first if it would not fit, run the assistant (tool loop or deep research), then title +
/// post-turn compression. A message sent while the chat is answering is queued instead: the model takes it at
/// its next step, or it starts the next turn. Progress reaches the UI only through `chat-event`s.
pub async fn send(app: AppHandle, opts: SendOpts) -> Result<()> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    // busy: queue it (checked under the same lock that ends a turn, so a message can't slip between)
    {
        let g = state.generations.lock();
        if g.contains_key(&opts.chat_id) {
            if opts.research || opts.keep.is_some() {
                drop(g);
                return report(&app, &opts.chat_id, Err(anyhow!("This chat is still answering. Wait for the reply or stop it first.")));
            }
            state.queued.lock().entry(opts.chat_id.clone()).or_default().push(Queued { text: opts.text.clone(), think: opts.think, web: opts.web, attachments: opts.attachments.clone(), restore: opts.restore });
            drop(g);
            emit_queue(&app, &state, &opts.chat_id);
            return Ok(());
        }
    }
    let start = (|| {
        let chat = state.db.chat(&opts.chat_id)?.ok_or_else(|| anyhow!("chat not found"))?;
        let project = state.db.chat_project(&chat)?;
        let cancel = register_cancel(&state, &chat.id)?;
        Ok((chat, project, cancel))
    })();
    let (chat, project, cancel) = report(&app, &opts.chat_id, start)?;
    emit(&app, &chat.id, "busy", json!({"busy": true}));

    let mut first = Some(opts);
    let result = loop {
        let turn = async {
            let research = first.as_ref().is_some_and(|o| o.research);
            let (think, web) = first
                .as_ref()
                .map(|o| (o.think, o.web))
                // (queued messages: the switches as they were when the last one was sent)
                .or_else(|| state.queued.lock().get(&chat.id).and_then(|q| q.last()).map(|q| (q.think, q.web)))
                .unwrap_or((state.settings.read().thinking, false));
            // the message (or the queued ones) first: it shows at once, also while the model loads
            let incoming = match first.take() {
                Some(o) => {
                    if let Err(e) = store_user(&app, &state, &chat.id, project.as_ref(), &o.text, &o.attachments, o.keep.as_ref(), o.research).await {
                        // (no error card: its "Try again" would answer the question before this one again)
                        give_back(&app, &state, &chat.id, &o.text, &o.attachments, o.restore, Some(&e.to_string()));
                        return Ok(false);
                    }
                    Some(o.text)
                }
                None => {
                    if take_queued(&app, &state, &chat.id, project.as_ref()).await? == 0 {
                        return Ok(false);
                    }
                    None
                }
            };
            ensure_model(&app, &state, &chat.id, &cancel).await?;
            match incoming {
                Some(text) if research => crate::research::run(&app, &chat.id, &text, think, &cancel).await?,
                _ => run_turn(&app, &chat.id, project.as_ref(), think, web, &cancel).await?,
            }
            Ok::<bool, anyhow::Error>(true)
        }
        .await;
        if let Err(e) = &turn {
            // the error stays in the chat (with a way to try again): a corner message alone was easy to miss, and
            // the turn then looked as if it had just stopped
            state.log(format!("[chat] the reply failed: {e}"));
            match state.db.add_message(&chat.id, "event", "", "", &json!({"kind": "error", "error": e.to_string()})) {
                Ok(m) => emit(&app, &chat.id, "message", json!({"message": m})),
                Err(_) => emit(&app, &chat.id, "error", json!({"error": e.to_string()})),
            }
        }
        // follow-ups: title + compression (only after a reply that worked, with the model still there)
        if !cancel.load(Ordering::Relaxed) && matches!(turn, Ok(true)) && state.llm_url().is_some() {
            if let Ok(Some(c)) = state.db.chat(&chat.id) {
                let provisional = state.provisional_titles.lock().remove(&chat.id);
                if provisional || DEFAULT_TITLES.contains(&c.title.as_str()) {
                    let _ = make_title(&app, &c).await;
                }
                // (no `?` here: leaving early would keep the chat marked busy for good)
                let c = state.db.chat(&chat.id).ok().flatten().unwrap_or(c);
                let compress_at = state.settings.read().compress_at;
                if c.ctx_used as f32 > budget(&state, &c) as f32 * compress_at {
                    if let Err(e) = compress(&app, &chat.id, &cancel, false, None).await {
                        state.log(format!("[chat] compressing failed: {e}"));
                    }
                }
            }
        }
        // messages queued meanwhile start the next turn; otherwise the chat is free again (both under the
        // generations lock, so nothing queued in between is lost). A stop or an error gives the queue back.
        let dropped = {
            let mut g = state.generations.lock();
            let stopped = cancel.load(Ordering::Relaxed) || turn.is_err();
            let waiting = state.queued.lock().get(&chat.id).is_some_and(|q| !q.is_empty());
            if waiting && !stopped {
                None
            } else {
                g.remove(&chat.id);
                Some(state.queued.lock().remove(&chat.id).unwrap_or_default())
            }
        };
        if let Some(dropped) = dropped {
            let why = turn.is_err().then_some("The reply before it stopped with an error, so this message was not sent.");
            for q in dropped {
                give_back(&app, &state, &chat.id, &q.text, &q.attachments, q.restore, why);
            }
            break turn;
        }
    };
    emit_queue(&app, &state, &chat.id);
    state.live.lock().remove(&chat.id);
    state.provisional_titles.lock().remove(&chat.id);
    emit(&app, &chat.id, "busy", json!({"busy": false}));
    if !cancel.load(Ordering::Relaxed) && !matches!(result, Ok(false)) {
        let _ = app.emit("reply-finished", json!({"chat_id": chat.id}));
    }
    result.map(|_| ())
}

/// A name for a chat from its first message, set the moment it is sent (the model's title replaces it
/// when the reply is done): the first line without links, Markdown and greetings, at most ~48 chars.
pub fn quick_title(text: &str) -> Option<String> {
    static LINK: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let link = LINK.get_or_init(|| regex::Regex::new(r"(?i)https?://\S+").expect("link regex"));
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = link.replace_all(line, "");
    let mut s: String = line.chars().filter(|c| !matches!(c, '#' | '*' | '`' | '>' | '_')).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    // greetings and politeness carry no topic
    const FILLER: &[&str] = &[
        "hey", "hi", "hello", "please", "pls", "so", "ok", "okay", "can you", "could you", "would you", "i want you to",
        "i need you to", "salut", "bună", "buna", "te rog", "poți să", "poti sa", "vreau să", "vreau sa",
    ];
    loop {
        let lower = s.to_lowercase();
        let Some(f) = FILLER.iter().find(|f| lower.starts_with(*f) && lower[f.len()..].starts_with([' ', ',', '!', '.', ':'])) else { break };
        // (checked slice: lowercasing can change a character's byte length)
        let Some(rest) = s.get(f.len()..) else { break };
        s = rest.trim_start_matches([' ', ',', '!', '.', ':']).to_string();
    }
    let s = s.trim().trim_end_matches(['?', '.', '!', ':', ',']).trim().to_string();
    if s.chars().count() < 3 {
        return None;
    }
    let mut t = if s.chars().count() <= 48 {
        s
    } else {
        let cut: String = s.chars().take(48).collect();
        let at = cut.rfind(' ').filter(|&i| i > 20).unwrap_or(cut.len());
        format!("{}…", cut[..at].trim_end_matches([',', ';', ':', ' ']))
    };
    if let Some(first) = t.chars().next() {
        t = first.to_uppercase().collect::<String>() + &t[first.len_utf8()..];
    }
    Some(t)
}

/// Deletes a message and everything after it. A summary made inside a deleted turn goes too, and what it stood
/// for from before that turn counts again.
pub fn truncate(state: &AppState, chat_id: &str, seq: i64) -> Result<()> {
    let first = state.db.messages(chat_id)?.into_iter().find(|m| m.seq >= seq && m.role == "event" && m.meta["prev_summary"].is_string());
    state.db.truncate_from(chat_id, seq)?;
    if let Some(m) = first {
        state.db.set_summary(chat_id, m.meta["prev_summary"].as_str().unwrap_or(""))?;
        state.db.uncompress_from(chat_id, m.meta["from_seq"].as_i64().unwrap_or(i64::MAX))?;
    }
    Ok(())
}

/// The pictures (data/attachments) these messages show or carry.
pub fn image_files(msgs: &[Message]) -> Vec<String> {
    let mut out = Vec::new();
    for m in msgs {
        let d = &m.meta["display"];
        let lists = [&m.meta["images"], &d["images"]].into_iter().filter_map(Value::as_array).flatten();
        out.extend(lists.chain([d]).filter_map(|x| x["file"].as_str()).filter(|f| !f.contains(['/', '\\'])).map(str::to_string));
    }
    out.sort();
    out.dedup();
    out
}

/// Removes pictures no message needs any more (after their messages were deleted).
pub fn drop_files(state: &AppState, files: Vec<String>) {
    for f in state.db.unused_files(files).unwrap_or_default() {
        let _ = std::fs::remove_file(state.paths.attachments.join(f));
    }
}

pub async fn regenerate(app: AppHandle, chat_id: String, think: bool, web: bool) -> Result<()> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let prepared = (|| {
        // (checked before the answer is deleted: send would refuse a busy chat only afterwards)
        if state.generations.lock().contains_key(&chat_id) {
            return Err(anyhow!("This chat is still answering. Wait for the reply or stop it first."));
        }
        let msgs = state.db.messages(&chat_id)?;
        let last_user = msgs.iter().rev().find(|m| m.role == "user").ok_or_else(|| anyhow!("nothing to regenerate"))?;
        let research = last_user.meta["research"].as_bool().unwrap_or(false);
        let text = last_user.content.clone();
        let keep = last_user.meta.clone();
        truncate(&state, &chat_id, last_user.seq)?;
        Ok((text, research, keep))
    })();
    let (text, research, keep) = report(&app, &chat_id, prepared)?;
    send(app, SendOpts { chat_id, text, think, web, research, attachments: vec![], keep: Some(keep), restore: false }).await
}

/// Streams one assistant message: emits deltas to the UI and persists it.
pub async fn stream_assistant(
    app: &AppHandle,
    chat_id: &str,
    body: Value,
    cancel: &AtomicBool,
    extra_meta: Value,
) -> Result<(Message, StreamResult)> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let temp_id = crate::state::new_id();
    state.live.lock().insert(chat_id.to_string(), LiveReply { temp_id: temp_id.clone(), ..Default::default() });
    emit(app, chat_id, "assistant_start", json!({"temp_id": temp_id}));
    let started = Instant::now();
    let mut pend_c = String::new();
    let mut pend_r = String::new();
    let mut last_flush = Instant::now();
    let (mut think_from, mut think_to): (Option<Instant>, Option<Instant>) = (None, None);
    // the UI gets deltas; the snapshot (`state.live`) gets the same text, for a chat opened mid-reply
    let flush = |c: &str, r: &str| {
        if let Some(l) = state.live.lock().get_mut(chat_id) {
            l.content.push_str(c);
            l.reasoning.push_str(r);
        }
        emit(app, chat_id, "delta", json!({"temp_id": temp_id, "content": c, "reasoning": r}));
    };
    let r = llm::stream_chat(&state, body, cancel, |d| {
        match &d {
            Delta::Reasoning(_) => {
                think_from.get_or_insert_with(Instant::now);
            }
            Delta::Content(_) | Delta::Tool { .. } if think_from.is_some() => {
                think_to.get_or_insert_with(Instant::now);
            }
            _ => {}
        }
        match d {
            Delta::Content(s) => pend_c.push_str(s),
            Delta::Reasoning(s) => pend_r.push_str(s),
            Delta::Tool { index, name } => emit(app, chat_id, "tool_pending", json!({"temp_id": temp_id, "index": index, "name": name})),
            Delta::Progress { tps, tokens } => {
                if let Some(l) = state.live.lock().get_mut(chat_id) {
                    l.tps = tps;
                    l.tokens = tokens;
                }
                emit(app, chat_id, "progress", json!({"temp_id": temp_id, "tps": tps, "tokens": tokens}))
            }
        }
        if last_flush.elapsed().as_millis() >= 33 && (!pend_c.is_empty() || !pend_r.is_empty()) {
            flush(&pend_c, &pend_r);
            pend_c.clear();
            pend_r.clear();
            last_flush = Instant::now();
        }
    })
    .await;
    if !pend_c.is_empty() || !pend_r.is_empty() {
        flush(&pend_c, &pend_r);
    }
    state.live.lock().remove(chat_id);
    let r = match r {
        Ok(r) => r,
        Err(e) => {
            emit(app, chat_id, "assistant_failed", json!({"temp_id": temp_id}));
            return Err(e);
        }
    };
    let model = state.info.read().model.clone().unwrap_or_default();
    let mut meta = json!({
        "tool_calls": r.tool_calls.iter().map(|t| json!({"id": t.id, "name": t.name, "arguments": t.arguments})).collect::<Vec<_>>(),
        "tps": r.tps,
        "tokens": r.completion_tokens,
        "prompt_tokens": r.prompt_tokens,
        "cached_tokens": r.cached_tokens,
        "prompt_tps": r.prompt_tps,
        "prompt_evaluated": r.prompt_evaluated,
        "ctx": r.prompt_tokens + kept_tokens(&r),
        "think_s": think_from.map(|a| think_to.unwrap_or_else(Instant::now).duration_since(a).as_secs().max(1)),
        "model": model,
        "elapsed_ms": started.elapsed().as_millis() as u64,
        "cancelled": r.cancelled,
        "finish": r.finish_reason,
    });
    if let (Some(m), Some(extra)) = (meta.as_object_mut(), extra_meta.as_object()) {
        for (k, v) in extra {
            m.insert(k.clone(), v.clone());
        }
    }
    let msg = state.db.add_message(chat_id, "assistant", &r.content, &r.reasoning, &meta)?;
    if r.prompt_tokens > 0 {
        state.db.set_chat_ctx(chat_id, r.prompt_tokens + kept_tokens(&r))?;
    }
    if r.completion_tokens > 8 && !model.is_empty() {
        let _ = state.db.add_stat(&model, r.tps, r.completion_tokens);
    }
    let chat = state.db.chat(chat_id)?;
    let b = chat.as_ref().map(|c| budget(&state, c)).unwrap_or(0);
    emit(app, chat_id, "assistant_done", json!({"temp_id": temp_id, "message": msg, "ctx_used": if r.prompt_tokens > 0 { Some(r.prompt_tokens + kept_tokens(&r)) } else { None }, "ctx_budget": b}));
    Ok((msg, r))
}

/// Sampling settings (Qwen-recommended top_k/min_p) and the per-request thinking switch. A chat's
/// assistant may set its own temperature.
pub fn gen_params_for(state: &AppState, chat: &Chat, think: bool) -> Value {
    let mut p = gen_params(state, think);
    if let Some(t) = chat_assistant(state, chat).and_then(|a| a.temperature) {
        p["temperature"] = json!(if think { t.clamp(0.5, 0.7) } else { t.clamp(0.0, 2.0) });
    }
    p
}

pub fn gen_params(state: &AppState, think: bool) -> Value {
    let s = state.settings.read();
    json!({
        "temperature": if think { s.temperature.clamp(0.5, 0.7) } else { s.temperature },
        "top_p": s.top_p,
        "top_k": 20,
        "min_p": 0.0,
        "chat_template_kwargs": {"enable_thinking": think},
    })
}

/// Conservative token estimate for context fitting (code tokenises denser than prose).
fn est_tokens(chars: usize) -> u32 {
    (chars as f32 / 3.0).ceil() as u32
}

/// The tokens of a reply that later prompts carry: its text and tool calls. The thinking is never sent again, so
/// counting it made the chat look full (and compressed it) long before it was.
fn kept_tokens(r: &StreamResult) -> u32 {
    let kept = r.content.len() + r.tool_calls.iter().map(|t| t.name.len() + t.arguments.len()).sum::<usize>();
    let all = kept + r.reasoning.len();
    if all == 0 { 0 } else { (r.completion_tokens as f64 * kept as f64 / all as f64).ceil() as u32 }
}

/// Characters per token in this chat, measured by the server on its last request (3.0 until there is one).
fn chars_per_token(state: &AppState, chat_id: &str) -> f32 {
    let msgs = state.db.messages(chat_id).unwrap_or_default();
    msgs.iter()
        .rev()
        .filter(|m| m.role == "assistant")
        .find_map(|m| Some((m.meta["prompt_chars"].as_f64()?, m.meta["prompt_tokens"].as_f64().filter(|t| *t > 200.0)?)))
        .map(|(c, t)| ((c / t) as f32 * 0.97).clamp(2.0, 4.5))
        .unwrap_or(3.0)
}

/// Characters of a request: messages (an image counts as ~1000 tokens) + tool definitions.
fn prompt_chars(messages: &[Value], defs: &[Value]) -> Result<usize> {
    Ok(llm::without_images(&serde_json::to_string(messages)?).len() + serde_json::to_string(defs)?.len())
}

/// Tokens always left for the reply; with less, a reply is mostly cut off.
const MIN_REPLY: u32 = 1024;

/// Room kept free for the next reply (thinking included): a quarter of the window, at most ~10k.
fn reply_reserve(budget: u32) -> u32 {
    (budget / 4).clamp(MIN_REPLY.min(budget / 2), 10_240)
}

/// (`max_tokens`, thinking tokens) for a request whose prompt takes `prompt` tokens. Thinking gets a part of the
/// room that is really there: with a fixed 8192 it alone could fill an 8k window, which was then compressed, filled
/// again, and so on without ever answering.
fn reply_limits(budget: u32, prompt: u32) -> (u32, u32) {
    let out = budget.saturating_sub(prompt).max(MIN_REPLY);
    (out, (out * 3 / 5).min(8192))
}

/// Estimated prompt size of the next request (messages + tool definitions).
fn prompt_estimate(state: &AppState, chat: &Chat, project: Option<&Project>, web: bool, defs: &[Value]) -> Result<u32> {
    let msgs = build_messages(state, chat, project, web)?;
    Ok((prompt_chars(&msgs, defs)? as f32 / chars_per_token(state, &chat.id)).ceil() as u32)
}

/// Keeps long tool sessions inside the window. Compression only summarises *earlier* turns, so a
/// single long turn (an audit reading dozens of files) would otherwise grow until llama-server
/// rejects it. When the prompt passes `high` × budget, the oldest tool results (all but the last
/// `keep`) are replaced by a one-line stub until it is under `low` × budget. The original stays in
/// `meta.full` for the UI; the stub is stored, so later prompts stay byte-stable for the cache.
fn fit_context(state: &AppState, chat_id: &str, project: Option<&Project>, web: bool, defs: &[Value], (high, low, keep): (f32, f32, usize)) -> Result<u32> {
    let chat = state.db.chat(chat_id)?.ok_or_else(|| anyhow!("chat deleted"))?;
    let b = budget(state, &chat) as f32;
    let mut est = prompt_estimate(state, &chat, project, web, defs)?;
    if (est as f32) <= b * high {
        return Ok(est);
    }
    let msgs = state.db.messages(chat_id)?;
    let tools_live: Vec<&Message> = msgs.iter().filter(|m| !m.compressed && m.role == "tool").collect();
    // oldest first, sparing the last `keep` results; if that is not enough (a few huge reads in a
    // small window), continue into them too, always sparing the newest one
    let n_tools = tools_live.len();
    let order = (0..n_tools.saturating_sub(keep)).chain(n_tools.saturating_sub(keep)..n_tools.saturating_sub(1));
    let mut pruned = 0;
    for m in order.map(|i| tools_live[i]) {
        if (est as f32) <= b * low {
            break;
        }
        if m.meta["pruned"].as_bool().unwrap_or(false) || m.content.len() < 400 {
            continue;
        }
        let name = m.meta["name"].as_str().unwrap_or("tool");
        let args: Value = serde_json::from_str(m.meta["arguments"].as_str().unwrap_or("{}")).unwrap_or_default();
        let what = ["path", "pattern", "name", "query", "command", "url"].iter().find_map(|k| args[*k].as_str()).unwrap_or("");
        let stub = format!("[{name}({what}) output removed to save context ({} chars). You already used it above; call the tool again if you need it.]", m.content.len());
        let mut meta = m.meta.clone();
        meta["pruned"] = json!(true);
        meta["full"] = json!(m.content);
        state.db.update_message(&m.id, &stub, &m.reasoning, &meta)?;
        est = est.saturating_sub(est_tokens(m.content.len())) + est_tokens(stub.len());
        pruned += 1;
    }
    if pruned > 0 {
        state.log(format!("context: pruned {pruned} old tool results, ~{est} tokens of {b}"));
        let chat = state.db.chat(chat_id)?.ok_or_else(|| anyhow!("chat deleted"))?;
        est = prompt_estimate(state, &chat, project, web, defs)?;
    }
    Ok(est)
}

/// Makes the next request fit with room for its reply, and returns its estimated prompt size. Old tool results go
/// first (free and instant), then a summary, also of the finished steps of the running turn. `floor` is what the
/// last summary of this turn got it down to: another one waits until the prompt has really grown again.
async fn make_room(app: &AppHandle, chat_id: &str, project: Option<&Project>, web: bool, defs: &[Value], cancel: &AtomicBool, floor: &mut u32) -> Result<u32> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let get = || state.db.chat(chat_id)?.ok_or_else(|| anyhow!("chat deleted"));
    let chat = get()?;
    let b = budget(&state, &chat);
    let limit = b - reply_reserve(b);
    let high = limit as f32 / b as f32;
    let mut est = fit_context(&state, chat_id, project, web, defs, (high, 0.5, 4))?;
    if est > limit && est as f32 > *floor as f32 * 1.15 && !cancel.load(Ordering::Relaxed) {
        match compress(app, chat_id, cancel, true, Some(est)).await {
            Ok(_) => {}
            Err(e) => state.log(format!("[chat] compressing failed: {e}")),
        }
        est = prompt_estimate(&state, &get()?, project, web, defs)?;
        if est > limit {
            est = fit_context(&state, chat_id, project, web, defs, (high, 0.5, 1))?;
        }
        *floor = est;
        state.log(format!("[chat] made room: ~{est} of {b} tokens"));
    }
    Ok(est)
}

/// The next request of a turn: the conversation, the tools, and how much the reply may take.
fn request(state: &AppState, chat_id: &str, project: Option<&Project>, web: bool, defs: &[Value], think: bool, est: u32) -> Result<Value> {
    let chat = state.db.chat(chat_id)?.ok_or_else(|| anyhow!("chat deleted"))?;
    let mut body = gen_params_for(state, &chat, think);
    let (out, thinking) = reply_limits(budget(state, &chat), est);
    body["max_tokens"] = json!(out);
    if think {
        body["thinking_budget_tokens"] = json!(thinking);
    }
    body["messages"] = json!(build_messages(state, &chat, project, web)?);
    if !defs.is_empty() {
        body["tools"] = json!(defs);
    }
    Ok(body)
}

/// What `chars_per_token` measures by: the size of the request, kept with the reply.
fn sized(body: &Value) -> Value {
    let empty = vec![];
    let n = prompt_chars(body["messages"].as_array().unwrap_or(&empty), body["tools"].as_array().unwrap_or(&empty)).unwrap_or(0);
    json!({"prompt_chars": n})
}

/// Cuts a tool result down to `max_tokens`, keeping the start and the end, and tells the model how
/// to get the rest instead of overflowing the window.
fn clip_tool_output(content: &str, max_tokens: u32) -> String {
    let max_chars = (max_tokens as usize) * 3;
    if content.len() <= max_chars {
        return content.to_string();
    }
    let head = content.floor_char_boundary(max_chars * 4 / 5);
    let tail = content.ceil_char_boundary(content.len() - max_chars / 5);
    format!(
        "{}\n\n[… {} characters cut to fit the context window. Ask for less at once: a line range with read_file, a narrower path/glob, or audit_code for large reviews …]\n\n{}",
        &content[..head],
        tail - head,
        &content[tail..]
    )
}

fn is_context_overflow(e: &anyhow::Error) -> bool {
    let s = e.to_string().to_lowercase();
    s.contains("context") && (s.contains("exceed") || s.contains("too long") || s.contains("size") || s.contains("n_ctx"))
}

/// Model rounds one user message may take (each round: a reply that may call tools).
const MAX_ROUNDS: usize = 40;
/// Rounds before the limit at which the model is told to wrap up.
const WRAP_UP_AT: usize = 5;
const _: () = assert!(WRAP_UP_AT < MAX_ROUNDS);

/// Told to the model with the last tool results when few rounds are left.
fn rounds_left_note(left: usize) -> String {
    format!("\n\n[Lumen: {left} tool rounds left for this request. Stop exploring soon and give the user your answer.]")
}

/// The one-off instruction for the final round once all rounds are used (not stored in the chat).
const ANSWER_NOW: &str = "[Lumen: you have used all the tool rounds for this request, so tools are switched off now. \
Answer the user's request now from what you have found so far. Say briefly what you could not check yet, \
so the user can ask you to continue.]";

/// Assistant loop: stream a reply; if it requested tools, execute them, store the results and ask
/// again (at most `MAX_ROUNDS`). Mid-loop it keeps long tool sessions inside the window. A turn always
/// ends with an answer: when the rounds run out, a last round without tools makes the model reply
/// (before, the loop just stopped after the last tool result - the user saw reasoning and no answer).
async fn run_turn(app: &AppHandle, chat_id: &str, project: Option<&Project>, mut think: bool, web: bool, cancel: &AtomicBool) -> Result<()> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let mut defs = tools::definitions(project.is_some(), web);
    defs.extend(crate::mcp::definitions(app).await);
    let ctx = ToolCtx { app, project, chat_id, cancel, web };
    let mut answered = false;
    let mut image_done = false;
    let mut floor = 0;
    if let (Some(p), Some(c)) = (project, state.db.chat(chat_id)?) {
        crate::map::prepare(&state, chat_id, p, budget(&state, &c), false).await;
    }
    for round in 0..MAX_ROUNDS {
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        // what the user sent while the model was working reaches it now, between steps (like Claude)
        if round > 0 {
            take_queued(app, &state, chat_id, project).await?;
        }
        let est = make_room(app, chat_id, project, web, &defs, cancel, &mut floor).await?;
        let mut body = request(&state, chat_id, project, web, &defs, think, est)?;
        let (_msg, r) = match stream_assistant(app, chat_id, body.clone(), cancel, sized(&body)).await {
            Ok(x) => x,
            // stopped (Stop, unload, model switch, quit): the server may be gone already, so the request
            // fails before it sees the stop - that's the stop, not a crash to recover from
            Err(e) if cancel.load(Ordering::Relaxed) => {
                state.log(format!("[lumen] reply stopped ({e})"));
                break;
            }
            Err(e) if is_context_overflow(&e) => {
                // the estimate was off: drop everything but the latest tool result, summarise the earlier
                // turns too (long conversations overflow without any tool output), and try once more
                state.log(format!("context overflow, shrinking the prompt and retrying: {e}"));
                fit_context(&state, chat_id, project, web, &defs, (0.0, 0.3, 1))?;
                compress(app, chat_id, cancel, true, None).await?;
                let chat = state.db.chat(chat_id)?.ok_or_else(|| anyhow!("chat deleted"))?;
                let est = prompt_estimate(&state, &chat, project, web, &defs)?;
                floor = est;
                body = request(&state, chat_id, project, web, &defs, think, est)?;
                let size = sized(&body);
                stream_assistant(app, chat_id, body, cancel, size).await.map_err(|e| {
                    if is_context_overflow(&e) {
                        anyhow!("This turn no longer fits in the model's context window. Start a new chat, raise the context size in Settings, or ask for a smaller part (a folder) to be reviewed with audit_code.")
                    } else {
                        e
                    }
                })?
            }
            Err(e) if llm::is_connection_error(&e) && !cancel.load(Ordering::Relaxed) => {
                // llama-server died or dropped the connection (e.g. after a long audit): bring it back and retry
                state.log(format!("lost the connection to llama-server: {e}"));
                emit(app, chat_id, "notice", json!({"key": "serverRestarting"}));
                crate::server::recover(app).await.map_err(|re| anyhow!("The model server stopped and could not be restarted: {re}"))?;
                let size = sized(&body);
                stream_assistant(app, chat_id, body, cancel, size)
                    .await
                    .map_err(|e2| if llm::is_connection_error(&e2) { anyhow!("The model server stopped again while answering. Its last output is in LumenData\\logs\\lumen.log (Settings → Server logs). Try a smaller request, a smaller context size, or another model.") } else { e2 })?
            }
            Err(e) => return Err(e),
        };
        // the thinking took all the room and nothing came out: once more, straight to the point
        if !r.cancelled && think && r.tool_calls.is_empty() && r.content.trim().is_empty() {
            state.log(format!("[chat] the reply ended while thinking ({}): trying again without thinking", r.finish_reason));
            think = false;
            continue;
        }
        if r.cancelled || r.tool_calls.is_empty() {
            // (a reply with reasoning but no text and no tool calls is no answer either)
            answered = r.cancelled || !r.content.trim().is_empty();
            break;
        }
        let left = MAX_ROUNDS - round - 1;
        // room left for this round's results, shared between the calls
        let b = budget(&state, &state.db.chat(chat_id)?.ok_or_else(|| anyhow!("chat deleted"))?);
        let mut used = (r.prompt_tokens + kept_tokens(&r)).max(1);
        let n_calls = r.tool_calls.len() as u32;
        for (i, tc) in r.tool_calls.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let running = json!({"id": tc.id, "name": tc.name, "arguments": tc.arguments});
            state.live.lock().insert(chat_id.to_string(), LiveReply { tool: Some(running.clone()), ..Default::default() });
            emit(app, chat_id, "tool_start", running);
            let out = tools::run(&ctx, &tc.id, &tc.name, &tc.arguments).await;
            let free = b - reply_reserve(b);
            let share = free.saturating_sub(used) / (n_calls - i as u32).max(1);
            let mut content = clip_tool_output(&out.content, share.clamp((b / 8).min(1500), 16_000));
            if left == WRAP_UP_AT && i + 1 == r.tool_calls.len() {
                content.push_str(&rounds_left_note(left));
            }
            used += est_tokens(content.len());
            let mut meta = json!({"tool_call_id": tc.id, "name": tc.name, "arguments": tc.arguments, "display": out.display, "ok": out.ok});
            if content.len() < out.content.len() {
                meta["full"] = json!(out.content);
                meta["clipped"] = json!(true);
            }
            let m = state.db.add_message(chat_id, "tool", &content, "", &meta)?;
            state.live.lock().remove(chat_id);
            emit(app, chat_id, "message", json!({"message": m}));
            if tc.name == "generate_image" && out.ok {
                image_done = true;
            }
        }
        // a generated image is the answer: the turn ends with it (the chat model may have stepped aside to
        // make room on the GPU; it comes back with the next message)
        if image_done {
            answered = true;
            break;
        }
    }
    if !answered && !cancel.load(Ordering::Relaxed) {
        state.log(format!("[lumen] the turn ended without an answer (all {MAX_ROUNDS} rounds used, or no text): asking for it without tools"));
        emit(app, chat_id, "notice", json!({"key": "answerNow"}));
        let est = make_room(app, chat_id, project, web, &defs, cancel, &mut floor).await?;
        // (without thinking: what is wanted now is the answer)
        let mut body = request(&state, chat_id, project, web, &defs, false, est)?;
        let messages = body["messages"].as_array().cloned().unwrap_or_default();
        body["messages"] = json!(final_round_messages(messages));
        // the same tool list keeps the prompt prefix (and llama-server's cache) of the earlier rounds;
        // tool_choice "none" plus the note ask for text. (llama-server still parses a tool call the model
        // writes anyway, so the result is checked below.)
        if !defs.is_empty() {
            body["tool_choice"] = json!("none");
        }
        let (_msg, r) = stream_assistant(app, chat_id, body, cancel, json!({"forced_answer": true})).await?;
        if r.content.trim().is_empty() && !r.cancelled {
            return Err(anyhow!(
                "The model kept using tools instead of answering ({MAX_ROUNDS} rounds). Ask it to answer with what it has found so far, or to continue with a narrower part."
            ));
        }
    }
    Ok(())
}

/// The request for the last round: the conversation plus the one-off "answer now" note (not stored,
/// so later prompts stay byte-stable).
fn final_round_messages(mut messages: Vec<Value>) -> Vec<Value> {
    messages.push(json!({"role": "user", "content": ANSWER_NOW}));
    messages
}

async fn make_title(app: &AppHandle, chat: &Chat) -> Result<()> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let msgs = state.db.messages(&chat.id)?;
    let first_user = msgs.iter().find(|m| m.role == "user").map(|m| m.content.clone()).unwrap_or_default();
    let first_ans = msgs.iter().find(|m| m.role == "assistant" && !m.content.is_empty()).map(|m| m.content.clone()).unwrap_or_default();
    if first_user.is_empty() {
        return Ok(());
    }
    let convo = format!(
        "User: {}\n\nAssistant: {}",
        first_user.chars().take(1500).collect::<String>(),
        first_ans.chars().take(800).collect::<String>()
    );
    let t = llm::complete(&state, json!([{"role": "system", "content": prompts::TITLE}, {"role": "user", "content": convo}]), 24, None).await?;
    let t = t.lines().next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'' || c == '*' || c == '#').trim().to_string();
    if !t.is_empty() {
        let t: String = t.chars().take(60).collect();
        state.db.rename_chat(&chat.id, &t)?;
        emit(app, &chat.id, "title", json!({"title": t}));
    }
    Ok(())
}

/// Plain-text transcript line for the compressor (tool output truncated, it is rarely needed verbatim).
fn render_for_summary(m: &Message) -> String {
    match m.role.as_str() {
        "user" => format!("USER: {}", m.content),
        "assistant" => {
            let mut s = format!("ASSISTANT: {}", m.content);
            // (a step of a long turn often has no text at all: what it worked out is at the end of its thinking)
            if m.content.trim().is_empty() && !m.reasoning.trim().is_empty() {
                let r = m.reasoning.trim();
                s.push_str(&format!("(thought) …{}", &r[r.ceil_char_boundary(r.len().saturating_sub(700))..]));
            }
            if let Some(tc) = m.meta["tool_calls"].as_array().filter(|a| !a.is_empty()) {
                let names: Vec<String> = tc
                    .iter()
                    .map(|t| format!("{}({})", t["name"].as_str().unwrap_or(""), t["arguments"].as_str().unwrap_or("").chars().take(200).collect::<String>()))
                    .collect();
                s.push_str(&format!("\n[called tools: {}]", names.join(", ")));
            }
            s
        }
        "tool" => format!("TOOL RESULT ({}): {}", m.meta["name"].as_str().unwrap_or(""), m.meta["full"].as_str().unwrap_or(&m.content).chars().take(1500).collect::<String>()),
        _ => String::new(),
    }
}

/// What a compression would replace by a summary.
#[derive(Debug, PartialEq)]
struct Cut {
    /// everything before this message…
    upto: i64,
    /// …except the running turn's question, which always stays word for word
    keep: Option<i64>,
    tokens: u32,
}

/// Tokens a stored message takes in the prompt (roughly).
fn message_tokens(m: &Message) -> u32 {
    let calls = if m.role == "assistant" { m.meta["tool_calls"].as_array().filter(|a| !a.is_empty()).map(|a| json!(a).to_string().len()).unwrap_or(0) } else { 0 };
    let images = m.meta["images"].as_array().map(Vec::len).unwrap_or(0) * 3600;
    (((m.meta["prompt_content"].as_str().unwrap_or(&m.content).chars().count() + calls + images) as f32) / 3.6).ceil() as u32
}

/// How many tokens of the newest messages stay word for word: half of what the window has left beside the fixed part
/// (instructions, tools, file list: `before` less the messages), at most 30% of it. In an 8k window that fixed part
/// can take 5k; a flat 30% then left the prompt over the limit and nothing was compressed.
fn tail_room(b: u32, before: u32, messages: u32) -> u32 {
    let fixed = before.saturating_sub(messages);
    ((b - reply_reserve(b)).saturating_sub(fixed) / 2).min(b * 3 / 10)
}

/// Where to cut so that at most `tail` tokens stay word for word (or as little as possible). Cuts fall before a
/// question, or `inside` the running turn before one of its steps: a long turn holds nearly everything itself, and
/// summarising only the turns before it freed next to nothing. Tool calls stay with their results. None when it
/// would free less than `min_gain`.
fn plan_cut(live: &[&Message], tail: u32, inside: bool, min_gain: u32) -> Option<Cut> {
    let last_user = live.iter().rposition(|m| m.role == "user")?;
    let sizes: Vec<u32> = live.iter().map(|m| message_tokens(m)).collect();
    if sizes.iter().sum::<u32>() <= tail {
        return None; // (it is all within what stays anyway)
    }
    let mut best = None;
    for i in (1..live.len()).rev() {
        let step = i > last_user;
        let ok = if step { inside && live[i].role == "assistant" && i >= last_user + 2 } else { live[i].role == "user" };
        if !ok {
            continue;
        }
        let kept: u32 = sizes[i..].iter().sum::<u32>() + if step { sizes[last_user] } else { 0 };
        if best.is_some() && kept > tail {
            break;
        }
        best = Some((i, step));
    }
    let (i, step) = best?;
    let tokens = sizes[..i].iter().sum::<u32>() - if step { sizes[last_user] } else { 0 };
    (tokens >= min_gain).then(|| Cut { upto: live[i].seq, keep: step.then(|| live[last_user].seq), tokens })
}

/// Replaces the older part of the chat by a summary; shown in the chat as a progress card. `inside`: also the
/// finished steps of the running turn. `before`: the prompt size now, when it is known better than from the last
/// reply. Returns whether anything was compressed (false: too little to gain).
pub async fn compress(app: &AppHandle, chat_id: &str, cancel: &AtomicBool, inside: bool, before: Option<u32>) -> Result<bool> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let chat = state.db.chat(chat_id)?.ok_or_else(|| anyhow!("chat not found"))?;
    let all = state.db.messages(chat_id)?;
    let live: Vec<&Message> = all.iter().filter(|m| !m.compressed && m.role != "event").collect();
    let b = budget(&state, &chat);
    // the summary's size follows the window: 1400 tokens of it in an 8k window would eat most of the gain
    let target = (b / 10).clamp(400, 1600);
    let before = before.unwrap_or(chat.ctx_used).max(1);
    let Some(cut) = plan_cut(&live, tail_room(b, before, live.iter().map(|m| message_tokens(m)).sum()), inside, target * 3 / 2) else { return Ok(false) };
    let old: Vec<&&Message> = live.iter().filter(|m| m.seq < cut.upto && Some(m.seq) != cut.keep).collect();
    let ev = state.db.add_message(chat_id, "event", "", "", &json!({"kind": "compress", "state": "running", "before": before, "count": old.len()}))?;
    emit(app, chat_id, "message", json!({"message": ev}));

    // map-reduce over parts that fit into ~55% of the window
    let max_chars = ((b as f32 * 0.55) * 3.4) as usize;
    let mut parts: Vec<String> = vec![String::new()];
    for m in &old {
        let r = render_for_summary(m);
        let r: String = r.chars().take(max_chars / 2).collect();
        if parts.last().unwrap().len() + r.len() > max_chars {
            parts.push(String::new());
        }
        let p = parts.last_mut().unwrap();
        p.push_str(&r);
        p.push_str("\n\n");
    }
    let mut summary = chat.summary.clone();
    let system = format!("{}\n\nKeep the whole summary under {} words.", prompts::COMPRESS, target * 6 / 10);
    let n_parts = parts.len();
    for (pi, part) in parts.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut input = String::new();
        if !summary.trim().is_empty() {
            input.push_str("<previous_summary>\n");
            input.push_str(&summary);
            input.push_str("\n</previous_summary>\n\n");
        }
        input.push_str("<conversation>\n");
        input.push_str(part);
        input.push_str("</conversation>");
        let body = json!({
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": input}],
            "max_tokens": target * 3 / 2,
            "temperature": 0.2,
            "chat_template_kwargs": {"enable_thinking": false},
        });
        let ev_id = ev.id.clone();
        let mut last = Instant::now();
        let r = llm::stream_chat(&state, body, cancel, |d| {
            if let Delta::Progress { tokens, .. } = d {
                if last.elapsed().as_millis() > 120 {
                    let frac = ((pi as f32) + (tokens as f32 / target as f32).min(0.97)) / n_parts as f32;
                    emit(app, chat_id, "compress_progress", json!({"id": ev_id, "progress": frac}));
                    last = Instant::now();
                }
            }
        })
        .await;
        match r {
            Ok(r) if !r.cancelled && !r.content.trim().is_empty() => summary = r.content.trim().to_string(),
            Ok(_) => break,
            Err(e) => {
                let meta = json!({"kind": "compress", "state": "error", "error": e.to_string()});
                state.db.update_message(&ev.id, "", "", &meta)?;
                emit(app, chat_id, "message_update", json!({"message": {"id": ev.id, "meta": meta}}));
                return Err(e);
            }
        }
    }
    if cancel.load(Ordering::Relaxed) || summary == chat.summary {
        let meta = json!({"kind": "compress", "state": "cancelled"});
        state.db.update_message(&ev.id, "", "", &meta)?;
        emit(app, chat_id, "message_update", json!({"message": {"id": ev.id, "meta": meta}}));
        return Ok(false);
    }
    state.db.set_summary(chat_id, &summary)?;
    state.db.mark_compressed(chat_id, cut.upto, cut.keep)?;
    // (the model reads everything again now: the moment for a fresh project map)
    if let Some(p) = state.db.chat_project(&chat)? {
        crate::map::prepare(&state, chat_id, &p, b, true).await;
    }
    // the measured size less what went, plus the new summary (system prompt and tools are in `before`)
    let after = (before.saturating_sub(cut.tokens + llm::estimate_tokens(&chat.summary)) + llm::estimate_tokens(&summary)).max(200);
    state.db.set_chat_ctx(chat_id, after)?;
    let mut meta = json!({"kind": "compress", "state": "done", "before": before, "after": after, "count": old.len(), "summary": summary});
    if cut.keep.is_some() {
        // made inside a turn: regenerating that turn takes the summary back (`truncate`)
        meta["prev_summary"] = json!(chat.summary);
        meta["from_seq"] = json!(old.first().map(|m| m.seq));
    }
    state.db.update_message(&ev.id, "", "", &meta)?;
    emit(app, chat_id, "message_update", json!({"message": {"id": ev.id, "meta": meta}}));
    emit(app, chat_id, "compressed", json!({"upto_seq": cut.upto, "ctx_used": after, "ctx_budget": b}));
    Ok(true)
}

/// The whole conversation (compressed messages included) as a Markdown document.
pub fn export_markdown(chat: &Chat, messages: &[Message]) -> String {
    let mut out = format!("# {}\n\n_Exported from Lumen · {}_\n", chat.title, ymd(chat.created / 1000));
    for m in messages {
        match m.role.as_str() {
            "user" => {
                out.push_str("\n## You\n\n");
                out.push_str(m.content.trim());
                out.push('\n');
            }
            "assistant" => {
                if m.content.trim().is_empty() {
                    continue;
                }
                out.push_str("\n## Lumen\n\n");
                if !m.reasoning.trim().is_empty() {
                    out.push_str("<details><summary>Reasoning</summary>\n\n");
                    out.push_str(m.reasoning.trim());
                    out.push_str("\n\n</details>\n\n");
                }
                out.push_str(m.content.trim());
                out.push('\n');
            }
            "tool" => {
                let name = m.meta["name"].as_str().unwrap_or("tool");
                let args: Value = serde_json::from_str(m.meta["arguments"].as_str().unwrap_or("{}")).unwrap_or_default();
                let arg = ["path", "query", "url", "pattern", "name", "command", "expression"].iter().find_map(|k| args[*k].as_str()).unwrap_or("");
                out.push_str(&format!("\n> Tool `{name}` {arg}\n"));
            }
            _ => {}
        }
    }
    out
}

/// Manual compression triggered from the UI.
pub async fn compress_now(app: AppHandle, chat_id: String) -> Result<()> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let cancel = register_cancel(&state, &chat_id)?;
    emit(&app, &chat_id, "busy", json!({"busy": true}));
    let r = async {
        ensure_model(&app, &state, &chat_id, &cancel).await?;
        compress(&app, &chat_id, &cancel, false, None).await
    }
    .await;
    // (a message sent meanwhile was queued: it goes out now instead of waiting for nothing)
    let waiting = {
        let mut g = state.generations.lock();
        g.remove(&chat_id);
        state.queued.lock().remove(&chat_id).unwrap_or_default()
    };
    emit_queue(&app, &state, &chat_id);
    emit(&app, &chat_id, "busy", json!({"busy": false}));
    if cancel.load(Ordering::Relaxed) {
        for q in waiting {
            give_back(&app, &state, &chat_id, &q.text, &q.attachments, q.restore, None);
        }
    } else {
        if let Ok(false) = r {
            emit(&app, &chat_id, "info", json!({"text": "Nothing to compress yet: there is too little before the last question."}));
        }
        for q in waiting {
            Box::pin(send(app.clone(), SendOpts { chat_id: chat_id.clone(), text: q.text, think: q.think, web: q.web, research: false, attachments: q.attachments, keep: None, restore: q.restore })).await.ok();
        }
    }
    r.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A broken call must not reach the server (it answered 500 to every request of that chat).
    #[test]
    fn broken_tool_arguments_are_left_out() {
        assert_eq!(valid_arguments(&json!("{\"a\":1}")), "{\"a\":1}");
        for bad in [json!("{\"prompts\":[\"1girl, "), json!(""), json!("[1]"), Value::Null] {
            assert_eq!(valid_arguments(&bad), "{}");
        }
    }

    #[test]
    fn pictures_of_a_message() {
        let m = |meta: Value| Message { id: "m".into(), chat_id: "c".into(), seq: 1, role: "tool".into(), content: String::new(), reasoning: String::new(), meta, compressed: false, created: 0 };
        let msgs = [
            m(json!({"images": [{"name": "photo.png", "file": "a.png"}]})),
            m(json!({"display": {"kind": "image", "file": "b.png"}})),
            m(json!({"display": {"kind": "image", "images": [{"file": "b.png"}, {"file": "c.png"}, {"file": "../x.png"}]}})),
            m(json!({"files": [{"name": "notes.txt"}]})),
        ];
        assert_eq!(image_files(&msgs), ["a.png", "b.png", "c.png"]);
    }

    #[test]
    fn clipping_keeps_start_and_end() {
        let s: String = (0..5000).map(|i| format!("line {i}\n")).collect();
        let c = clip_tool_output(&s, 1500);
        assert!(c.len() < 5200 && c.starts_with("line 0\n") && c.trim_end().ends_with("line 4999"));
        assert!(c.contains("cut to fit the context window"));
        assert_eq!(clip_tool_output("short", 1500), "short");
    }

    /// The field case: "check the project and see what features may be missing" used all 40 rounds
    /// (85 tool calls) and the turn ended on a tool result with no answer. The last round now asks for
    /// the answer with tools off, with a one-off note after the stored history.
    #[test]
    fn rounds_running_out_end_with_an_answer() {
        let history = vec![
            json!({"role": "system", "content": "sys"}),
            json!({"role": "user", "content": "Hey, check the project and see what features may be missing"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "read_file", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "…"}),
        ];
        let req = final_round_messages(history.clone());
        assert_eq!(req.len(), history.len() + 1);
        assert_eq!(&req[..history.len()], &history[..], "the stored history is sent unchanged (prompt cache)");
        assert_eq!(req.last().unwrap()["role"], "user", "a trailing system message breaks some chat templates");
        assert!(req.last().unwrap()["content"].as_str().unwrap().contains("Answer the user's request now"));
        assert!(rounds_left_note(WRAP_UP_AT).contains("5 tool rounds left"));
    }

    /// Real first messages from the field: each chat gets a readable name the moment it is sent.
    #[test]
    fn first_messages_make_names() {
        assert_eq!(quick_title("Develop what is written inside the TODO.txt").as_deref(), Some("Develop what is written inside the TODO.txt"));
        assert_eq!(
            quick_title("Hey, check the project and see what features may be missing").as_deref(),
            Some("Check the project and see what features may be…")
        );
        assert_eq!(quick_title("can you look at https://github.com/x/y and port it?").as_deref(), Some("Look at and port it"));
        assert_eq!(quick_title("Salut, te rog explică-mi cum funcționează un transformer").as_deref(), Some("Explică-mi cum funcționează un transformer"));
        assert_eq!(quick_title("## Plan\nsecond line").as_deref(), Some("Plan"));
        assert_eq!(quick_title("hi"), None, "no topic: the model's title comes after the reply");
        assert_eq!(quick_title("   \n  "), None);
        assert!(quick_title(&"word ".repeat(40)).unwrap().chars().count() <= 49);
    }

    /// An unloaded model keeps the meter's scale from the last load instead of falling to 2048.
    #[test]
    fn context_window_survives_unload() {
        let state = AppState::new().unwrap();
        let mut chat = state.db.create_chat(None, "New chat").unwrap();
        state.settings.write().last_n_ctx = 0;
        state.info.write().n_ctx = 0;
        assert_eq!(known_budget(&state, &chat), 0, "nothing known: the meter shows only what is used");
        assert_eq!(budget(&state, &chat), 2048);
        state.settings.write().last_n_ctx = 65536;
        assert_eq!(known_budget(&state, &chat), 65536, "unloaded: last model's window");
        state.info.write().n_ctx = 40960;
        assert_eq!(known_budget(&state, &chat), 40960, "loaded model wins");
        chat.ctx_limit = 16384;
        assert_eq!(budget(&state, &chat), 16384, "the chat's own cap still applies");
        state.info.write().n_ctx = 0;
        state.settings.write().last_n_ctx = 0;
        assert_eq!(known_budget(&state, &chat), 16384);
    }

    /// A new context size shows at once and is what the next message loads the model with.
    #[test]
    fn context_size_applies_from_the_next_message() {
        let state = AppState::new().unwrap();
        let mut chat = state.db.create_chat(None, "New chat").unwrap();
        let loaded = |n: u32, asked: u32| {
            let key = crate::server::engine_key(&state.settings.read());
            let mut i = state.info.write();
            i.n_ctx = n;
            i.ctx_asked = asked;
            i.engine_key = key;
        };
        loaded(8192, 0); // Auto gave 8k (a model bigger than the card)
        assert_eq!(known_budget(&state, &chat), 8192);
        assert_eq!(reload_for(&state, &chat), None);
        // the chat asks for 32k: shown now, loaded with the next message
        chat.ctx_limit = 32768;
        assert_eq!(known_budget(&state, &chat), 32768);
        assert_eq!(budget(&state, &chat), 8192, "until then the prompt still fits the real window");
        assert_eq!(reload_for(&state, &chat), Some(32768));
        loaded(32768, 32768);
        assert_eq!(reload_for(&state, &chat), None);
        assert_eq!(budget(&state, &chat), 32768);
        // asked for 64k but VRAM gave 8k: shows the truth and doesn't reload every message
        chat.ctx_limit = 65536;
        loaded(8192, 65536);
        assert_eq!(known_budget(&state, &chat), 8192);
        assert_eq!(reload_for(&state, &chat), None);
        // a smaller limit needs no reload
        chat.ctx_limit = 4096;
        assert_eq!(known_budget(&state, &chat), 4096);
        assert_eq!(reload_for(&state, &chat), None);
        // the engine's size changed: shown at once (every Auto chat too), applied with the next message
        chat.ctx_limit = 0;
        state.settings.write().ctx_size = 16384;
        assert_eq!(known_budget(&state, &chat), 16384);
        assert_eq!(reload_for(&state, &chat), Some(0));
        // KV cache precision changed: a reload, same size
        loaded(16384, 16384);
        state.settings.write().kv_cache = "q4_0".into();
        assert_eq!(known_budget(&state, &chat), 16384);
        assert_eq!(reload_for(&state, &chat), Some(0));
        // nothing loaded: no reload (the next message loads it anyway)
        state.info.write().n_ctx = 0;
        assert_eq!(reload_for(&state, &chat), None);
    }

    #[test]
    fn overflow_errors_are_recognised() {
        assert!(is_context_overflow(&anyhow!("llama-server 400 Bad Request: the request exceeds the available context size, try increasing it")));
        // the exact message reported from the field
        assert!(is_context_overflow(&anyhow!("llama-server 400 Bad Request: request (40678 tokens) exceeds the available context size (39680 tokens), try increasing it")));
        assert!(!is_context_overflow(&anyhow!("connection refused")));
    }

    /// The endless compressing: the thinking counted as context, had a budget as big as the window, and only the
    /// turns before the running one were ever summarised.
    #[test]
    fn a_long_turn_compresses_for_real() {
        // the thinking isn't sent again, so it isn't counted
        let r = StreamResult { content: "x".repeat(100), reasoning: "y".repeat(900), completion_tokens: 1000, ..Default::default() };
        assert_eq!(kept_tokens(&r), 100);
        // the reply always gets room, the thinking only a part of it
        for (b, prompt) in [(8192, 6144), (8192, 9000), (69376, 59136), (69376, 2000)] {
            let (out, thinking) = reply_limits(b, prompt);
            assert!(out >= MIN_REPLY && thinking < out && thinking <= 8192, "{b} {prompt}: {out} {thinking}");
            assert!(reply_reserve(b) <= b / 4);
        }

        assert_eq!(tail_room(8192, 7300, 2400), 622); // mostly instructions: little can stay
        assert_eq!(tail_room(69376, 60000, 55000), 20812);

        let state = AppState::new().unwrap();
        let chat = state.db.create_chat(None, "New chat").unwrap();
        let add = |role: &str, text: &str, meta: Value| state.db.add_message(&chat.id, role, text, "", &meta).unwrap();
        add("user", "Hi", json!({}));
        add("assistant", "Hello", json!({}));
        let q = add("user", "Check the whole project", json!({}));
        let mut steps = vec![];
        for i in 0..6 {
            let id = format!("c{i}");
            steps.push(add("assistant", "", json!({"tool_calls": [{"id": id, "name": "read_file", "arguments": "{}"}]})));
            add("tool", &"fn x() {}\n".repeat(360), json!({"tool_call_id": id, "name": "read_file"})); // ~1000 tokens each
        }
        let msgs = state.db.messages(&chat.id).unwrap();
        let live: Vec<&Message> = msgs.iter().collect();
        // before: only "Hi / Hello" could go, which gains nothing, so nothing happens instead of a pointless summary
        assert_eq!(plan_cut(&live, 2500, false, 600), None);
        // now: the finished steps go, the question and the last two steps stay
        let cut = plan_cut(&live, 2500, true, 600).unwrap();
        assert_eq!((cut.upto, cut.keep), (steps[4].seq, Some(q.seq)));
        assert!(cut.tokens > 4000, "{cut:?}");
        // even with no room for a tail the last step stays
        assert_eq!(plan_cut(&live, 0, true, 600).unwrap().upto, steps[5].seq);

        state.db.set_summary(&chat.id, "Read four files.").unwrap();
        state.db.mark_compressed(&chat.id, cut.upto, cut.keep).unwrap();
        let c = state.db.chat(&chat.id).unwrap().unwrap();
        let prompt = build_messages(&state, &c, None, false).unwrap();
        let roles: Vec<&str> = prompt.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant", "tool"], "a valid history, question first");
        assert_eq!(prompt[1]["content"], "Check the whole project");
        // right after it there is nothing worth compressing again
        let msgs = state.db.messages(&chat.id).unwrap();
        let live: Vec<&Message> = msgs.iter().filter(|m| !m.compressed).collect();
        assert_eq!(plan_cut(&live, 2500, true, 600), None);

        // regenerating the turn takes the summary made inside it back
        state.db.add_message(&chat.id, "event", "", "", &json!({"kind": "compress", "prev_summary": "", "from_seq": msgs[0].seq})).unwrap();
        truncate(&state, &chat.id, q.seq).unwrap();
        assert_eq!(state.db.chat(&chat.id).unwrap().unwrap().summary, "");
        assert!(state.db.messages(&chat.id).unwrap().iter().all(|m| !m.compressed));
        state.db.delete_chat(&chat.id).unwrap();
    }

    /// Estimates follow what the server measured for this chat.
    #[test]
    fn estimates_learn_from_the_last_reply() {
        let state = AppState::new().unwrap();
        let chat = state.db.create_chat(None, "New chat").unwrap();
        assert_eq!(chars_per_token(&state, &chat.id), 3.0);
        state.db.add_message(&chat.id, "assistant", "a", "", &json!({"prompt_chars": 40_000, "prompt_tokens": 10_000})).unwrap();
        assert!((chars_per_token(&state, &chat.id) - 3.88).abs() < 0.01);
        state.db.delete_chat(&chat.id).unwrap();
    }

    /// A single-turn audit that read many files: old tool results get stubbed until the prompt fits.
    #[test]
    fn long_turn_is_pruned_to_fit() {
        let state = AppState::new().unwrap();
        state.info.write().n_ctx = 8192;
        let chat = state.db.create_chat(None, "New chat").unwrap();
        state.db.add_message(&chat.id, "user", "Audit the whole project", "", &json!({})).unwrap();
        let big: String = "fn x() { let y = 1; }\n".repeat(400); // ~8.8k chars each
        for i in 0..8 {
            let id = format!("call{i}");
            state.db.add_message(&chat.id, "assistant", "", "", &json!({"tool_calls": [{"id": id, "name": "read_file", "arguments": format!("{{\"path\":\"f{i}.rs\"}}")}]})).unwrap();
            state.db.add_message(&chat.id, "tool", &big, "", &json!({"tool_call_id": id, "name": "read_file", "arguments": format!("{{\"path\":\"f{i}.rs\"}}")})).unwrap();
        }
        let c = state.db.chat(&chat.id).unwrap().unwrap();
        let before = prompt_estimate(&state, &c, None, false, &[]).unwrap();
        assert!(before as f32 > 8192.0 * 0.72, "test setup must overflow: {before}");
        let after = fit_context(&state, &chat.id, None, false, &[], (0.72, 0.5, 4)).unwrap();
        println!("estimate {before} -> {after} tokens (window 8192)");
        assert!(after as f32 <= 8192.0 * 0.6);
        let msgs = state.db.messages(&chat.id).unwrap();
        let tools: Vec<&Message> = msgs.iter().filter(|m| m.role == "tool").collect();
        assert!(tools[0].meta["pruned"].as_bool().unwrap_or(false));
        assert_eq!(tools[0].meta["full"].as_str().unwrap(), big);
        assert!(tools[0].content.contains("read_file(f0.rs) output removed"));
        assert!(!tools.last().unwrap().meta["pruned"].as_bool().unwrap_or(false), "the latest results stay");
        // already fitting: nothing more changes, so the prompt stays byte-stable
        let again = fit_context(&state, &chat.id, None, false, &[], (0.72, 0.5, 4)).unwrap();
        assert_eq!(again, after);
        state.db.delete_chat(&chat.id).unwrap();
    }

    /// Attached files and images reach the prompt (text inline, images as data URLs) and survive a
    /// reload of the chat; an image is refused while the model can't see; a chat's assistant sets the
    /// role and the temperature.
    #[test]
    fn attachments_and_assistants_reach_the_prompt() {
        use base64::Engine;
        let state = AppState::new().unwrap();
        let dir = std::env::temp_dir().join(format!("lumen-attach-{}", crate::state::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = dir.join("notes.md");
        std::fs::write(&note, "# Plan\nShip the release on Friday.").unwrap();
        let png = dir.join("dot.png");
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYPj/HwADAgH/eL9NAAAAAElFTkSuQmCC")
            .unwrap();
        std::fs::write(&png, &png_bytes).unwrap();
        let att = |p: &Path| Attachment { name: p.file_name().unwrap().to_string_lossy().into(), path: Some(p.to_string_lossy().into()), data: None };

        // a model without its projector: images are refused with a hint, files still work
        state.info.write().vision = false;
        let mut meta = json!({});
        let err = take_attachments(&state, &[att(&png)], &mut meta).unwrap_err().to_string();
        assert!(err.contains("can't see images"), "{err}");
        take_attachments(&state, &[att(&note)], &mut meta).unwrap();
        assert!(meta["attached"].as_str().unwrap().contains("<attached_file name=\"notes.md\">\n# Plan\nShip the release on Friday."));
        assert_eq!(meta["files"][0]["name"], "notes.md");

        // with vision: the image is copied into data/attachments
        {
            let mut i = state.info.write();
            i.vision = true;
            i.state = "ready".into();
        }
        let pasted = Attachment { name: "Pasted".into(), path: None, data: Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&png_bytes))) };
        take_attachments(&state, &[att(&png), pasted], &mut meta).unwrap();
        let images = meta["images"].as_array().unwrap().clone();
        assert_eq!(images.len(), 2);
        for i in &images {
            assert_eq!(std::fs::read(state.paths.attachments.join(i["file"].as_str().unwrap())).unwrap(), png_bytes);
        }
        // a folder is not a file to attach
        assert!(take_attachments(&state, &[att(&dir)], &mut json!({})).unwrap_err().to_string().contains("folder"));

        // the message as the model gets it
        let chat = state.db.create_chat(None, "New chat").unwrap();
        meta["prompt_content"] = json!(format!("What is in these?{}", meta["attached"].as_str().unwrap()));
        state.db.add_message(&chat.id, "user", "What is in these?", "", &meta).unwrap();
        state.settings.write().assistants = crate::state::default_assistants();
        state.db.set_chat_assistant(&chat.id, Some("translator")).unwrap();
        let c = state.db.chat(&chat.id).unwrap().unwrap();
        assert_eq!(c.assistant_id.as_deref(), Some("translator"));
        let msgs = build_messages(&state, &c, None, false).unwrap();
        assert!(msgs[0]["content"].as_str().unwrap().contains("# Your role in this chat: Translator"));
        let parts = msgs[1]["content"].as_array().expect("text + images");
        assert!(parts[0]["text"].as_str().unwrap().contains("Ship the release on Friday."));
        assert_eq!(parts.iter().filter(|p| p["type"] == "image_url").count(), 2);
        assert!(parts[1]["image_url"]["url"].as_str().unwrap().starts_with("data:image/png;base64,iVBOR"));
        assert_eq!(gen_params_for(&state, &c, false)["temperature"], json!(0.3f32));
        // an image costs ~1000 tokens in the estimate, not its base64 length
        let est = llm::estimate_tokens(&serde_json::to_string(&msgs).unwrap());
        assert!(est < 6000, "{est}");
        // after switching to a model without vision the images become a note instead of a refused request
        state.info.write().vision = false;
        let msgs = build_messages(&state, &c, None, false).unwrap();
        assert!(msgs[1]["content"].as_str().unwrap().contains("2 image(s) were attached here"));
        // a deleted assistant: back to the default
        state.settings.write().assistants.clear();
        assert!(!build_messages(&state, &c, None, false).unwrap()[0]["content"].as_str().unwrap().contains("Your role in this chat"));

        for i in &images {
            let _ = std::fs::remove_file(state.paths.attachments.join(i["file"].as_str().unwrap()));
        }
        state.db.delete_chat(&chat.id).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
