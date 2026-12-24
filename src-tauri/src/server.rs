//! Lifecycle of the llama-server child processes (chat model + optional embedding model).

use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use crate::host::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::state::{push_log, AppState};

pub struct ServerProc {
    pub child: Child,
    pub port: u16,
    pub pid: u32,
}

impl ServerProc {
    pub async fn kill(mut self) {
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
    }
}

pub(crate) fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(39281)
}

pub fn emit_status(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    let info = state.info.read().clone();
    let _ = app.emit("server-status", info);
}

pub(crate) fn set_status(app: &AppHandle, f: impl FnOnce(&mut crate::state::LlmInfo)) {
    {
        let state = app.state::<Arc<AppState>>();
        let mut i = state.info.write();
        f(&mut i);
    }
    emit_status(app);
}

/// Size of llama-server's RAM prompt cache (`--cache-ram`, MiB) for the memory free at start.
///
/// When a request with another prompt arrives (a chat title, a summary, research steps, another
/// chat), llama-server copies the whole state of the current conversation into ordinary RAM so it
/// can come back to it. Its default allows 8 GiB, and for a 27B model a long chat is a single block
/// of several GB: once the commit limit (RAM + page file) is reached that allocation throws
/// std::bad_alloc and the request fails with "bad allocation". llama-server skips a state larger
/// than the cap before allocating it, so a quarter of the free memory (at most 4 GiB) keeps short
/// chats cached and never risks the big copies.
pub fn prompt_cache_mib(available_mib: Option<u64>) -> u64 {
    match available_mib {
        Some(free) => {
            let cap = (free / 4).min(4096);
            if cap < 256 { 0 } else { cap }
        }
        None => 1024,
    }
}

/// Spawns llama-server without a console window, tied to the app's job object, with piped output.
pub(crate) fn spawn_server(state: &AppState, exe: &Path, args: &[String]) -> Result<(Child, u32)> {
    let dir = exe.parent().unwrap_or(Path::new("."));
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    crate::platform::quiet(&mut cmd);
    // Linux builds of llama.cpp keep their .so files beside llama-server
    #[cfg(target_os = "linux")]
    {
        let mut lib = std::ffi::OsString::from(dir.as_os_str());
        if let Some(old) = std::env::var_os("LD_LIBRARY_PATH").filter(|v| !v.is_empty()) {
            lib.push(":");
            lib.push(old);
        }
        cmd.env("LD_LIBRARY_PATH", lib);
    }
    let child = cmd.spawn()?;
    let pid = child.id().unwrap_or(0);
    state.job.adopt(pid);
    Ok((child, pid))
}

pub(crate) fn spawn_logger(child: &mut Child, logs: Arc<Mutex<Vec<String>>>, tag: &'static str, progress: Option<AppHandle>) {
    let push = move |logs: &Mutex<Vec<String>>, line: String| push_log(logs, format!("[{tag}] {line}"));
    if let Some(out) = child.stdout.take() {
        let logs = logs.clone();
        tokio::spawn(async move {
            let mut r = BufReader::new(out).lines();
            while let Ok(Some(line)) = r.next_line().await {
                push(&logs, line);
            }
        });
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(async move {
            let mut r = BufReader::new(err).lines();
            while let Ok(Some(line)) = r.next_line().await {
                if let Some(app) = &progress {
                    // model loading prints dots; surface a hint of activity
                    if line.contains("load_tensors") || line.contains("llama_context") || line.contains("fit") {
                        let short: String = line.chars().take(140).collect();
                        set_status(app, |i| i.message = short);
                    }
                }
                push(&logs, line);
            }
        });
    }
}

async fn wait_healthy(http: &reqwest::Client, port: u16, child: &mut Child, logs: &Arc<Mutex<Vec<String>>>) -> Result<()> {
    let url = format!("http://127.0.0.1:{port}/health");
    for _ in 0..1200 {
        if let Ok(Some(status)) = child.try_wait() {
            let tail: Vec<String> = logs.lock().iter().rev().take(14).rev().cloned().collect();
            return Err(anyhow!("llama-server exited ({status}).\n{}", tail.join("\n")));
        }
        if let Ok(r) = http.get(&url).timeout(Duration::from_secs(2)).send().await {
            if r.status().is_success() {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err(anyhow!("timed out waiting for llama-server"))
}

/// Stop the chat model server (if any).
pub async fn stop_llm(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    let proc = state.llm.lock().await.take();
    if let Some(p) = proc {
        state.log(format!("[lumen] stopping llama-server pid {}", p.pid));
        p.kill().await;
    }
    set_status(app, |i| {
        i.state = "stopped".into();
        i.model = None;
        i.vision = false;
        i.n_ctx = 0;
        i.pid = 0;
        i.port = 0;
        i.message.clear();
        i.idle_unloaded_min = 0;
        i.loaded_at = 0;
        i.crash.clear();
    });
}

/// Describes a llama-server exit status, naming the common Windows crash codes.
fn describe_exit(status: &std::process::ExitStatus) -> String {
    let Some(code) = status.code() else { return status.to_string() };
    let hint = match code as u32 {
        0xC000_0005 => " (access violation)",
        0xC000_0409 => " (abort / failed assertion)",
        0xC000_00FD => " (stack overflow)",
        0xC000_0017 | 0xC000_012D => " (out of memory)",
        0xC000_001D => " (illegal instruction: CPU feature missing)",
        3 => " (abort / failed assertion)",
        _ => "",
    };
    if !(0..=0xFFFF).contains(&code) { format!("exit code 0x{:08x}{hint}", code as u32) } else { format!("exit code {code}{hint}") }
}

/// Marks the chat server as gone after it died on its own: status `stopped` with `crash` set, so the
/// UI says what happened and the next message reloads the model (the UI does that for `stopped`).
fn record_crash(app: &AppHandle, what: &str) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    state.log(format!("[lumen] llama-server stopped unexpectedly: {what}. The lines above are its last output."));
    set_status(app, |i| {
        i.state = "stopped".into();
        i.crash = what.to_string();
        i.message = format!("llama-server stopped unexpectedly ({what})");
        i.n_ctx = 0;
        i.pid = 0;
        i.port = 0;
        i.loaded_at = 0;
    });
}

/// Called every second by the metrics sampler: notices a chat llama-server that exited by itself
/// (crash, driver reset, killed from outside). Before this, Lumen kept showing "ready" and every
/// request failed with a connection error until the model was reloaded by hand.
pub fn check_alive(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    if state.info.read().state != "ready" {
        return;
    }
    let Ok(mut guard) = state.llm.try_lock() else { return };
    let exited = match guard.as_mut() {
        Some(p) => p.child.try_wait().ok().flatten(),
        None => return,
    };
    if let Some(status) = exited {
        guard.take();
        drop(guard);
        record_crash(app, &describe_exit(&status));
    }
}

static LOADING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static RECOVERING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// After a connection error mid-request: if llama-server died (or stopped answering), restart the
/// last model so the caller can retry. Returns Ok(true) when it restarted, Ok(false) when the server
/// is fine (a transient error: just retry).
pub async fn recover(app: &AppHandle) -> Result<bool> {
    let _one = RECOVERING.lock().await; // two chats failing at once restart it only once
    let state = app.state::<Arc<AppState>>().inner().clone();
    let model = state.info.read().model.clone().or_else(|| state.settings.read().last_model.clone()).ok_or_else(|| anyhow!("no model to restart"))?;
    let (alive, port) = {
        let mut g = state.llm.lock().await;
        match g.as_mut() {
            Some(p) => match p.child.try_wait() {
                Ok(Some(status)) => {
                    g.take();
                    drop(g);
                    record_crash(app, &describe_exit(&status));
                    (false, 0)
                }
                _ => (true, p.port),
            },
            None => (false, 0),
        }
    };
    if alive {
        let healthy = state.http.get(format!("http://127.0.0.1:{port}/health")).timeout(Duration::from_secs(5)).send().await.map(|r| r.status().is_success()).unwrap_or(false);
        if healthy {
            state.log("[lumen] connection to llama-server dropped but it is still healthy; retrying");
            return Ok(false);
        }
        state.log("[lumen] llama-server is not answering; restarting it");
    }
    state.log(format!("[lumen] restarting llama-server with {model}"));
    start_llm(app, &model).await?;
    Ok(true)
}

/// Frees VRAM after `minutes` without use (called by the metrics sampler). The status keeps the
/// reason so the UI can explain it; the next message reloads the model (`last_model`).
pub async fn unload_idle(app: &AppHandle, minutes: u32) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    state.log(format!("[lumen] unloading the model after {minutes} min idle"));
    stop_llm(app).await;
    set_status(app, |i| i.idle_unloaded_min = minutes);
}

/// The engine settings a load uses (context size, KV cache precision, MoE layers kept in RAM). The loaded model
/// keeps the key it was started with (`LlmInfo::engine_key`); a different one means a setting changed since.
pub fn engine_key(s: &crate::state::Settings) -> String {
    format!("{}|{}|{}", s.ctx_size, s.kv_cache, s.n_cpu_moe)
}

/// Load `model_file` (relative to the models folder) with the engine settings. Replaces the running model.
pub async fn start_llm(app: &AppHandle, model_file: &str) -> Result<()> {
    start_llm_with(app, model_file, 0).await
}

/// `start_llm`, with a context of at least `min_ctx` tokens (a chat whose own limit is above the engine's size).
/// `--fit on` lets llama.cpp pick GPU layers and, without a fixed size, the largest context that fits the free
/// VRAM (never below 8k); with one it keeps the size and moves more of the model to RAM instead. The resulting
/// n_ctx is read back from `/props` and drives the context meter.
pub async fn start_llm_with(app: &AppHandle, model_file: &str, min_ctx: u32) -> Result<()> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    // one load at a time: a message sent right when a picture is done used to race the reload after it. Whoever
    // waited for the same model takes the one that just loaded.
    let _one = match LOADING.try_lock() {
        Ok(g) => g,
        Err(_) => {
            let g = LOADING.lock().await;
            let i = state.info.read().clone();
            if i.state == "ready" && i.model.as_deref() == Some(model_file) && min_ctx <= i.n_ctx.max(i.ctx_asked) && i.engine_key == engine_key(&state.settings.read()) {
                return Ok(());
            }
            g
        }
    };
    let model_path = state.paths.models.join(model_file);
    if !model_path.exists() {
        return Err(anyhow!("model not found: {model_file}"));
    }
    stop_llm(app).await;
    let settings = state.settings.read().clone();

    set_status(app, |i| {
        i.state = "runtime".into();
        i.model = Some(model_file.into());
        i.message = "Preparing llama.cpp runtime…".into();
        i.image_model.clear(); // (the picture is done, or the user wants the chat model now)
    });
    let exe = match crate::runtime::ensure(app, &settings.backend, false).await {
        Ok(e) => e,
        Err(e) => {
            set_status(app, |i| {
                i.state = "error".into();
                i.message = format!("Runtime download failed: {e}");
            });
            return Err(e);
        }
    };
    // (asked again after a backend switch: device ids differ between Vulkan, CUDA and ROCm builds)
    let known = { let i = state.info.read(); i.hw_checked && i.devices_for == exe.to_string_lossy() };
    let listed = if known { true } else { crate::runtime::detect_hardware(&state, &exe).await };
    // the runtime saw no GPU, or only a software one (llvmpipe…): offloading to that would be far slower
    // than the CPU itself
    let cpu_only = settings.backend == "cpu" || {
        let i = state.info.read();
        listed && i.vram_total == 0 && !i.gpu_integrated && !cfg!(target_os = "macos")
    };

    let port = free_port();
    let mut args: Vec<String> = vec![
        "-m".into(),
        model_path.to_string_lossy().into(),
        // (answers name the model; without this it is the whole path, with the user's name in it)
        "--alias".into(),
        model_file.to_string(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--api-key".into(),
        state.api_key.clone(),
        "--jinja".into(),
        "--reasoning-format".into(),
        "deepseek".into(),
        "--reasoning-budget".into(),
        "8192".into(),
        "--flash-attn".into(),
        "on".into(),
        "--cache-type-k".into(),
        settings.kv_cache.clone(),
        "--cache-type-v".into(),
        settings.kv_cache.clone(),
        "--parallel".into(),
        "1".into(),
        "--cache-reuse".into(),
        "256".into(),
        "--load-mode".into(),
        "none".into(),
        "--no-webui".into(),
        "--metrics".into(), // Prometheus counters for the engine panel (metrics.rs)
        "--fit".into(),
        "on".into(),
        "--fit-ctx".into(),
        "8192".into(),
    ];
    let ctx_asked = settings.ctx_size.max(min_ctx);
    if ctx_asked > 0 {
        args.push("--ctx-size".into());
        args.push(ctx_asked.to_string());
    }
    if settings.n_cpu_moe > 0 {
        args.push("--n-cpu-moe".into());
        args.push(settings.n_cpu_moe.to_string());
    }
    // images: the model's vision projector (models.rs `add_vision`); when model + projector would not fit
    // the card together, the projector stays in RAM (image reading gets slower, the reply doesn't)
    let projector = crate::models::projector_path(&state, model_file);
    let vision = projector.exists();
    if vision {
        args.push("--mmproj".into());
        args.push(projector.to_string_lossy().into());
        let size = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let vram = state.info.read().vram_total;
        if cpu_only || size(&model_path) + size(&projector) + (1600 << 20) > vram {
            args.push("--no-mmproj-offload".into());
        }
    }
    if cpu_only {
        args.push("--gpu-layers".into());
        args.push("0".into());
    } else {
        // only the GPUs worth a layer: every discrete card, never an iGPU beside them or a software renderer
        let devices = state.info.read().gpu_devices.clone();
        if !devices.is_empty() {
            args.push("--device".into());
            args.push(devices);
        }
    }
    let free = crate::platform::available_memory_mb();
    let cache = prompt_cache_mib(free);
    state.log(format!("[lumen] free memory {} MiB -> RAM prompt cache {cache} MiB", free.map(|f| f.to_string()).unwrap_or_else(|| "?".into())));
    args.push("--cache-ram".into());
    args.push(cache.to_string());

    state.log(format!("[lumen] starting llama-server {}", args.join(" ").replace(&state.api_key, "***")));
    set_status(app, |i| {
        i.state = "starting".into();
        i.message = "Loading model into memory…".into();
    });

    let mut attempt = 0;
    let (child, pid) = loop {
        let (mut child, pid) = spawn_server(&state, &exe, &args)?;
        spawn_logger(&mut child, state.logs.clone(), "llm", Some(app.clone()));
        set_status(app, |i| i.pid = pid);
        match wait_healthy(&state.local, port, &mut child, &state.logs).await {
            Ok(()) => break (child, pid),
            Err(e) => {
                let _ = child.start_kill();
                // Another program (a game, a second model) took VRAM after --fit measured it, or the chosen
                // context size is more than the card holds, so the KV cache didn't fit: once, try again with a
                // small context (the later --ctx-size wins), then once more after a longer wait.
                if attempt < 2 && is_out_of_memory(&e.to_string()) {
                    attempt += 1;
                    let _ = child.wait().await;
                    state.log(format!("[lumen] out of memory while loading: try {} with an 8k context", attempt + 1));
                    if attempt == 1 && (ctx_asked == 0 || ctx_asked > RETRY_CTX) {
                        args.push("--ctx-size".into());
                        args.push(RETRY_CTX.to_string());
                    }
                    set_status(app, |i| i.message = "Short of VRAM (another program uses it): retrying with a smaller context…".into());
                    // (the driver gives the memory of a program that just ended back a moment later: right after a
                    // picture both tries used to fail within seconds)
                    tokio::time::sleep(std::time::Duration::from_secs(if attempt == 1 { 2 } else { 8 })).await;
                    continue;
                }
                set_status(app, |i| {
                    i.state = "error".into();
                    i.pid = 0;
                    i.message = e.to_string();
                });
                return Err(e);
            }
        }
    };

    let n_ctx = read_n_ctx(&state.local, port).await.unwrap_or(4096);
    *state.llm.lock().await = Some(ServerProc { child, port, pid });
    {
        let mut s = state.settings.write();
        s.last_model = Some(model_file.into());
        s.last_n_ctx = n_ctx;
    }
    state.save_settings();
    state.touch();
    set_status(app, |i| {
        i.state = "ready".into();
        i.port = port;
        i.n_ctx = n_ctx;
        i.ctx_asked = ctx_asked;
        i.engine_key = engine_key(&settings);
        i.vision = vision;
        i.message = String::new();
        i.crash.clear();
        i.loaded_at = crate::state::now_ms();
    });
    state.log(format!("[lumen] model ready on port {port}, n_ctx={n_ctx}"));
    Ok(())
}

/// Context for the retry after a load ran out of VRAM.
const RETRY_CTX: u32 = 8192;

/// llama-server's log for a model or KV cache that did not fit in GPU memory (Vulkan, CUDA, ROCm, Metal).
fn is_out_of_memory(log: &str) -> bool {
    let l = log.to_lowercase();
    ["outofdevicememory", "out of memory", "failed to allocate", "device memory allocation of size", "cudamalloc failed", "hipmalloc failed", "insufficient memory"].iter().any(|k| l.contains(k))
}

/// An error in a sentence or two for the window and the phone: without the server's log lines after it, and with what
/// they mean when that is known. (The whole text is stored and can be copied.)
pub fn brief(error: &str) -> String {
    let said: Vec<&str> = error.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("[lumen]") && !l.starts_with("[llm]")).take(3).collect();
    let mut s: String = said.join("\n").chars().take(400).collect();
    if s.len() < error.trim().len() && is_out_of_memory(error) {
        s.push_str("\nThe graphics card ran out of memory. Close other programs that use it, or pick a smaller model or context.");
    } else if s.chars().count() == 400 {
        s.push('…');
    }
    s
}

async fn read_n_ctx(http: &reqwest::Client, port: u16) -> Option<u32> {
    let props: Value = http.get(format!("http://127.0.0.1:{port}/props")).send().await.ok()?.json().await.ok()?;
    let v = props["default_generation_settings"]["n_ctx"]
        .as_u64()
        .or_else(|| props["n_ctx"].as_u64());
    if let Some(v) = v {
        return Some(v as u32);
    }
    let slots: Value = http.get(format!("http://127.0.0.1:{port}/slots")).send().await.ok()?.json().await.ok()?;
    slots.get(0)?.get("n_ctx")?.as_u64().map(|v| v as u32)
}

// ---------------- embeddings server ----------------

pub const EMBED_REPO: &str = "Qwen/Qwen3-Embedding-0.6B-GGUF";
pub const EMBED_FILE: &str = "Qwen3-Embedding-0.6B-Q8_0.gguf";

/// Returns the port of a running embedding server, starting (and downloading) it if needed.
pub async fn ensure_embed(app: &AppHandle) -> Result<u16> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let mut guard = state.embed.lock().await;
    if let Some(p) = guard.as_mut() {
        if p.child.try_wait().ok().flatten().is_none() {
            return Ok(p.port);
        }
    }
    let model = state.paths.embed_models.join(EMBED_FILE);
    if !model.exists() {
        let url = format!("https://huggingface.co/{EMBED_REPO}/resolve/main/{EMBED_FILE}?download=true");
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sha = crate::models::hf_sha256(&state.http, EMBED_REPO, EMBED_FILE).await;
        crate::download::download(app, "embed-model", "Embedding model (Qwen3-Embedding 0.6B)", &url, &model, sha.as_deref(), cancel).await?;
    }
    let backend = state.settings.read().backend.clone();
    let exe = crate::runtime::ensure(app, &backend, false).await?;
    let port = free_port();
    let threads = std::thread::available_parallelism().map(|n| (n.get() / 2).max(2)).unwrap_or(4);
    let args: Vec<String> = [
        "-m", &model.to_string_lossy(),
        "--host", "127.0.0.1", "--port", &port.to_string(),
        "--alias", EMBED_FILE,
        "--embedding", "--pooling", "last",
        "--ctx-size", "16384", "--parallel", "8", "--batch-size", "2048", "--ubatch-size", "2048",
        "--device", "none", "--gpu-layers", "0", "--fit", "off",
        "--threads", &threads.to_string(), "--no-webui", "--api-key", &state.api_key,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let (mut child, pid) = spawn_server(&state, &exe, &args)?;
    spawn_logger(&mut child, state.logs.clone(), "embed", None);
    wait_healthy(&state.local, port, &mut child, &state.logs).await?;
    *guard = Some(ServerProc { child, port, pid });
    Ok(port)
}

pub async fn embed(app: &AppHandle, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
    let port = ensure_embed(app).await?;
    let state = app.state::<Arc<AppState>>();
    let body = json!({ "input": inputs, "model": "embed" });
    let v: Value = state
        .local
        .post(format!("http://127.0.0.1:{port}/v1/embeddings"))
        .json(&body)
        .timeout(Duration::from_secs(600))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut out = vec![Vec::new(); inputs.len()];
    for d in v["data"].as_array().ok_or_else(|| anyhow!("bad embeddings response"))? {
        let idx = d["index"].as_u64().unwrap_or(0) as usize;
        let e: Vec<f32> = d["embedding"]
            .as_array()
            .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
            .unwrap_or_default();
        if idx < out.len() {
            out[idx] = e;
        }
    }
    Ok(out)
}

pub async fn stop_all(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let llm = state.llm.lock().await.take();
    if let Some(p) = llm {
        p.kill().await;
    }
    let emb = state.embed.lock().await.take();
    if let Some(p) = emb {
        p.kill().await;
    }
}

#[cfg(test)]
mod tests {
    use super::is_out_of_memory;

    #[test]
    fn recognises_a_load_that_ran_out_of_vram() {
        assert!(is_out_of_memory("[llm] ggml_vulkan: vk::Device::allocateMemory: ErrorOutOfDeviceMemory"));
        assert!(is_out_of_memory("ggml_backend_cuda_buffer_type_alloc_buffer: allocating 1024 MiB on device 0: cudaMalloc failed: out of memory"));
        assert!(!is_out_of_memory("error loading model: invalid magic"));
        let e = brief("llama-server exited (exit code: 1).\n[lumen] starting llama-server -m x\n[llm] ggml_vulkan: Device memory allocation of size 1073741824 failed.");
        assert!(e.starts_with("llama-server exited (exit code: 1).\nThe graphics card ran out of memory") && !e.contains("[llm]"), "{e}");
        assert_eq!(brief("No such file"), "No such file");
    }

    use super::*;

    /// Real processes exiting the way a crashed llama-server does (Windows exit codes).
    #[cfg(windows)]
    #[test]
    fn exit_codes_are_named() {
        let run = |code: &str| std::process::Command::new("cmd").args(["/C", &format!("exit {code}")]).status().unwrap();
        assert_eq!(describe_exit(&run("0")), "exit code 0");
        assert_eq!(describe_exit(&run("3")), "exit code 3 (abort / failed assertion)");
        assert_eq!(describe_exit(&run("-1073741819")), "exit code 0xc0000005 (access violation)");
        assert_eq!(describe_exit(&run("-1073740791")), "exit code 0xc0000409 (abort / failed assertion)");
    }

    #[test]
    fn prompt_cache_fits_free_memory() {
        // 7.5 GB free (the machine where "bad allocation" happened): a quarter, so a 2-3 GB chat
        // snapshot of a 27B model is skipped instead of allocated
        assert_eq!(prompt_cache_mib(Some(7_680)), 1_920);
        assert_eq!(prompt_cache_mib(Some(64_000)), 4_096, "never more than 4 GiB");
        assert_eq!(prompt_cache_mib(Some(800)), 0, "too little memory: no RAM cache at all");
        assert_eq!(prompt_cache_mib(None), 1_024, "unknown: a modest cap instead of the 8 GiB default");
    }
}
