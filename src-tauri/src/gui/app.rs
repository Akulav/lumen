//! The root view: shared UI state, the backend's events, the sidebar, page routing, the keyboard and toasts.
//! The pages live in `chat_view.rs`, `models_page.rs` and `settings_page.rs` (as more `impl Lumen` blocks).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    div, img, prelude::*, px, ClipboardItem, Context, FontWeight, KeyDownEvent, MouseButton, ScrollHandle, SharedString, Window,
};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

use super::markdown::{self, Block};
use super::theme::{Theme, FONT};
use super::widgets::{self, icon, Editor, Edit, Kind};
use crate::db::{Chat, Message, Project};
use crate::host::{self, AppHandle, Event, State};
use crate::state::{AppState, LlmInfo, Settings};
use crate::updater::UpdateInfo;
use crate::{commands, models};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Chat,
    Models,
    Engine,
    Settings,
    About,
}

/// The chat on screen.
pub struct OpenChat {
    pub chat: Chat,
    pub messages: Vec<Message>,
    pub busy: bool,
    /// messages sent while it was answering, waiting for the model's next step (chat::send queue)
    pub queued: Vec<String>,
}

/// The reply being streamed (or the tool running between two replies).
#[derive(Default, Clone)]
pub struct Live {
    pub content: String,
    pub reasoning: String,
    pub tokens: u64,
    pub tps: f64,
    pub tool: Option<Value>,
}

/// A process / MCP tool waiting for the user's OK.
#[derive(Clone)]
pub struct Confirm {
    pub id: String,
    pub scope: String,
    pub command: String,
    pub cwd: String,
}

#[derive(Clone)]
pub struct Download {
    pub label: String,
    pub done: u64,
    pub total: u64,
}

pub struct Toast {
    /// what is shown (a few lines), and the whole message for Copy
    pub text: String,
    pub full: String,
    pub since: Instant,
    pub bad: bool,
    pub until: Instant,
}

pub struct Lumen {
    pub app: AppHandle,
    pub st: Arc<AppState>,
    pub page: Page,
    pub theme: Theme,
    pub focus: gpui::FocusHandle,

    // sidebar
    pub chats: Vec<Chat>,
    pub projects: Vec<Project>,
    pub search: Editor,
    pub search_hits: Option<HashSet<String>>,

    // chat
    pub open: Option<OpenChat>,
    pub composer: Editor,
    pub think: bool,
    pub web: bool,
    pub research: bool,
    pub attachments: Vec<crate::chat::Attachment>,
    pub live: Option<Live>,
    pub confirm: Option<Confirm>,
    pub notice: Option<String>,
    pub chat_scroll: ScrollHandle,
    pub stick_bottom: bool,
    /// following a reply glides instead of jumping: frames still to draw, and when the last one was
    pub follow: u8,
    pub follow_at: Instant,
    /// when the running step (thinking, a tool) began
    pub step_at: Instant,
    /// messages that just arrived fade in
    pub fresh: HashMap<String, Instant>,
    /// the streamed reply parsed once per change, not once per frame
    pub live_md: (usize, Arc<Vec<Block>>),
    /// text selected in the conversation with the mouse
    pub sel: super::select::Selection,
    /// the page or chat on screen and since when (a short fade on a change)
    pub shown: (Page, Option<String>, Instant),
    pub born: Instant,
    pub phone_qr: bool,
    /// the QR code for another app: "address", "key" or none
    pub app_qr: &'static str,
    /// Windows is asking whether the firewall may let other devices in
    pub fw_busy: bool,
    pub renaming: Option<Editor>,
    pub editing: Option<(String, Editor)>,
    pub show_reasoning: HashSet<String>,
    pub md_cache: HashMap<String, Arc<Vec<Block>>>,
    pub assistant_menu: bool,
    /// the composer's folder menu, and the "New project" dialog (projects.rs)
    pub folder_menu: bool,
    pub new_project: Option<super::projects::NewProject>,
    pub speaking: Option<String>,

    // engine & models
    pub info: LlmInfo,
    pub metrics: Value,
    pub downloads: BTreeMap<String, Download>,
    pub local: Vec<models::LocalModel>,
    pub hf_query: Editor,
    pub hf_results: Vec<Value>,
    pub hf_repo: Option<(String, Vec<Value>)>,
    pub hf_busy: bool,
    pub page_scroll: ScrollHandle,

    // settings
    pub settings: Settings,
    pub fields: HashMap<&'static str, Editor>,
    pub assistant_edits: Vec<super::settings_page::AssistantEdit>,
    pub mcp_edits: Vec<super::settings_page::McpEdit>,
    pub mcp: Value,
    pub api_line: String,
    pub settings_dirty: bool,
    /// Settings' open tab (settings_page.rs TABS)
    pub settings_tab: &'static str,

    pub updates: UpdateInfo,
    /// llama.cpp is being downloaded/replaced (About, Engine page)
    pub llama_updating: bool,
    pub version: String,
    pub toasts: Vec<Toast>,
    pub confirm_delete: Option<(String, String)>,
    pub project_edits: Vec<(String, Editor)>,
    /// The project whose map is open in Settings, and what `map::show` said.
    pub project_map: Option<(String, serde_json::Value)>,
    pub show_logs: bool,
}

impl Lumen {
    pub fn new(app: AppHandle, rx: UnboundedReceiver<Event>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let st: Arc<AppState> = host::Manager::state::<Arc<AppState>>(&app).inner().clone();
        let settings = st.settings.read().clone();
        let theme = Theme::for_appearance(window.appearance());
        let focus = cx.focus_handle();
        window.focus(&focus);
        #[cfg(windows)]
        if let Some(hwnd) = hwnd(window) {
            crate::platform::set_window_icons(hwnd);
        }
        cx.observe_window_appearance(window, |me, window, cx| {
            me.theme = Theme::for_appearance(window.appearance());
            cx.notify();
        })
        .detach();

        // the backend's events, as they come (no polling)
        cx.spawn_in(window, async move |this, cx| {
            let mut rx = rx;
            while let Some(first) = rx.recv().await {
                let mut batch = vec![first];
                while let Ok(e) = rx.try_recv() {
                    batch.push(e);
                }
                if this.update_in(cx, |me, window, cx| me.on_events(batch, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let mut me = Self {
            think: settings.thinking,
            web: false,
            research: false,
            st: st.clone(),
            page: Page::Chat,
            theme,
            focus,
            chats: Vec::new(),
            projects: Vec::new(),
            search: Editor::new(cx, "Search chats", false),
            search_hits: None,
            open: None,
            composer: Editor::new(cx, "Message Lumen…  (Enter sends, Shift+Enter: new line)", true),
            attachments: Vec::new(),
            live: None,
            confirm: None,
            notice: None,
            chat_scroll: ScrollHandle::new(),
            stick_bottom: true,
            follow: 0,
            follow_at: Instant::now(),
            step_at: Instant::now(),
            fresh: HashMap::new(),
            live_md: (0, Arc::new(Vec::new())),
            sel: Default::default(),
            shown: (Page::Chat, None, Instant::now()),
            born: Instant::now(),
            phone_qr: false,
            app_qr: "",
            fw_busy: false,
            renaming: None,
            editing: None,
            show_reasoning: HashSet::new(),
            md_cache: HashMap::new(),
            assistant_menu: false,
            folder_menu: false,
            new_project: None,
            speaking: None,
            info: st.info.read().clone(),
            metrics: Value::Null,
            downloads: BTreeMap::new(),
            local: models::local_models(&st),
            hf_query: Editor::new(cx, "Search Hugging Face for GGUF models (e.g. qwen3 gguf)", false),
            hf_results: Vec::new(),
            hf_repo: None,
            hf_busy: false,
            page_scroll: ScrollHandle::new(),
            fields: HashMap::new(),
            assistant_edits: Vec::new(),
            mcp_edits: Vec::new(),
            mcp: commands::mcp_status(State(&st)),
            api_line: commands::api_status(State(&st)),
            settings_dirty: false,
            settings_tab: "chat",
            updates: st.updates.read().clone(),
            llama_updating: false,
            version: env!("CARGO_PKG_VERSION").to_string(),
            toasts: Vec::new(),
            confirm_delete: None,
            project_edits: Vec::new(),
            project_map: None,
            show_logs: false,
            settings,
            app,
        };
        // (LUMEN_START_PAGE=models|engine|settings[:tab]|about opens that page first: used for screenshots in testing)
        let start = std::env::var("LUMEN_START_PAGE").unwrap_or_default();
        let (start, tab) = start.split_once(':').unwrap_or((start.as_str(), ""));
        if let Some(&(key, _, _)) = super::settings_page::TABS.iter().find(|(k, _, _)| *k == tab) {
            me.settings_tab = key;
        }
        me.page = match start {
            "models" => Page::Models,
            "engine" => Page::Engine,
            "settings" => Page::Settings,
            "about" => Page::About,
            _ => Page::Chat,
        };
        window.focus(&me.composer.focus);
        me.refresh_lists();
        me.reload_settings_fields(cx); // (needs the projects)
        // open the most recent chat, or start fresh
        if let Some(first) = me.chats.first().map(|c| c.id.clone()) {
            let page = me.page;
            me.open_chat(&first, cx);
            me.page = page;
        }
        // a heartbeat for what has no event: toasts leaving, read-aloud ending, and the soft pulse and the seconds
        // of a running step (a slow beat: redrawing at the screen's full rate would take GPU time from the model)
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            let alive = this.update(cx, |me, cx| {
                let now = Instant::now();
                let leaving = me.toasts.iter().any(|t| t.until < now + TOAST_FADE);
                me.toasts.retain(|t| t.until > now);
                let was = me.speaking.is_some();
                if was {
                    me.speaking = super::speech::speaking();
                }
                let working = me.page == Page::Chat && me.open.as_ref().is_some_and(|o| o.busy);
                let engine = matches!(me.info.state.as_str(), "starting" | "runtime") || !me.info.image_model.is_empty();
                if leaving || was != me.speaking.is_some() || working || engine {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
        me
    }

    pub fn s(&self) -> State<'_, Arc<AppState>> {
        State(&self.st)
    }

    /// Runs backend work on the tokio runtime and hands the result back on the UI thread.
    pub fn run<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        fut: impl Future<Output = T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let task = host::async_runtime::spawn(fut);
        cx.spawn(async move |this, cx| {
            if let Ok(v) = task.await {
                let _ = this.update(cx, |me, cx| {
                    done(me, v, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toast(&mut self, text: impl Into<String>, bad: bool) {
        // (a long error, like llama-server's last log lines, shows what it means; the rest can be copied)
        let full: String = text.into();
        let text = crate::server::brief(&full);
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast { text, full, bad, since: Instant::now(), until: Instant::now() + Duration::from_secs(if bad { 12 } else { 4 }) });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    pub fn refresh_lists(&mut self) {
        let st = self.st.clone();
        self.chats = st.db.all_chats().unwrap_or_default();
        self.chats.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.updated.cmp(&a.updated)));
        self.projects = st.db.projects().unwrap_or_default();
    }

    pub fn refresh_models(&mut self) {
        self.local = models::local_models(&self.st);
    }

    pub fn open_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        let v = match commands::get_chat(self.s(), id.to_string()) {
            Ok(v) => v,
            Err(e) => {
                self.toast(e, true);
                return;
            }
        };
        let chat: Option<Chat> = serde_json::from_value(v["chat"].clone()).ok();
        let messages: Vec<Message> = serde_json::from_value(v["messages"].clone()).unwrap_or_default();
        let Some(chat) = chat else { return };
        self.live = v["live"].as_object().map(|l| Live {
            content: l.get("content").and_then(Value::as_str).unwrap_or_default().to_string(),
            reasoning: l.get("reasoning").and_then(Value::as_str).unwrap_or_default().to_string(),
            tokens: l.get("tokens").and_then(Value::as_u64).unwrap_or(0),
            tps: l.get("tps").and_then(Value::as_f64).unwrap_or(0.0),
            tool: l.get("tool").filter(|t| !t.is_null()).cloned(),
        });
        self.open = Some(OpenChat { chat, messages, busy: v["busy"].as_bool().unwrap_or(false), queued: self.st.queued.lock().get(id).map(|q| q.iter().map(|m| m.text.clone()).collect()).unwrap_or_default() });
        // (a question asked while another chat was open is still waiting)
        self.confirm = self.st.approvals.lock().iter().find(|(_, a)| a.chat_id == id).map(|(k, a)| Confirm { id: k.clone(), scope: a.scope.clone(), command: a.command.clone(), cwd: a.cwd.clone() });
        self.notice = None;
        self.renaming = None;
        self.editing = None;
        self.assistant_menu = false;
        self.folder_menu = false;
        self.page = Page::Chat;
        self.stick_bottom = true;
        self.step_at = Instant::now();
        self.fresh.clear();
        self.live_md.0 = 0;
        self.chat_scroll.scroll_to_bottom();
        self.follow = 3; // (its real height is known after the first frames)
        cx.notify();
    }

    pub fn new_chat(&mut self, project_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // an empty chat is reused instead of piling up "New chat" entries
        if let Some(o) = &self.open {
            if o.messages.is_empty() && o.chat.project_id == project_id {
                self.page = Page::Chat;
                window.focus(&self.composer.focus);
                return;
            }
        }
        match commands::create_chat(self.s(), project_id, None) {
            Ok(v) => {
                self.refresh_lists();
                if let Some(id) = v["id"].as_str() {
                    let id = id.to_string();
                    self.open_chat(&id, cx);
                }
                window.focus(&self.composer.focus);
            }
            Err(e) => self.toast(e, true),
        }
    }

    pub fn blocks_for(&mut self, id: &str, content: &str) -> Arc<Vec<Block>> {
        if let Some(b) = self.md_cache.get(id) {
            return b.clone();
        }
        let b = Arc::new(markdown::parse(content));
        if self.md_cache.len() > 2000 {
            self.md_cache.clear();
        }
        self.md_cache.insert(id.to_string(), b.clone());
        b
    }

    // ------------------------------------------------------------------------------------------
    // Events from the backend
    // ------------------------------------------------------------------------------------------

    fn on_events(&mut self, batch: Vec<Event>, window: &mut Window, cx: &mut Context<Self>) {
        // (the 1 s metrics tick only redraws the page that shows it; everything else always redraws)
        let mut redraw = false;
        for ev in batch {
            redraw |= ev.name != "metrics" || self.page == Page::Engine;
            match ev.name.as_str() {
                "chat-event" => self.on_chat_event(ev.payload, window),
                "server-status" => {
                    let was = self.info.state.clone();
                    self.info = self.st.info.read().clone();
                    if was != self.info.state {
                        self.refresh_models();
                        if self.info.state == "error" && !self.info.message.is_empty() {
                            // (a reply that fails for this says so in its chat, once is enough)
                            let in_chat = self.open.as_ref().is_some_and(|o| self.st.generations.lock().contains_key(&o.chat.id) || o.messages.last().is_some_and(|m| m.meta["kind"] == "error"));
                            if !(in_chat && self.page == Page::Chat) {
                                let m = self.info.message.clone();
                                self.toast(m, true);
                            }
                        }
                    }
                }
                "metrics" => self.metrics = ev.payload,
                "download-progress" => self.on_download(ev.payload),
                "index-progress" => {
                    if ev.payload["phase"] == "done" {
                        self.toast("Project indexed", false);
                    }
                }
                "map-progress" => {
                    if let Some(pid) = self.project_map.as_ref().map(|m| m.0.clone()).filter(|p| ev.payload["project_id"] == p.as_str()) {
                        self.load_map(pid, cx);
                    }
                }
                "update-status" => self.updates = self.st.updates.read().clone(),
                "update-prompt" => self.page = Page::About,
                "mcp-status" => self.mcp = commands::mcp_status(self.s()),
                "reply-finished" => {
                    if !window.is_window_active() {
                        #[cfg(windows)]
                        if let Some(h) = hwnd(window) {
                            crate::platform::flash_window(h);
                        }
                    }
                }
                "show-window" => window.activate_window(),
                // changed from the web page
                "chats-changed" => {
                    self.refresh_lists();
                    match self.open.as_mut().map(|o| (self.chats.iter().find(|c| c.id == o.chat.id), o)) {
                        Some((Some(c), o)) => o.chat.title = c.title.clone(),
                        Some((None, _)) => {
                            self.open = None;
                            self.live = None;
                        }
                        None => {}
                    }
                }
                "chat-cut" => {
                    if let Some(o) = self.open.as_mut().filter(|o| ev.payload["chat_id"] == o.chat.id.as_str()) {
                        let seq = ev.payload["seq"].as_i64().unwrap_or(i64::MAX);
                        let kept: std::collections::HashSet<String> = self.st.db.messages(&o.chat.id).unwrap_or_default().into_iter().map(|m| m.id).collect();
                        o.messages.retain(|m| m.seq < seq || kept.contains(&m.id));
                    }
                }
                _ => {}
            }
        }
        if redraw {
            cx.notify();
        }
    }

    fn on_download(&mut self, p: Value) {
        let id = p["id"].as_str().unwrap_or_default().to_string();
        let label = p["label"].as_str().unwrap_or_default().to_string();
        // the image engine / image model downloading for an image being made: shown in its progress card
        if id.starts_with("img:") || id == "image-engine" {
            if let Some(t) = self.live.as_mut().and_then(|l| l.tool.as_mut()).filter(|t| t["name"] == "generate_image") {
                let (done, total) = (p["done"].as_f64().unwrap_or(0.0), p["total"].as_f64().unwrap_or(0.0));
                if total > 0.0 {
                    t["image_frac"] = serde_json::json!(done / total);
                    t["image_label"] = serde_json::json!(format!("Downloading {label} · {} of {} (first time only)", widgets::fmt_bytes(done as u64), widgets::fmt_bytes(total as u64)));
                }
            }
        }
        if p["finished"].as_bool() == Some(true) {
            self.downloads.remove(&id);
            self.refresh_models();
            self.toast(format!("Downloaded {label}"), false);
            // nothing loaded yet: the first model loads by itself
            if self.info.model.is_none() && label.ends_with(".gguf") && !label.contains("mmproj") {
                let app = self.app.clone();
                host::async_runtime::spawn(async move { commands::load_model(app, label).await });
            }
            return;
        }
        if p["cancelled"].as_bool() == Some(true) {
            self.downloads.remove(&id);
            return;
        }
        if let Some(e) = p["error"].as_str() {
            self.downloads.remove(&id);
            self.toast(format!("{label}: {e}"), true);
            return;
        }
        self.downloads.insert(id, Download { label, done: p["done"].as_u64().unwrap_or(0), total: p["total"].as_u64().unwrap_or(0) });
    }

    fn on_chat_event(&mut self, p: Value, window: &mut Window) {
        let chat_id = p["chat_id"].as_str().unwrap_or_default().to_string();
        let kind = p["kind"].as_str().unwrap_or_default().to_string();
        // the sidebar follows every chat (titles, order); the rest only the open one
        if kind == "title" || kind == "busy" {
            self.refresh_lists();
        }
        let Some(open) = self.open.as_mut().filter(|o| o.chat.id == chat_id) else { return };
        match kind.as_str() {
            "busy" => {
                open.busy = p["busy"].as_bool().unwrap_or(false);
                self.step_at = Instant::now();
                if !open.busy {
                    self.live = None;
                    self.confirm = None;
                    self.notice = None;
                }
            }
            "queue" => {
                open.queued = p["messages"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                self.stick_bottom = true;
            }
            "message" => {
                if let Ok(m) = serde_json::from_value::<Message>(p["message"].clone()) {
                    let user = m.role == "user";
                    match open.messages.iter_mut().find(|x| x.id == m.id) {
                        Some(x) => *x = m,
                        None => {
                            if m.role != "assistant" {
                                self.fresh.insert(m.id.clone(), Instant::now());
                            }
                            open.messages.push(m);
                        }
                    }
                    if m_is_tool(&open.messages) {
                        self.live = None;
                        self.step_at = Instant::now();
                    }
                    if user {
                        self.stick_bottom = true;
                    }
                }
            }
            "message_update" => {
                let id = p["message"]["id"].as_str().unwrap_or_default();
                if let Some(x) = open.messages.iter_mut().find(|x| x.id == id) {
                    x.meta = p["message"]["meta"].clone();
                }
            }
            "assistant_start" => {
                self.live = Some(Live::default());
                self.live_md.0 = 0;
                self.step_at = Instant::now();
                self.notice = None;
            }
            "delta" => {
                let l = self.live.get_or_insert_with(Live::default);
                l.tool = None;
                l.content.push_str(p["content"].as_str().unwrap_or_default());
                l.reasoning.push_str(p["reasoning"].as_str().unwrap_or_default());
            }
            "progress" => {
                if let Some(l) = self.live.as_mut() {
                    l.tps = p["tps"].as_f64().unwrap_or(l.tps);
                    l.tokens = p["tokens"].as_u64().unwrap_or(l.tokens);
                }
            }
            "tool_pending" | "tool_start" => {
                let name = p["name"].as_str().unwrap_or_default();
                let l = self.live.get_or_insert_with(Live::default);
                if kind == "tool_start" {
                    l.content.clear();
                    l.reasoning.clear();
                    self.step_at = Instant::now();
                }
                l.tool = Some(serde_json::json!({"name": name, "arguments": p["arguments"].clone()}));
            }
            "image_progress" => {
                let l = self.live.get_or_insert_with(Live::default);
                let t = l.tool.get_or_insert_with(|| serde_json::json!({"name": "generate_image"}));
                t["image_label"] = p["label"].clone();
                t["image_frac"] = p["frac"].clone();
                t["image_done"] = p["done"].clone();
            }
            "tool_progress" => {
                if let Some(l) = self.live.as_mut() {
                    if let Some(t) = l.tool.as_mut() {
                        t["progress"] = serde_json::json!(format!("{} / {}", p["done"], p["total"]));
                    }
                }
            }
            "assistant_done" => {
                if let Ok(m) = serde_json::from_value::<Message>(p["message"].clone()) {
                    open.messages.push(m);
                }
                if let Some(u) = p["ctx_used"].as_u64() {
                    open.chat.ctx_used = u as _;
                }
                self.live = None;
            }
            "assistant_failed" => self.live = None,
            "compress_progress" => {
                if let Some(m) = open.messages.iter_mut().find(|m| p["id"] == m.id.as_str()) {
                    m.meta["progress"] = p["progress"].clone();
                }
            }
            "info" => {
                let text = p["text"].as_str().unwrap_or_default().to_string();
                self.toast(text, false);
            }
            "notice" => {
                self.notice = Some(match p["key"].as_str().unwrap_or_default() {
                    "serverRestarting" => "The model server stopped; restarting it and trying again…".to_string(),
                    "answerNow" => "Out of tool rounds: asking the model for its answer now.".to_string(),
                    "reloading" => "Loading the chat model…".to_string(),
                    "resizing" => "Loading the model again with the new context size…".to_string(),
                    "painting" => "A picture is being made; this chat is next…".to_string(),
                    "waitingForModel" => "Waiting for the model to finish loading…".to_string(),
                    k => k.to_string(),
                });
            }
            "title" => {
                if let Some(t) = p["title"].as_str() {
                    open.chat.title = t.to_string();
                }
            }
            "tool_confirm" => {
                self.confirm = Some(Confirm {
                    id: p["id"].as_str().unwrap_or_default().into(),
                    scope: p["scope"].as_str().unwrap_or_default().into(),
                    command: p["command"].as_str().unwrap_or_default().into(),
                    cwd: p["cwd"].as_str().unwrap_or_default().into(),
                });
                if !window.is_window_active() {
                    #[cfg(windows)]
                    if let Some(h) = hwnd(window) {
                        crate::platform::flash_window(h);
                    }
                }
            }
            "tool_confirmed" => self.confirm = None,
            "compressed" => {
                if let Ok(v) = commands::get_chat(State(&self.st), chat_id.clone()) {
                    if let Some(o) = self.open.as_mut() {
                        o.messages = serde_json::from_value(v["messages"].clone()).unwrap_or_default();
                        if let Ok(c) = serde_json::from_value(v["chat"].clone()) {
                            o.chat = c;
                        }
                    }
                }
            }
            "ctx" => {
                if let Some(u) = p["ctx_used"].as_u64() {
                    open.chat.ctx_used = u as _;
                }
            }
            "error" => {
                let e = p["error"].as_str().unwrap_or("Something went wrong").to_string();
                self.toast(e, true);
            }
            _ => {}
        }
        self.follow = 2; // (the new height is known after the next frame)
    }

    // ------------------------------------------------------------------------------------------
    // Keyboard
    // ------------------------------------------------------------------------------------------

    /// Every text box the window has, for applying mouse presses.
    fn editors_mut(&mut self) -> Vec<&mut Editor> {
        let mut v: Vec<&mut Editor> = vec![&mut self.composer, &mut self.search, &mut self.hf_query];
        if let Some(r) = self.renaming.as_mut() {
            v.push(r);
        }
        if let Some((_, e)) = self.editing.as_mut() {
            v.push(e);
        }
        if let Some(p) = self.new_project.as_mut() {
            v.push(&mut p.name);
        }
        v.extend(self.fields.values_mut());
        for a in self.assistant_edits.iter_mut() {
            v.push(&mut a.name);
            v.push(&mut a.instructions);
        }
        for m in self.mcp_edits.iter_mut() {
            v.push(&mut m.name);
            v.push(&mut m.target);
            v.push(&mut m.env);
        }
        v.extend(self.project_edits.iter_mut().map(|(_, e)| e));
        v
    }

    /// Applies clicks and drags in text boxes (they arrive between frames).
    pub fn apply_mouse(&mut self) {
        for e in self.editors_mut() {
            e.apply_mouse();
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_mouse();
        let k = &ev.keystroke;
        let cmd = k.modifiers.control || k.modifiers.platform;
        // global shortcuts
        if cmd && k.key == "n" && self.new_project.is_none() {
            self.new_chat(None, window, cx);
            return;
        }
        if cmd && k.key == "," && self.new_project.is_none() {
            self.page = Page::Settings;
            cx.notify();
            return;
        }
        if k.key == "escape" {
            if self.new_project.take().is_some() || std::mem::take(&mut self.folder_menu) {
                cx.notify();
                return;
            }
            if self.confirm_delete.take().is_some() || self.assistant_menu || self.renaming.is_some() || self.editing.is_some() {
                self.assistant_menu = false;
                self.renaming = None;
                self.editing = None;
                cx.notify();
                return;
            }
            if let Some(o) = &self.open {
                if o.busy && self.page == Page::Chat {
                    commands::stop_generation(self.s(), o.chat.id.clone());
                    return;
                }
            }
        }
        // the focused editor gets the key
        let paste = if cmd && k.key == "v" { cx.read_from_clipboard().and_then(|c| c.text()) } else { None };
        let mut copy = None;
        let mut result = None;
        let mut which = "";
        if let Some(p) = self.new_project.as_mut() {
            // (the dialog is modal: nothing behind it gets keys)
            result = Some(p.name.key(k, paste.clone(), &mut copy));
            which = "project";
        } else if let Some(r) = self.renaming.as_mut().filter(|e| e.focus.is_focused(window)) {
            result = Some(r.key(k, paste.clone(), &mut copy));
            which = "rename";
        } else if let Some((_, e)) = self.editing.as_mut().filter(|(_, e)| e.focus.is_focused(window)) {
            result = Some(e.key(k, paste.clone(), &mut copy));
            which = "edit";
        } else if self.composer.focus.is_focused(window) {
            result = Some(self.composer.key(k, paste.clone(), &mut copy));
            which = "composer";
        } else if self.search.focus.is_focused(window) {
            result = Some(self.search.key(k, paste.clone(), &mut copy));
            which = "search";
        } else if self.hf_query.focus.is_focused(window) {
            result = Some(self.hf_query.key(k, paste.clone(), &mut copy));
            which = "hf";
        } else {
            for (name, e) in self.fields.iter_mut() {
                if e.focus.is_focused(window) {
                    result = Some(e.key(k, paste.clone(), &mut copy));
                    which = name;
                    break;
                }
            }
            if result.is_none() {
                let editors = self
                    .assistant_edits
                    .iter_mut()
                    .flat_map(|a| [&mut a.name, &mut a.instructions])
                    .chain(self.mcp_edits.iter_mut().flat_map(|m| [&mut m.name, &mut m.target, &mut m.env]))
                    .chain(self.project_edits.iter_mut().map(|(_, e)| e));
                for e in editors {
                    if e.focus.is_focused(window) {
                        result = Some(e.key(k, paste.clone(), &mut copy));
                        which = "settings";
                        break;
                    }
                }
            }
        }
        // (nothing selected in a text field: Ctrl+C copies what is selected in the conversation)
        if cmd && k.key == "c" && copy.is_none() && self.page == Page::Chat && self.new_project.is_none() {
            copy = self.sel.selected();
        }
        if let Some(c) = copy {
            cx.write_to_clipboard(ClipboardItem::new_string(c));
        }
        match (which, result) {
            ("composer", Some(Edit::Submit)) => self.send(window, cx),
            ("rename", Some(Edit::Submit)) => self.finish_rename(cx),
            ("project", Some(Edit::Submit)) => self.create_new_project(cx),
            ("edit", Some(Edit::Submit)) => self.finish_edit(cx),
            ("search", Some(Edit::Changed)) => self.update_search(),
            ("hf", Some(Edit::Submit)) => self.search_hf(cx),
            (_, Some(Edit::Changed)) if !which.is_empty() && which != "composer" && which != "project" && which != "rename" && which != "edit" && which != "hf" => self.settings_dirty = true,
            _ => {}
        }
        if result.is_some_and(|r| r != Edit::Ignored) {
            cx.stop_propagation();
        }
        cx.notify();
    }

    fn update_search(&mut self) {
        let q = self.search.text.trim().to_lowercase();
        self.search_hits = if q.is_empty() {
            None
        } else {
            let mut hits: HashSet<String> = commands::search_chats(self.s(), q.clone()).unwrap_or_default().into_iter().collect();
            hits.extend(self.chats.iter().filter(|c| c.title.to_lowercase().contains(&q)).map(|c| c.id.clone()));
            Some(hits)
        };
    }

    pub fn finish_rename(&mut self, cx: &mut Context<Self>) {
        if let (Some(r), Some(o)) = (self.renaming.take(), self.open.as_mut()) {
            let title = r.text.trim().to_string();
            if !title.is_empty() {
                o.chat.title = title.clone();
                let id = o.chat.id.clone();
                if let Err(e) = commands::rename_chat(State(&self.st), id, title) {
                    self.toast(e, true);
                }
                self.refresh_lists();
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------------------------------------
    // Sidebar
    // ------------------------------------------------------------------------------------------

    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let pulse = self.pulse();
        let busy_engine = !self.info.image_model.is_empty() || matches!(self.info.state.as_str(), "starting" | "runtime");
        let nav = |id: &'static str, name: &'static str, label: &'static str, page: Page, me: &Self, cx: &mut Context<Self>| {
            let on = me.page == page;
            let hover = t.surface3;
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(34.))
                .px(px(10.))
                .rounded(px(9.))
                .text_size(px(13.5))
                .cursor_pointer()
                .when(on, |d| d.bg(t.surface2).text_color(t.text).font_weight(FontWeight::MEDIUM))
                .when(!on, move |d| d.text_color(t.text2).hover(move |s| s.bg(hover)))
                .child(icon(name, 17., if on { t.accent } else { t.text3 }))
                .child(label)
                .on_click(cx.listener(move |me, _, _, cx| {
                    me.page = page;
                    me.page_scroll = ScrollHandle::new();
                    if page == Page::Models || page == Page::Engine {
                        me.refresh_models();
                    }
                    if page == Page::Settings {
                        me.mcp = commands::mcp_status(me.s());
                        me.api_line = commands::api_status(me.s());
                    }
                    cx.notify();
                }))
        };

        let open_id = self.open.as_ref().map(|o| o.chat.id.clone());
        let busy_ids: HashSet<String> = self.st.generations.lock().keys().cloned().collect();
        let projects: HashMap<String, (String, String)> = self.projects.iter().map(|p| (p.id.clone(), (p.name.clone(), p.folder.clone()))).collect();
        let shown: Vec<Chat> = self.chats.iter().filter(|c| self.search_hits.as_ref().is_none_or(|h| h.contains(&c.id))).cloned().collect();

        let mut list = div().flex().flex_col().gap(px(1.));
        let mut last_pinned = None;
        for c in shown {
            if last_pinned != Some(c.pinned) {
                list = list.child(
                    div()
                        .px(px(10.))
                        .pt(px(10.))
                        .pb(px(4.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text3)
                        .child(if c.pinned { "PINNED" } else { "CHATS" }),
                );
                last_pinned = Some(c.pinned);
            }
            let on = open_id.as_deref() == Some(c.id.as_str());
            let id = c.id.clone();
            let hover = t.surface3;
            let busy = busy_ids.contains(&c.id);
            let project = c.project_id.as_ref().and_then(|p| projects.get(p)).cloned();
            list = list.child(
                div()
                    .id(SharedString::from(format!("chat-{}", c.id)))
                    .group("row")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(34.))
                    .px(px(10.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.surface2))
                    .when(!on, move |d| d.hover(move |s| s.bg(hover)))
                    .child(if busy { widgets::dot(t.glow, 7.).into_any_element() } else { icon(if project.is_some() { "folder" } else { "chat" }, 15., t.text3).into_any_element() })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(13.))
                            .text_color(if on { t.text } else { t.text2 })
                            .child(c.title.clone()),
                    )
                    .when_some(project, |d, (name, folder)| d.tooltip(widgets::tip(vec![format!("Project: {name}"), folder], t.dark)))
                    .on_click(cx.listener(move |me, _, window, cx| {
                        me.open_chat(&id, cx);
                        window.focus(&me.composer.focus);
                    })),
            );
        }

        let status = self.engine_status();
        div()
            .w(px(272.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .pt(px(16.))
                    .pb(px(12.))
                    .child(img(widgets::logo()).size(px(30.)).rounded(px(7.)))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::BOLD).child("Lumen"))
                    .child(div().ml_auto().child(widgets::chip(t, format!("v{}", self.version), t.text3))),
            )
            .child(
                div().px(px(12.)).pb(px(8.)).child(
                    widgets::icon_button("new-chat", "plus", "New chat", Kind::Primary, true, t)
                        .w_full()
                        .tooltip(widgets::tip(vec!["New chat".into(), "Ctrl+N".into()], t.dark))
                        .on_click(cx.listener(|me, _, window, cx| me.new_chat(None, window, cx))),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .px(px(8.))
                    .child(nav("nav-chat", "chat", "Chat", Page::Chat, self, cx))
                    .child(nav("nav-models", "cube", "Models", Page::Models, self, cx))
                    .child(nav("nav-engine", "server", "Engine", Page::Engine, self, cx))
                    .child(nav("nav-settings", "gear", "Settings", Page::Settings, self, cx))
                    .child(nav("nav-about", "sparkle", "About & updates", Page::About, self, cx)),
            )
            .child(
                div()
                    .px(px(12.))
                    .pt(px(12.))
                    .pb(px(4.))
                    .flex()
                    .child(div().flex_1().min_w(px(0.)).child(self.search.field("search", t, window).h(px(32.)))),
            )
            .child(div().id("chat-list").flex_1().min_h(px(0.)).overflow_y_scroll().px(px(8.)).pb(px(8.)).child(self.render_projects(cx)).child(list))
            .child(
                div()
                    .id("engine-foot")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(14.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(t.line)
                    .cursor_pointer()
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.page = Page::Engine;
                        me.page_scroll = ScrollHandle::new();
                        me.refresh_models();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(12.5))
                            .child(widgets::dot(status.1, 8.).when(busy_engine, |d| d.opacity(pulse)))
                            .child(div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(status.0)),
                    )
                    .child(div().text_size(px(11.)).text_color(t.text3).child("Made by Akulav")),
            )
    }

    /// (text, colour) for the engine's state.
    pub fn engine_status(&self) -> (String, gpui::Rgba) {
        let t = self.theme;
        let i = &self.info;
        let model = i.model.clone().unwrap_or_default().trim_end_matches(".gguf").to_string();
        match i.state.as_str() {
            // a picture is being made: the chat model may be away for it, and comes back by itself
            _ if !i.image_model.is_empty() => (format!("Image model: {}", i.image_model), t.glow),
            "ready" => (model, t.good),
            "starting" => (format!("Loading {model}… {:.0}%", i.progress * 100.0), t.warn),
            "runtime" => (i.message.clone(), t.warn),
            "error" => ("Engine error: see the Engine page".into(), t.bad),
            _ if i.idle_unloaded_min > 0 => (format!("Unloaded after {} idle min", i.idle_unloaded_min), t.text3),
            _ => ("No model loaded".into(), t.text3),
        }
    }

    fn on_drop(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        for p in paths {
            if p.is_dir() {
                match commands::open_folder(self.app.clone(), State(&self.st), p.to_string_lossy().into_owned()) {
                    Ok(v) => {
                        // the open chat (if it hasn't started elsewhere) works in that folder; else a new chat does
                        let reuse = self.open.as_ref().is_some_and(|o| !o.busy && (o.messages.is_empty() || o.chat.project_id.is_none()));
                        self.project_opened(&v, reuse, cx);
                    }
                    Err(e) => self.toast(e, true),
                }
            } else if p.is_file() {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.attachments.push(crate::chat::Attachment { name, path: Some(p.to_string_lossy().into_owned()), data: None });
                self.page = Page::Chat;
            }
        }
        cx.notify();
    }

    /// 0.35..1, breathing: for whatever is running.
    pub fn pulse(&self) -> f32 {
        let s = self.born.elapsed().as_secs_f32();
        0.675 + 0.325 * (s * 4.2).sin()
    }

    /// Messages in the lower right corner. An exact width, so long text wraps inside the box (measured without one,
    /// it kept the height of a single line and ran out of it).
    fn render_toasts(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let width = (f32::from(window.viewport_size().width) - 36.).clamp(220., 380.);
        let now = Instant::now();
        let mut moving = false;
        let items: Vec<_> = self
            .toasts
            .iter()
            .enumerate()
            .map(|(i, toast)| {
                let enter = ease_out(toast.since.elapsed().as_secs_f32() / 0.22);
                let leave = (toast.until.saturating_duration_since(now).as_secs_f32() / TOAST_FADE.as_secs_f32()).min(1.0);
                moving |= enter < 1.0;
                let color = if toast.bad { t.bad } else { t.good };
                let (text, full) = (toast.text.clone(), toast.full.clone());
                let close = toast.text.clone();
                div()
                    .id(("toast", i))
                    .occlude()
                    .relative()
                    .left(px((1.0 - enter) * 28.))
                    .opacity(enter.min(leave))
                    .w(px(width))
                    .flex()
                    .gap(px(10.))
                    .p(px(12.))
                    .rounded(px(12.))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.line2)
                    .shadow_lg()
                    .child(div().flex_none().size(px(24.)).rounded(px(12.)).bg(gpui::Rgba { a: 0.14, ..color }).flex().items_center().justify_center().child(icon(if toast.bad { "warn" } else { "check" }, 14., color)))
                    .child(
                        div()
                            .w(px(width - 26. - 24. - 10. - 10. - 24.))
                            .flex_none()
                            .pt(px(2.))
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .when(toast.bad, |d| d.child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("That didn't work")))
                            .child(div().w_full().text_size(px(12.5)).line_height(px(18.)).text_color(if toast.bad { t.text2 } else { t.text }).child(text))
                            .when(toast.bad, |d| {
                                d.child(div().flex().child(
                                    div()
                                        .id(("toast-copy", i))
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .text_color(t.accent)
                                        .hover(|s| s.opacity(0.7))
                                        .child("Copy details")
                                        .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(full.clone()))),
                                ))
                            }),
                    )
                    .child(
                        div().id(("toast-x", i)).flex_none().size(px(24.)).rounded(px(7.)).flex().items_center().justify_center().cursor_pointer().hover(move |s| s.bg(t.surface3)).child(icon("x", 13., t.text3)).on_click(cx.listener(move |me, _, _, cx| {
                            me.toasts.retain(|x| x.text != close);
                            cx.notify();
                        })),
                    )
            })
            .collect();
        if moving {
            window.request_animation_frame();
        }
        div().absolute().bottom(px(18.)).right(px(18.)).flex().flex_col().gap(px(8.)).children(items)
    }
}

/// How long a corner message takes to fade out.
const TOAST_FADE: Duration = Duration::from_millis(300);

/// 0..1 → 0..1, quick at first and settling softly.
pub fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

fn m_is_tool(msgs: &[Message]) -> bool {
    msgs.last().is_some_and(|m| m.role == "tool")
}

#[cfg(windows)]
pub fn hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

impl Render for Lumen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        self.apply_mouse();
        let page = match self.page {
            Page::Chat => self.render_chat(window, cx).into_any_element(),
            Page::Models => self.render_models(window, cx).into_any_element(),
            Page::Engine => self.render_engine_page(window, cx).into_any_element(),
            Page::Settings => self.render_settings(window, cx).into_any_element(),
            Page::About => self.render_about(window, cx).into_any_element(),
        };
        // another page or chat fades in
        let chat = self.open.as_ref().map(|o| o.chat.id.clone());
        if self.shown.0 != self.page || self.shown.1 != chat {
            self.shown = (self.page, chat, Instant::now());
        }
        let shown = ease_out(self.shown.2.elapsed().as_secs_f32() / 0.18);
        if shown < 1.0 {
            window.request_animation_frame();
        }
        let sidebar = self.render_sidebar(window, cx);
        div()
            .id("root")
            .track_focus(&self.focus)
            .key_context("Lumen")
            .on_key_down(cx.listener(Self::on_key))
            // files dropped on the window are attached; a dropped folder becomes the chat's project
            .on_drop(cx.listener(|me, paths: &gpui::ExternalPaths, _, cx| me.on_drop(paths.paths().to_vec(), cx)))
            .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.border_2().border_color(t.brand_a))
            .on_mouse_down(MouseButton::Left, cx.listener(|me, _, _, cx| {
                if me.assistant_menu || me.folder_menu {
                    me.assistant_menu = false;
                    me.folder_menu = false;
                    cx.notify();
                }
            }))
            .size_full()
            .relative()
            .flex()
            .bg(t.bg)
            .text_color(t.text)
            .font_family(FONT)
            .child(sidebar)
            .child(div().flex_1().min_w(px(0.)).h_full().opacity(0.25 + 0.75 * shown).child(page))
            .child(self.render_toasts(window, cx))
            .children(self.new_project.as_ref().map(|p| self.render_new_project(p, window, cx)))
            .when_some(self.confirm_delete.clone(), |d, (kind, id)| d.child(self.render_delete_dialog(kind, id, cx)))
    }
}

impl Lumen {
    fn render_delete_dialog(&self, kind: String, id: String, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let (title, body) = match kind.as_str() {
            "chat" => ("Delete this chat?", "Its messages are deleted for good."),
            "model" => ("Delete this model?", "The file is removed from the models folder; you can download it again."),
            _ => ("Delete?", ""),
        };
        div()
            .id("modal")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000080))
            .child(
                widgets::card(t)
                    .w(px(420.))
                    .shadow_lg()
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(px(13.)).text_color(t.text2).child(body))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(widgets::button("cancel-del", "Cancel", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                                me.confirm_delete = None;
                                cx.notify();
                            })))
                            .child(widgets::button("do-del", "Delete", Kind::Danger, true, t).on_click(cx.listener(move |me, _, _, cx| {
                                me.confirm_delete = None;
                                match kind.as_str() {
                                    "chat" => {
                                        if let Err(e) = commands::delete_chat(State(&me.st), id.clone()) {
                                            me.toast(e, true);
                                        }
                                        if me.open.as_ref().is_some_and(|o| o.chat.id == id) {
                                            me.open = None;
                                            me.live = None;
                                        }
                                        me.refresh_lists();
                                        if let Some(first) = me.chats.first().map(|c| c.id.clone()) {
                                            me.open_chat(&first, cx);
                                        }
                                    }
                                    "model" => {
                                        let app = me.app.clone();
                                        let file = id.clone();
                                        me.run(cx, async move { commands::delete_model(app, file).await }, |me, r, _| {
                                            if let Err(e) = r {
                                                me.toast(e, true);
                                            }
                                            me.refresh_models();
                                        });
                                    }
                                    _ => {}
                                }
                                cx.notify();
                            }))),
                    ),
            )
    }
}
