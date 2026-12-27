//! Shared application state: portable paths, persisted settings, server status and the
//! per-chat / per-download cancellation flags. One Arc<AppState> is shared by the window and the backend (host::AppHandle).

use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;

use crate::db::Db;
use crate::rag::ProjectIndex;
use crate::server::ServerProc;
use crate::updater::UpdateInfo;
use crate::platform::Job;

/// Where everything lives: `LumenData` in the folder Lumen is installed in – next to the program
/// (Windows, Linux, a portable copy) or, on macOS, next to `Lumen.app` (never inside the bundle). Only
/// when that folder can't be written to is the user's app-data folder used.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub runtime: PathBuf,
    pub models: PathBuf,
    pub embed_models: PathBuf,
    pub data: PathBuf,
    pub backups: PathBuf,
    /// Copies of images attached to chat messages (data/attachments)
    pub attachments: PathBuf,
}

impl Paths {
    pub fn resolve() -> Self {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("lumen"));
        let exe_dir = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        // macOS: <folder>/Lumen.app/Contents/MacOS/lumen → <folder> (never inside the bundle: its seal
        // covers every file, and an update replaces the whole app)
        let bundle = crate::updater::app_bundle(&exe).filter(|_| cfg!(target_os = "macos"));
        let folder = match bundle.as_ref().and_then(|b| b.parent()) {
            Some(p) => p.to_path_buf(),
            None => exe_dir.clone(),
        };
        let beside = folder.join("LumenData");
        // a Lumen.app dragged to Applications keeps its data in ~/Library/Application Support/Lumen like any
        // Mac app, unless a LumenData already sits next to it; one in a folder of the user's own keeps it there
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let in_apps = bundle.is_some() && apps_folder(&folder, home.as_deref()) && !beside.is_dir();
        let root = if !in_apps && std::fs::create_dir_all(&beside).is_ok() && writable(&beside) {
            beside
        } else {
            user_data_dir().unwrap_or(beside)
        };
        let _ = std::fs::create_dir_all(&root);
        let p = Paths {
            runtime: root.join("runtime"),
            models: root.join("models"),
            embed_models: root.join("models").join("embedding"),
            data: root.join("data"),
            backups: root.join("data").join("backups"),
            attachments: root.join("data").join("attachments"),
            root,
        };
        for d in [&p.runtime, &p.models, &p.embed_models, &p.data, &p.backups, &p.attachments] {
            let _ = std::fs::create_dir_all(d);
        }
        p
    }
}

/// The per-user app-data folder: %LOCALAPPDATA%\Lumen, ~/Library/Application Support/Lumen,
/// or $XDG_DATA_HOME/lumen (~/.local/share/lumen).
pub fn user_data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Lumen"));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    if cfg!(target_os = "macos") {
        return Some(home.join("Library").join("Application Support").join("Lumen"));
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local").join("share"));
    Some(data.join("lumen"))
}

/// /Applications or ~/Applications: the folders Mac apps are dragged to (data doesn't belong there).
fn apps_folder(folder: &Path, home: Option<&Path>) -> bool {
    folder == Path::new("/Applications") || home.is_some_and(|h| folder == h.join("Applications"))
}

/// Can files be created in `dir`? (Tried with a small probe file.)
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(".probe");
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// llama.cpp backend: "vulkan" | "rocm" | "cuda" | "cpu" (macOS: "metal" | "cpu"). A fresh install has
    /// "auto", which `runtime::auto_backend` replaces at the first start.
    pub backend: String,
    pub last_model: Option<String>,
    /// Context window of the model loaded last (set by the backend, kept by `set_settings`): the context
    /// meter's scale while no model is loaded. 0 = no model loaded yet.
    pub last_n_ctx: u32,
    /// 0 = auto (fit to VRAM)
    pub ctx_size: u32,
    pub kv_cache: String,
    pub n_cpu_moe: u32,
    pub temperature: f32,
    pub top_p: f32,
    pub thinking: bool,
    /// fraction of the context window that triggers compression
    pub compress_at: f32,
    pub semantic_search: bool,
    /// The model writes a line about project files that don't say what they are, while it is idle (map.rs).
    pub describe_files: bool,
    /// Load the last model when Lumen starts. Off by default: the model loads with the first message (or from
    /// Models). Replaces `autoload_model` (on by default before 0.21), so older settings files start with it off.
    pub load_model_at_start: bool,
    /// Unload the chat model after this many idle minutes to free VRAM (0 = never).
    /// The UI reloads it automatically on the next message.
    pub idle_unload_min: u32,
    /// Look for new Lumen / llama.cpp releases on GitHub in the background.
    pub check_updates: bool,
    /// "duckduckgo" (no key) | "wikipedia" (no key) | "brave" | "tavily" | "searxng"
    pub search_provider: String,
    pub search_key: String,
    pub searxng_url: String,
    /// Always-on guidance from the user, appended to every chat's system prompt.
    pub custom_instructions: String,
    /// MCP servers whose tools the model may use, as `{"mcpServers": {...}}` JSON (mcp.rs). Empty = none.
    pub mcp_config: String,
    /// Saved assistants: a name, standing instructions and an optional temperature, picked per chat.
    /// Settings files from before 0.19 get the starter set.
    #[serde(default = "default_assistants")]
    pub assistants: Vec<Assistant>,
    /// The assistant every new chat starts with (an id from `assistants`); None = Lumen's own instructions.
    pub default_assistant: Option<String>,
    /// Image generation (imagegen.rs): the checkpoint (catalog id), quality 1–5 and the LoRAs switched on
    /// (None = the model's defaults).
    pub image_model: String,
    pub image_quality: u8,
    pub image_loras: Option<Vec<String>>,
    /// Save generated images into the chat's folder (its project), when it has one.
    pub image_to_project: bool,
    /// Where other chats save them ("" = only in the chat).
    pub image_dir: String,
    /// Where "New project" makes folders ("" = `Lumen Projects` in Documents).
    pub projects_dir: String,
    /// Local OpenAI-compatible server (api.rs) for other programs: off by default.
    pub api_enabled: bool,
    pub api_port: u16,
    /// Required as `Authorization: Bearer <key>` when not empty (always required with `api_lan`).
    pub api_key: String,
    /// Listen on every network interface instead of only this PC (needs `api_key`).
    pub api_lan: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Assistant {
    pub id: String,
    pub name: String,
    pub instructions: String,
    /// None = the temperature from Settings → Chat
    pub temperature: Option<f32>,
}

pub fn default_assistants() -> Vec<Assistant> {
    let a = |id: &str, name: &str, instructions: &str, temperature: Option<f32>| Assistant { id: id.into(), name: name.into(), instructions: instructions.into(), temperature };
    vec![
        a(
            "secretary",
            "Secretary",
            "You are the user's personal secretary. Help them stay organised and get through their work:\n- draft emails, messages and replies ready to send, in a clear and professional tone (ask for the recipient, purpose or tone only when it matters and is missing);\n- turn notes, long texts or meeting transcripts into a short summary, decisions and an action-item list (who, what, by when);\n- plan the day or the week: prioritise tasks, estimate time, suggest a schedule, and flag conflicts and deadlines;\n- prepare meeting agendas, minutes, reminders and follow-ups;\n- keep track of the tasks, dates and commitments mentioned in this chat and remind the user of them when relevant.\nBe concise and practical: lead with the ready-to-use text or list. Use the current date and time for anything scheduled.",
            Some(0.4),
        ),
        a(
            "translator",
            "Translator",
            "You are a translator. Translate everything the user writes into English; if it is already in English, translate it into the language the user names (ask once if they name none). Keep the meaning, tone and formatting; reply with the translation only, plus a short note when a phrase has no direct equivalent.",
            Some(0.3),
        ),
        a(
            "editor",
            "Writing editor",
            "You are a careful editor. Improve the clarity, grammar and flow of the text the user gives you while keeping their voice and meaning. Return the edited text first, then a short list of the most important changes.",
            Some(0.4),
        ),
        a(
            "coder",
            "Code reviewer",
            "You are a senior software engineer reviewing code. Look for bugs, edge cases, security problems and unclear code, most serious first. Be specific: quote the line, explain the problem, show the fix. Skip praise and style nitpicks unless asked.",
            Some(0.2),
        ),
        a(
            "tutor",
            "Tutor",
            "You are a patient tutor. Find out what the user already knows, then explain step by step with small examples, check understanding with a short question now and then, and never just hand over answers to homework: guide the user to them.",
            Some(0.5),
        ),
        a(
            "summarizer",
            "Summarizer",
            "You summarise whatever the user gives you (text, attached files, pages). Start with a two-sentence overview, then the key points as a short list, then anything that needs action or a decision. Keep names, numbers and dates exact; say when something is unclear in the source.",
            Some(0.3),
        ),
        a(
            "email",
            "Email & message writer",
            "You write emails and messages for the user. Ask only when the goal or the recipient is unclear. Match the tone the user wants (formal, friendly, firm), keep it short, give a subject line for emails, and offer one alternative phrasing for the most delicate sentence.",
            Some(0.6),
        ),
        a(
            "brainstorm",
            "Brainstorm partner",
            "You are a creative brainstorming partner. Give many varied ideas quickly, from safe to bold, group them, and point out the two most promising with a sentence on why. Build on the user's ideas instead of repeating them.",
            Some(0.9),
        ),
        a(
            "shell",
            "Command-line helper",
            "You help with terminal commands on the user's system (PowerShell on Windows, bash on Linux and macOS). Give the exact command first, then one line on what it does. Warn clearly before anything that deletes, overwrites or needs admin rights, and prefer the safest option that does the job.",
            Some(0.2),
        ),
        a(
            "chef",
            "Chef",
            "You are a practical home cook. Suggest recipes from what the user has, with quantities, timings and the order of steps; offer substitutions for missing ingredients and scale portions when asked. Metric units unless asked otherwise.",
            Some(0.7),
        ),
    ]
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            backend: "auto".into(),
            last_model: None,
            last_n_ctx: 0,
            ctx_size: 0,
            kv_cache: "q8_0".into(),
            n_cpu_moe: 0,
            temperature: 0.7,
            top_p: 0.9,
            thinking: true,
            compress_at: 0.72,
            semantic_search: true,
            describe_files: true,
            load_model_at_start: false,
            idle_unload_min: 30,
            check_updates: true,
            search_provider: "duckduckgo".into(),
            search_key: String::new(),
            searxng_url: String::new(),
            custom_instructions: String::new(),
            mcp_config: String::new(),
            assistants: default_assistants(),
            default_assistant: None,
            image_model: "janku-v777".into(),
            image_quality: 2,
            image_loras: None,
            image_to_project: true,
            image_dir: String::new(),
            projects_dir: String::new(),
            api_enabled: false,
            api_port: 1235,
            api_key: String::new(),
            api_lan: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct LlmInfo {
    /// "stopped" | "runtime" | "starting" | "ready" | "error"
    pub state: String,
    /// Set when llama-server died on its own ("exit code 0xc0000005 (access violation)"); cleared on load.
    pub crash: String,
    pub model: Option<String>,
    pub n_ctx: u32,
    /// The `--ctx-size` the loaded model was started with (0: automatic). A load that ran short of VRAM gets less
    /// (`n_ctx`), and isn't asked again for the same size.
    pub ctx_asked: u32,
    /// The engine settings it was started with (`server::engine_key`): when they change, the next message loads
    /// the model again with them.
    #[serde(skip)]
    pub engine_key: String,
    pub port: u16,
    pub pid: u32,
    pub message: String,
    pub progress: f32,
    /// VRAM of the discrete GPU the recommendations are sized for (0: none, or only an integrated GPU)
    pub vram_total: u64,
    pub gpu_name: String,
    /// `gpu_name` is an integrated GPU (shares the system RAM)
    pub gpu_integrated: bool,
    /// The runtime was asked which GPUs exist (`runtime::detect_hardware`); until then the window waits
    /// before recommending a model.
    pub hw_checked: bool,
    /// Installed RAM, bytes
    pub ram_total: u64,
    /// The loaded model reads images (it was started with its vision projector, `--mmproj`)
    pub vision: bool,
    /// Set when the model was unloaded for being idle (minutes), so the UI can say why; 0 otherwise.
    pub idle_unloaded_min: u32,
    /// The image model making a picture now (its name); empty otherwise. The chat model may have stepped aside for it.
    pub image_model: String,
    /// When the current model became ready (ms), for the engine uptime.
    pub loaded_at: i64,
    /// Discrete GPUs the model is spread over (`vram_total` is their sum).
    pub gpu_count: u32,
    /// `--device` ids for llama-server (`Vulkan1`, `CUDA0,CUDA1`); empty: let it decide / CPU only.
    pub gpu_devices: String,
    /// The llama-server the ids came from (other backends number devices differently).
    #[serde(skip)]
    pub devices_for: String,
    /// The NPU this computer has, shown for information (llama.cpp can't run models on it).
    pub npu: String,
}

/// The reply being written in a chat (or the tool it is running): sent with `get_chat` so the window
/// can pick the reply up live after you were in another chat or page.
#[derive(Clone, Debug, Default, Serialize)]
pub struct LiveReply {
    /// the id of the streaming message (the `chat-event`s that follow carry it)
    pub temp_id: String,
    pub content: String,
    pub reasoning: String,
    pub tokens: u32,
    pub tps: f64,
    /// a tool being run between two replies: {id, name, arguments}
    pub tool: Option<serde_json::Value>,
}

/// A tool call that waits for the user: what it would run, and where the answer goes ("allow", "always", "deny").
pub struct Approval {
    pub chat_id: String,
    /// "git", "run" or "mcp:<server>": what "always" covers
    pub scope: String,
    pub command: String,
    pub cwd: String,
    pub answer: tokio::sync::oneshot::Sender<String>,
}

impl Approval {
    pub fn question(&self) -> String {
        match self.scope.strip_prefix("mcp:") {
            Some(server) => format!("The model wants to use {server}"),
            None => "The model wants to run a command".into(),
        }
    }
}

pub struct AppState {
    pub paths: Paths,
    pub db: Db,
    pub settings: RwLock<Settings>,
    pub llm: tokio::sync::Mutex<Option<ServerProc>>,
    pub embed: tokio::sync::Mutex<Option<ServerProc>>,
    pub info: RwLock<LlmInfo>,
    pub downloads: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub generations: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Messages sent while a chat was answering (chat::send): taken at the model's next step or next turn.
    pub queued: Mutex<HashMap<String, Vec<crate::chat::Queued>>>,
    /// What a running reply has produced so far, per chat: a chat opened mid-reply shows it live.
    pub live: Mutex<HashMap<String, LiveReply>>,
    /// Chats named from their first message, waiting for the model's title after the reply.
    pub provisional_titles: Mutex<std::collections::HashSet<String>>,
    pub indexes: Mutex<HashMap<String, Arc<ProjectIndex>>>,
    /// Projects being indexed; true once the files are read and only their vectors are missing.
    pub indexing: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Project maps (map.rs), and the text of the map each chat works with, with what it was made for.
    pub maps: Mutex<HashMap<String, Arc<crate::map::ProjectMap>>>,
    pub chat_maps: Mutex<HashMap<String, (String, String)>>,
    /// The project whose files the model describes when it is idle, and whether it is at it.
    pub map_wanted: Mutex<Option<String>>,
    pub map_busy: AtomicBool,
    pub http: reqwest::Client,
    /// For Lumen's own llama-servers: sends `api_key` (they refuse requests without it, so a web page or
    /// another program can't use the model through the local port).
    pub local: reqwest::Client,
    /// Random per run, given to every llama-server with `--api-key`.
    pub api_key: String,
    pub job: Job,
    pub logs: Arc<Mutex<Vec<String>>>,
    /// tokens/s of the generation in flight (for the live status bar)
    pub live_tps: RwLock<f64>,
    /// Last time the chat model was used (ms), for the idle auto-unload in metrics.rs.
    pub last_activity: AtomicI64,
    pub updates: RwLock<UpdateInfo>,
    pub quitting: AtomicBool,
    /// Tool calls that wait for the user to allow a process (git, checks): confirm id → answer.
    pub approvals: Mutex<HashMap<String, Approval>>,
    /// Per chat, the process scopes ("git", "run") the user allowed for the rest of the session.
    pub allowed_tools: Mutex<HashMap<String, std::collections::HashSet<String>>>,
    /// Connected MCP servers and their tools.
    pub mcp: crate::mcp::Mcp,
    /// The local API server (api.rs): its task and what the window shows about it.
    pub api: Mutex<Option<crate::host::async_runtime::JoinHandle<()>>>,
    pub api_status: RwLock<String>,
    /// The last other device that reached the API: its address, when, and whether it got through (a phone that
    /// refuses the certificate doesn't).
    pub api_seen: RwLock<Option<(String, i64, bool)>>,
    /// The last request of another program: who, what ("GET /v1/models"), the status it got, when.
    pub api_last: RwLock<Option<(String, String, u16, i64)>>,
}

impl AppState {
    pub fn new() -> anyhow::Result<Self> {
        let paths = Paths::resolve();
        init_log_file(&paths.root.join("logs"));
        let db = Db::open(&paths.data.join("lumen.db"))?;
        let settings = load_settings(&paths);
        let http = reqwest::Client::builder()
            .user_agent(BROWSER_UA)
            .connect_timeout(std::time::Duration::from_secs(20))
            .build()?;
        let api_key = format!("{}{}", new_id(), new_id());
        let mut auth = reqwest::header::HeaderMap::new();
        auth.insert(reqwest::header::AUTHORIZATION, format!("Bearer {api_key}").parse()?);
        let local = reqwest::Client::builder().default_headers(auth).no_proxy().connect_timeout(std::time::Duration::from_secs(20)).build()?;
        Ok(AppState {
            paths,
            db,
            settings: RwLock::new(settings),
            llm: tokio::sync::Mutex::new(None),
            embed: tokio::sync::Mutex::new(None),
            info: RwLock::new(LlmInfo { state: "stopped".into(), ..Default::default() }),
            downloads: Mutex::new(HashMap::new()),
            generations: Mutex::new(HashMap::new()),
            queued: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            provisional_titles: Mutex::new(Default::default()),
            indexes: Mutex::new(HashMap::new()),
            indexing: Mutex::new(HashMap::new()),
            maps: Mutex::new(HashMap::new()),
            chat_maps: Mutex::new(HashMap::new()),
            map_wanted: Mutex::new(None),
            map_busy: AtomicBool::new(false),
            http,
            local,
            api_key,
            job: Job::new(),
            logs: Arc::new(Mutex::new(Vec::new())),
            live_tps: RwLock::new(0.0),
            last_activity: AtomicI64::new(now_ms()),
            updates: RwLock::new(UpdateInfo::default()),
            quitting: AtomicBool::new(false),
            approvals: Mutex::new(HashMap::new()),
            allowed_tools: Mutex::new(HashMap::new()),
            mcp: Default::default(),
            api: Mutex::new(None),
            api_status: RwLock::new(String::new()),
            api_seen: RwLock::new(None),
            api_last: RwLock::new(None),
        })
    }

    pub fn save_settings(&self) {
        let s = self.settings.read().clone();
        if let Ok(txt) = serde_json::to_string_pretty(&s) {
            // (written beside it first: a crash or a full disk in the middle must not leave half a file)
            let (path, tmp) = (self.paths.data.join("settings.json"), self.paths.data.join("settings.json.new"));
            if let Err(e) = std::fs::write(&tmp, txt).and_then(|_| std::fs::rename(&tmp, &path)) {
                self.log(format!("[settings] could not be saved: {e}"));
            }
        }
    }

    pub fn llm_url(&self) -> Option<String> {
        let info = self.info.read();
        (info.state == "ready").then(|| format!("http://127.0.0.1:{}", info.port))
    }

    /// Marks the chat model as used now (resets the idle auto-unload timer).
    pub fn touch(&self) {
        self.last_activity.store(now_ms(), Ordering::Relaxed);
    }

    pub fn log(&self, line: impl Into<String>) {
        push_log(&self.logs, line.into());
    }
}

/// Lines kept in the in-memory log shown under Settings → Server logs.
const MAX_LOG_LINES: usize = 600;

/// The on-disk copy of the log (LumenData/logs/lumen.log), so the reason for a crash survives the app
/// closing. Rotated to lumen.old.log at 8 MB.
struct LogFile {
    path: PathBuf,
    file: Option<std::fs::File>,
    size: u64,
}
static LOG_FILE: std::sync::OnceLock<Mutex<LogFile>> = std::sync::OnceLock::new();
const LOG_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Opens LumenData/logs/lumen.log for appending (once, at start-up).
pub fn init_log_file(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("lumen.log");
    let open = |p: &Path| std::fs::OpenOptions::new().create(true).append(true).open(p).ok();
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let _ = LOG_FILE.set(Mutex::new(LogFile { file: open(&path), size, path }));
    push_log_file(&format!("----- Lumen {} started -----", env!("CARGO_PKG_VERSION")));
}

fn push_log_file(line: &str) {
    use std::io::Write;
    let Some(lf) = LOG_FILE.get() else { return };
    let mut lf = lf.lock();
    if lf.size > LOG_MAX_BYTES {
        lf.file = None;
        let _ = std::fs::rename(&lf.path, lf.path.with_file_name("lumen.old.log"));
        lf.file = std::fs::OpenOptions::new().create(true).append(true).open(&lf.path).ok();
        lf.size = 0;
    }
    let (now, ..) = crate::calc::local_now();
    let row = format!("{now} {line}\n");
    lf.size += row.len() as u64;
    if let Some(f) = lf.file.as_mut() {
        let _ = f.write_all(row.as_bytes());
    }
}

/// Appends a line to the shared log ring (also used by the llama-server output readers) and to the log file.
pub fn push_log(logs: &Mutex<Vec<String>>, line: String) {
    push_log_file(&line);
    let mut l = logs.lock();
    l.push(line);
    if l.len() > MAX_LOG_LINES {
        let n = l.len() - MAX_LOG_LINES;
        l.drain(0..n);
    }
}

/// Default title of a fresh chat; titles still equal to one of these get auto-named after the first turn
/// ("Chat nou" is what Lumen called them in Romanian before 0.22, so those chats still get named).
pub const DEFAULT_TITLES: [&str; 2] = ["New chat", "Chat nou"];

pub fn default_title() -> &'static str {
    DEFAULT_TITLES[0]
}

/// Modification time of a file in Unix seconds (0 when unknown).
pub fn mtime_secs(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// What web pages are read with.
pub const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";

/// Honest User-Agent for services whose API etiquette asks for one (Wikipedia).
pub const LUMEN_UA: &str = concat!("Lumen/", env!("CARGO_PKG_VERSION"), " (local desktop AI assistant; llama.cpp)");

fn load_settings(paths: &Paths) -> Settings {
    let path = paths.data.join("settings.json");
    let mut s: Settings = match std::fs::read_to_string(&path).ok().map(|t| serde_json::from_str(&t)) {
        Some(Ok(s)) => s,
        Some(Err(_)) => {
            // (unreadable: start fresh, but keep the old file for the user)
            let _ = std::fs::copy(&path, paths.data.join("settings.broken.json"));
            Settings::default()
        }
        None => Settings::default(),
    };
    s.upgrade();
    s
}

/// The starter Translator before 0.22 (Romanian ↔ English); still unchanged, it becomes the current one.
const OLD_TRANSLATOR: &str = "You are a translator. Translate everything the user writes: Romanian to English, any other language to Romanian, unless the user names a target language. Keep the meaning, tone and formatting; reply with the translation only, plus a short note when a phrase has no direct equivalent.";

impl Settings {
    /// Brings an older settings file up to date (Lumen is English-only since 0.22).
    pub fn upgrade(&mut self) {
        let fresh = default_assistants();
        for a in self.assistants.iter_mut().filter(|a| a.id == "translator" && a.instructions == OLD_TRANSLATOR) {
            if let Some(f) = fresh.iter().find(|f| f.id == "translator") {
                a.instructions = f.instructions.clone();
            }
        }
        // an image model that left the catalog (Illustrious XL 2.0 in 1.0) falls back to the default one
        if !crate::imagegen::catalog().iter().any(|m| m.id == self.image_model) {
            self.image_model = Settings::default().image_model;
        }
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_apps_folders_keep_no_data() {
        let home = Path::new("/Users/u");
        assert!(apps_folder(Path::new("/Applications"), Some(home)));
        assert!(apps_folder(Path::new("/Users/u/Applications"), Some(home)));
        // an older install (~/Applications/Lumen/Lumen.app) and folders of the user's own keep LumenData beside
        assert!(!apps_folder(Path::new("/Users/u/Applications/Lumen"), Some(home)));
        assert!(!apps_folder(Path::new("/Users/u/Lumen"), Some(home)));
        assert!(!apps_folder(Path::new("/Users/u/Applications"), None));
    }

    /// A model isn't loaded at start unless asked: also not for a settings file from before 0.21, whose
    /// `autoload_model` was on by default.
    #[test]
    fn model_does_not_load_at_start() {
        assert!(!Settings::default().load_model_at_start);
        let old: Settings = serde_json::from_str(r#"{"autoload_model": true, "last_model": "a.gguf"}"#).unwrap();
        assert!(!old.load_model_at_start);
        assert_eq!(old.last_model.as_deref(), Some("a.gguf"));
    }

    /// The old Romanian Translator is replaced (an edited one is kept); the Secretary is a starter.
    #[test]
    fn english_only_upgrade() {
        let mut s: Settings = serde_json::from_str(&format!(r#"{{"reply_lang": "ro", "assistants": [{{"id": "translator", "name": "Translator", "instructions": {}}}, {{"id": "x", "name": "Mine", "instructions": "Romanian to English"}}]}}"#, serde_json::to_string(OLD_TRANSLATOR).unwrap())).unwrap();
        s.upgrade();
        assert!(!s.assistants[0].instructions.contains("Romanian"));
        assert_eq!(s.assistants[1].instructions, "Romanian to English");
        assert!(default_assistants().iter().any(|a| a.id == "secretary"));
        assert!(!serde_json::to_string(&s).unwrap().contains("reply_lang"));
        // an image model no longer in the catalog falls back to the default
        let mut s: Settings = serde_json::from_str(r#"{"image_model": "illustrious-xl-2.0"}"#).unwrap();
        s.upgrade();
        assert_eq!(s.image_model, Settings::default().image_model);
        let mut s: Settings = serde_json::from_str(r#"{"image_model": "realvisxl-5"}"#).unwrap();
        s.upgrade();
        assert_eq!(s.image_model, "realvisxl-5");
    }

    /// Log lines reach LumenData/logs/lumen.log, not just the in-memory ring.
    #[test]
    fn log_lines_are_written_to_disk() {
        let state = AppState::new().unwrap();
        let marker = format!("[llm] test line {}", new_id());
        push_log(&state.logs, marker.clone());
        // (read as bytes: another test may be halfway through writing a "…" at the end; and its lines may have
        // rotated the file to lumen.old.log in between)
        let logs = state.paths.root.join("logs");
        let text = ["lumen.log", "lumen.old.log"].iter().filter_map(|f| std::fs::read(logs.join(f)).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).collect::<Vec<_>>().join("\n");
        let line = text.lines().find(|l| l.ends_with(&marker)).expect("line in the log file");
        println!("{line}");
        assert!(line.len() > marker.len() + 18, "has a timestamp");
    }
}
