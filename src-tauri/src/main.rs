#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Lumen entry point (made by Akulav): the shared state, background start-up (runtime download, hardware
//! detection, the optional last-model load at start), the GPUI window (gui/) and guaranteed shutdown of the llama-server children.

mod api;
mod audit;
mod calc;
mod chat;
mod codetools;
mod commands;
mod db;
mod download;
mod extract;
mod imagegen;
mod imagesave;
mod gui;
mod host;
mod llm;
mod macos;
mod map;
mod mcp;
mod metrics;
mod phone;
mod models;
mod prompts;
mod rag;
mod research;
mod runtime;
mod server;
mod state;
mod tools;
mod updater;
mod web;
// system specifics behind one interface: win.rs on Windows, unix.rs on Linux and macOS
#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "unix.rs")]
mod platform;
#[cfg(not(windows))]
mod install;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use host::{AppHandle, Manager};
use state::AppState;

/// Stops every child process. Safe to call more than once.
pub async fn shutdown(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>();
    state.quitting.store(true, Ordering::Relaxed);
    chat::stop_all(&state);
    state.mcp.reset();
    server::stop_all(app).await;
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        attach_parent_console();
        println!("Lumen {} (made by Akulav)", env!("CARGO_PKG_VERSION"));
        return;
    }
    // Linux: the downloaded program installs itself (app menu entry) and runs from there; also handles
    // --uninstall. macOS: asks to drag Lumen.app to Applications when it runs from the disk image (or
    // isn't an app). Returns false when this process should end.
    #[cfg(not(windows))]
    if !install::first_run() {
        return;
    }
    // the backend's tasks run on this runtime; entering it lets code on the window's thread spawn onto it too
    let _rt = host::async_runtime::runtime().enter();
    let state = Arc::new(AppState::new().expect("failed to initialise Lumen data folder"));
    // a second start while Lumen runs only brings the running window to the front
    let Some(instance) = gui::single_instance::acquire(&state.paths.root) else { return };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = AppHandle::new(state.clone(), tx);
    gui::single_instance::serve(instance, handle.clone());

    updater::cleanup(&state);
    state.updates.write().current = env!("CARGO_PKG_VERSION").to_string();
    state.info.write().ram_total = platform::total_memory_mb().unwrap_or(0) * 1024 * 1024;
    metrics::spawn(handle.clone());
    api::restart(&handle);
    updater::spawn_background(handle.clone());

    // hassle-free start: fetch the runtime and load the last model in the background
    let h2 = handle.clone();
    let st = state.clone();
    host::async_runtime::spawn(async move {
        // a fresh install picks its engine from the hardware (CUDA for NVIDIA, else Vulkan; Metal on macOS)
        if st.settings.read().backend == "auto" {
            let picked = runtime::auto_backend().await;
            st.log(format!("[lumen] first start: llama.cpp backend '{picked}'"));
            st.settings.write().backend = picked;
            st.save_settings();
        }
        let (autoload, last, backend) = {
            let s = st.settings.read();
            (s.load_model_at_start, s.last_model.clone(), s.backend.clone())
        };
        // (offline, or the runtime can't say: recommend from the RAM alone rather than wait forever)
        let listed = match runtime::ensure(&h2, &backend, false).await {
            Ok(exe) => runtime::detect_hardware(&st, &exe).await,
            Err(_) => false,
        };
        if !listed {
            st.info.write().hw_checked = true;
        }
        server::emit_status(&h2);
        if autoload {
            if let Some(m) = last.filter(|m| st.paths.models.join(m).exists()) {
                let _ = server::start_llm(&h2, &m).await;
            }
        }
    });

    gui::run(handle.clone(), rx);

    // the window is gone: stop llama-server, the embedding server, MCP servers and running replies
    host::async_runtime::block_on(shutdown(&handle));
}

/// Release builds use the GUI subsystem; reattach to the terminal so `--version` prints.
#[cfg(windows)]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(pid: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // SAFETY: plain Win32 call with a constant argument.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}
