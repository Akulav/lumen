# Lumen architecture

Lumen is a desktop app for chatting with local language models, written entirely in **Rust**: a **GPUI** window
(Zed's GPU-drawn UI framework, with the system's own title bar) on top of the backend. The model runs in a separate
**llama.cpp `llama-server`** process that Lumen downloads and manages. (Up to 0.19 the window was a Tauri webview with
an HTML/JS UI; 0.20 replaced it. The backend kept its module layout and event names.)

```
┌──────────────── Lumen (one process) ────────────────┐
│  Window (GPUI): gui/app.rs, chat_view.rs, …         │
│        │ calls                    ▲ host::Event     │
│        ▼                          │ (channel)       │
│  Rust backend: commands.rs → chat / tools / rag /   │
│  research / models / runtime / updater / mcp …      │
└──────┬───────────────┬──────────────┬───────────────┘
       │ HTTP + key    │ HTTP + key   │ stdio / HTTP
       ▼               ▼              ▼
  llama-server     llama-server    MCP servers
  (chat model,     (embeddings,    (configured by
   GPU)             CPU)            the user)
```

## Processes

| Process | Started by | Purpose |
| :-- | :-- | :-- |
| `lumen` | the user | window, all logic (a second start only brings the running window forward) |
| `llama-server` (chat) | `server.rs` `start_llm` | the loaded model, `127.0.0.1:<random port>` |
| `llama-server` (embeddings) | `server.rs` `ensure_embed` | Qwen3-Embedding 0.6B on the CPU, for project search |
| MCP servers | `mcp.rs` `connect` | tools from Model Context Protocol servers (stdio ones are child processes) |
| `git`, user-allowed commands | `codetools.rs` | project tools, only after the user allows them |

Every child process goes through `platform::quiet` (no console window; on Linux a parent-death signal) and is
adopted by a Windows job object, so nothing outlives Lumen, even after a crash.

## Modules (`src-tauri/src`)

| Module | Role |
| :-- | :-- |
| `main.rs` | start-up (runtime download, hardware detection, the optional model load at start), the window, shutdown of child processes |
| `host.rs` | what the backend used from Tauri, without it: `AppHandle` (shared state + event channel), `Emitter`, `State`, the tokio runtime |
| `gui/` | the window: `app.rs` (state, events, sidebar, keyboard, toasts), `chat_view.rs`, `models_page.rs`, `settings_page.rs` (+ About), `markdown.rs` (Markdown + LaTeX→Unicode), `input.rs` (typed text, accents and input methods), `select.rs` (selecting text in the conversation), `widgets.rs` (editor with caret, buttons, icons), `theme.rs`, `fit.rs` (does a model fit this PC), `speech.rs` (read aloud), `single_instance.rs` |
| `api.rs` | the optional local OpenAI-compatible API (in front of llama-server, the embedding server and image generation) |
| `phone.rs` + `assets/web/` | Lumen in the browser of a phone or another computer, served by `api.rs` under `/` and `/lumen/` (always with the key) |
| `commands.rs` | what the window asks of the backend (thin wrappers) |
| `state.rs` | `AppState`, `Settings` (`LumenData/data/settings.json`), paths, logs |
| `db.rs` | SQLite: projects, chats, messages, chunks, files |
| `server.rs` | starts/stops the llama-servers, health checks, context size, prompt-cache cap |
| `runtime.rs` | picks and installs the llama.cpp build for this OS and GPU backend; lists the devices and picks the ones to use |
| `models.rs` | curated catalog, local models, Hugging Face search and downloads |
| `download.rs` | resumable downloads with progress events and SHA-256 verification |
| `llm.rs` | streaming client for `/v1/chat/completions` |
| `chat.rs` | prompt assembly, the tool loop, titles, context budget and compression, export |
| `tools.rs` | model tools: project files (sandboxed), web, calculator, dispatch to `codetools` and `mcp` |
| `codetools.rs` | grep, outline, symbols, compare, git, `run_command` with confirmation |
| `audit.rs` | whole-codebase review in batches |
| `rag.rs` | chunking (at functions and classes), BM25, embeddings, rank fusion, incremental index, brought up to date with every message |
| `map.rs` | the project map in the system prompt: what each file is for, main definitions, who uses it; descriptions by the idle model |
| `research.rs` | deep research: plan → search → read → reflect → cited report |
| `web.rs` | search through official APIs, page text extraction |
| `mcp.rs` | MCP client: config parsing, stdio and Streamable HTTP transports, tool listing and calls |
| `metrics.rs` | 1 s sampler (RAM, VRAM, GPU/CPU, server counters), idle unload, crash detection |
| `updater.rs` | update checks and installs (Lumen and llama.cpp) |
| `install.rs` | Linux self-install, `--here`, `--uninstall` |
| `macos.rs` | macOS app bundle handling, from when macOS builds were published (up to 1.1.2) |
| `win.rs` / `unix.rs` | platform specifics (`mod platform`) |

## Hardware

- **Backend** (`runtime::auto_backend`, first start): Metal on macOS, CUDA when an NVIDIA driver for CUDA 12+ answers,
  Vulkan otherwise (AMD, Intel, mixed GPUs; Vulkan falls back to the CPU by itself). The user can switch on the
  Models page (Vulkan, CUDA, ROCm, CPU).
- **Devices** (`runtime::detect_hardware`): `llama-server --list-devices` lists every GPU; `device_kind` sorts them into
  discrete / integrated / software. `offload_devices` passes llama-server `--device` with every discrete card (several
  share the layers; their VRAM is summed for the recommendations), else the integrated GPU, never a software renderer
  or an iGPU next to a discrete card. Asked again after a backend switch (device ids differ per backend).
- **Fit**: `--fit on` sizes the GPU layers and context to the free VRAM when a model loads; if another program takes
  VRAM after that measurement and the load fails out of memory, `start_llm` retries once with an 8k context.
  `gui/fit.rs` labels each model (GPU / GPU + RAM / CPU / slow / too big) and recommends the best catalog entry.
- **NPU**: detected (Windows `ComputeAccelerator` devices, Linux `/sys/class/accel`, Apple Neural Engine) and shown;
  llama.cpp has no NPU backend, so models run on the GPU or CPU.

## Data flow of a message

1. The window calls `send_message`; `chat.rs` stores the message and starts a turn (it keeps running when the user
   switches chats; `get_chat` hands the live text back).
2. The prompt is the system prompt (byte-stable for llama.cpp's prompt cache), the history and, in a project,
   retrieved snippets. Tools: the built-in ones plus every tool of the running MCP servers.
3. `llm.rs` streams the answer; tokens reach the window as `chat-event` (`delta`, `progress`…) through the
   `host::Event` channel, which the window awaits (no polling).
4. Tool calls run through `tools::run`. Changes to files get a backup first and show as diff cards with **Undo**;
   processes and MCP tools wait for the user's answer (`tool_confirm` → `confirm_tool`), in the window or on the phone page.
5. The loop ends with a text answer (at most 40 rounds; a last round without tools forces one).
6. A turn that fails is stored in the chat as an `event` message with the reason.

**Room in the context window** (`chat.rs`): before every request `make_room` checks that the prompt leaves space for a
reply (`reply_reserve`), shortens old tool results, and if that isn't enough compresses, also inside the running turn.
`plan_cut` only compresses when it frees a worthwhile amount, and `tail_room` keeps fewer recent messages word for word
when the instructions take most of a small window. `reply_limits` caps thinking (`thinking_budget_tokens`) at 3/5 of
what is left: thinking as long as the window was what made it compress again and again. Token estimates learn from the
last reply's real count. Model loads run one at a time (`server::LOADING`).

## Security model

- **Window**: native GPUI elements, no browser engine: model output is parsed as Markdown into text runs, so nothing
  in a reply can run. Links open in the system browser only for `http(s)`; "open folder" opens folders only.
- **Read aloud**: the text goes to the system's speech program through stdin, never on a command line.
- **Project files**: `tools::resolve` keeps every path inside the project folder, also through symlinks/junctions.
- **Processes**: `run_command`, git and MCP tools run only after the user allows them (once, or for the chat).
- **Links**: with Web off, the model may only open links the user gave (messages or project files) — never links
  from web pages or MCP results.
- **Local servers**: llama-server listens on `127.0.0.1` and requires a random per-run API key (`--api-key`), so
  other programs and web pages can't drive the model.
- **Downloads**: Lumen updates must match the release's checksums; the llama.cpp engine must match the
  SHA-256 GitHub publishes for the asset (a release without one is skipped); models and the embedding model are
  checked against Hugging Face's LFS SHA-256. A mismatching file is deleted.

## Storage

Everything lives in `LumenData` next to the program: `models/`, `runtime/`,
`data/` (SQLite database, settings, backups for Undo), `logs/` and `instance.port` (single instance). Only when that folder isn't
writable does Lumen use the OS app-data folder.

## Releases

`package.json` holds the version. Pushing a `vX.Y.Z` tag runs `.github/workflows/release.yml`: tests on
Windows and Ubuntu, builds for Windows (Inno Setup) and Linux, then a GitHub release with
`lumen-X.Y.Z-windows-x64-setup.exe`, `lumen-X.Y.Z-linux-x64` and `lumen-X.Y.Z-SHA256SUMS.txt` ([RELEASING.md](RELEASING.md)).
