# CLAUDE.md – Lumen

Lumen (made by Akulav) is a desktop app for chatting with local LLMs on **Windows and Linux (x86-64)** (macOS builds
stopped with 1.2.0; its code is still there, unpublished and no longer checked by CI). Pure Rust: a GPUI window (`src-tauri/src/gui/`, Zed's GPU-drawn UI, the system's own title bar) on top of
the backend. Inference runs in a `llama-server` child process (official llama.cpp build: Vulkan / CUDA / ROCm / CPU on
Windows and Linux, Metal on macOS) that Lumen downloads and manages. Never assume the hardware: detection decides
(`runtime::detect_hardware`), and tests use made-up device lists. (The folder is still called `src-tauri` so paths in
the installer, workflows and updater stay put; Tauri itself is gone since 0.20.)

## Always: bump the version and prove it works
The owner wants every change to ship as a release. For **every** change set (feature, fix, cleanup):
1. Note it under `## [Unreleased]` in `CHANGELOG.md`, then `npm run version:bump` with `patch` (fixes/cleanup only),
   `minor` (anything user-visible added) or `major` (only when asked). Not optional, don't ask.
2. Verify before saying it is done, and report each result honestly (paste the failure if one fails):
   - `cargo clippy --locked --all-targets -- -D warnings` in `src-tauri` with zero warnings, and `cargo test --locked`
     (low on RAM: add `-j 4`; on a full E: drive set `CARGO_TARGET_DIR` to another disk)
   - Linux/macOS-only code can't be built here (the full crate needs a C toolchain for `ring`): type-check `unix.rs` /
     `install.rs` / `macos.rs` with a scratch crate that includes them by `#[path]` (+ stubs for crate fns), `cargo clippy --target x86_64-unknown-linux-gnu` and
     `--target aarch64-apple-darwin -- -D warnings` (both std targets are installed); CI then builds Windows and Linux
   - `scripts\*.ps1` parse and stay ASCII-only; workflow YAML parses if touched; the setup compiles if
     `src-tauri/installer` changed (`ISCC` is in `%LOCALAPPDATA%\Programs\Inno Setup 6`)
   - UI changes: run the debug build and look at it (screenshot the window; `LUMEN_START_PAGE=models|engine|settings[:tab]|about`
     opens that page first). Its `LumenData` sits next to the debug exe, so tests never touch a real install
   - backend behaviour reachable without a GPU model (web search, parsing, updater pieces…): call it for real once
3. At the end of every change set: commit as `vX.Y.Z: <short summary>`, then `npm run release` (put GitHub Desktop's
   git folder on PATH first): it pushes `main` and the tag `vX.Y.Z`, and the tag publishes the release. The owner
   asked for this; don't wait to be asked.

## Build & run
- `run.bat` (Windows) installs missing tools with winget (Rust, MSVC Build Tools, Inno Setup per user), builds
  `lumen.exe` and the setup, copies them to `dist\Lumen\Lumen.exe` and `dist\Lumen-setup.exe`, launches the exe.
  `run.bat build` (no launch) / `quick` (exe only) / `dev` / `clean`.
- Any system: `cargo build --release --locked` in `src-tauri` → `src-tauri/target/release/lumen(.exe)`, one file (icons,
  logo and the Inter font are embedded). The release workflow makes the Windows setup;
  the Linux program installs itself. `run.bat dev` = `cargo run`.
- Linux build deps (GPUI): `libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev libfontconfig1-dev
  libfreetype6-dev libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libxcb-randr0-dev libxcb-xfixes0-dev libxcb-shape0-dev
  libxcb-render0-dev pkg-config`. Node is only used for `npm run version:bump` / `release` (no npm packages).
- Rust lives in `%USERPROFILE%\.cargo\bin`. git is not on PATH: use GitHub Desktop's
  `%LOCALAPPDATA%\GitHubDesktop\app-*\resources\app\git\cmd\git.exe`.

## Releases (the convention shared by every Akulav app: docs/RELEASING.md)
- `package.json` is the source of truth; `src-tauri/Cargo.toml` must match (`npm run version:bump` keeps both and
  `Cargo.lock` in sync, and turns `[Unreleased]` into `[X.Y.Z] - date`).
- Flow: bump → commit `vX.Y.Z: …` → `npm run release` (checks versions, notes, clean tree, tag not yet on GitHub, then
  pushes `main`, tags `vX.Y.Z` and pushes the tag; `-NoPush` only checks).
- `.github/workflows/release.yml` (on a pushed `vX.Y.Z` tag): `ci.yml` again, including the tag-only `build` jobs
  (windows-latest, ubuntu-22.04) → the tag must equal the version and the CHANGELOG section must exist
  (`.github/scripts/version.sh`, its notes) → exactly the 2 programs, renamed → checksums (also the source archives) →
  release. Plain `X.Y.Z` versions only. Tag only the release commit (`npm run release` does it).
- Exactly one file per system – the same file installs and updates (updater.rs `asset_name`):
  `lumen-X.Y.Z-windows-x64-setup.exe` (Inno Setup) and `lumen-X.Y.Z-linux-x64`, plus `lumen-X.Y.Z-SHA256SUMS.txt`
  (the pre-1.2.0 names are gone since 1.8.1: `OLD_NAMES` in release.yml is off). No zip or other extras (release.yml fails if any appear). Keep these names: installed copies
  look for them.
- `.github/workflows/ci.yml`: every push/PR – `version.sh`, package.json and Cargo.toml agree, `cargo clippy -D warnings` + `cargo
  test` on Windows / Ubuntu 22.04, and the setup compiles. Keep `Cargo.lock` and `package-lock.json`
  committed (`--locked`, `npm ci`); a new dependency's lockfile change goes in the same commit.
- Workflows use only maintained actions: checkout, setup-node, dtolnay/rust-toolchain, Swatinem/rust-cache,
  upload-artifact, download-artifact; the release is created with `gh release create`.

## Install & update
- **Windows**: `src-tauri/installer/lumen.iss` (Inno Setup 6, per user, English only since 0.22; wizard pictures from `scripts\installer-images.ps1`). Default folder
  `%LOCALAPPDATA%\Lumen`; `PrepareToInstall` silently uninstalls the previous version (the old NSIS setup of
  Lumen ≤ 0.8 is no longer taken over since 0.16). Uninstall asks before deleting `LumenData` (never when silent). Never change the AppId GUID.
  `.iss` is UTF-8 **with BOM** (keep it: Inno reads it that way). Test builds use `/DName=… /DGuid=…`
  so a test install never touches the real one; the uninstaller may be `unins001.exe` after an update – read
  `UninstallString` from the registry.
- **Linux** (`install.rs`): the downloaded program asks for an install folder (zenity/kdialog; `--install-dir`;
  default `~/.local/share/lumen`, remembered in `~/.config/lumen/install-dir`), copies itself to `<folder>/lumen`, writes
  `lumen.desktop` (app menu + Desktop) and starts that copy; `--here`, `--uninstall [--delete-data]`, `--version`.
- **macOS** (0.27 to 1.1.2, no longer published): a normal drag-to-install app. the release job built `Lumen.app`
  (`src-tauri/installer/Info.plist` with @VERSION@ filled in, icon.icns, ad-hoc `codesign`) and packed it with an
  `/Applications` symlink into `Lumen-macos-arm64.dmg` (`hdiutil create`, then mounted and checked). No self-install,
  no flags, no folder prompt: `install.rs` `mac::first_run` only shows a native dialog (osascript) when Lumen runs from
  the mounted dmg, from App Translocation (quarantined, not moved yet) or as the bare program (`macos::mac_location`),
  saying to drag it to Applications (buttons: Quit / Open the download page, or Run from here). Not notarized: the
  first start may need System Settings → Privacy & Security → Open Anyway. Uninstall = drag to the Bin.
- **Everything lives in the install folder** (owner's rule, like akulav-mc-launcher): `Paths::resolve` → `LumenData`
  next to the program (macOS: next to Lumen.app, never inside it). The OS app-data folder only when that folder isn't
  writable – and on macOS when Lumen.app sits in `/Applications` or `~/Applications` without a LumenData beside it
  (`~/Library/Application Support/Lumen`, like any Mac app; older `~/Applications/Lumen/LumenData` installs keep theirs).
  (Migrations from layouts before 0.15 were removed in 0.16.)
- Linux: `--after-update` (the updater's relaunch) runs in place like `--here`.
- **Updater** (`updater.rs`): checks 20 s after start + every 6 h (setting `check_updates`) and on demand; also offers
  newer llama.cpp builds. Install = download → SHA-256 against the release's checksums → Windows: start the setup
  detached with `/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /LAUNCH=1 /DIR=<app dir> /LOG=…` and exit;
  Linux: swap the program (`.old` kept until next start); macOS (`macos.rs`): fail early with a readable message if
  Lumen.app's folder isn't writable, `hdiutil attach -nobrowse -readonly` the dmg, `ditto` its Lumen.app to
  `.Lumen.app.new`, strip quarantine, re-sign only if `codesign --verify` fails, swap (running app → `.Lumen.app.old`,
  removed at next start; rolled back on failure), detach. Both relaunch via `sh -c 'sleep 2;
  …'` (macOS: `open -n` the app; the single-instance check, `gui/single_instance.rs`, would hand an earlier start to the old copy). A copy built here (`…/target/…` or `<repo>/dist/…`)
  never updates itself (`self_built`). Nothing installs without the user confirming in the window.
  llama.cpp (`runtime::update`, offered in About and on Engine only when the check found a newer build): download and
  unpack while the model runs, refuse while a reply runs, then stop, swap (old build kept as `llama-<backend>.old`
  until the new one is in place) and reload; one update at a time.

## Platform code
- `mod platform` = `win.rs` on Windows, `unix.rs` elsewhere (same functions): `Job` (Windows job object; Linux uses
  `PR_SET_PDEATHSIG` in `quiet`), `quiet(cmd)` (no console / parent-death signal – call it on every child process),
  `own_group` + `kill_tree`, `shell(command)`, `process_ram`, `process_cpu_time`, `available_memory_mb`,
  `GpuMemCounter` (PDH on Windows; 0 elsewhere), `npu_name`, and on Windows `set_window_icons` / `flash_window`
  (taskbar flash when a reply finishes or a tool waits while Lumen is in the background).
- Spawn children from async code (tokio worker threads): on Linux the death signal follows the spawning thread.
- `runtime.rs`: `effective_backend` (macOS → `metal`), `asset_matches` per OS (`.zip` on Windows, `.tar.gz` elsewhere),
  `llama-server` without `.exe` off Windows; Linux children get `LD_LIBRARY_PATH` = the runtime folder.
- CUDA (`backend: "cuda"`, NVIDIA on Windows/Linux): `build_for` asks `nvidia-smi` (driver's CUDA version, lowest
  compute capability) and picks the `cuda-13` build (driver ≥ 13 and GPU ≥ 7.5) or `cuda-12`; the release's
  `cudart-…` file with the same ending (NVIDIA's DLLs / .so) is unpacked next to llama-server. No NVIDIA card here:
  `live_cuda_install` (ignored test) proves the download + unpack, not the speed.
- There is no tray: closing the window quits (shutdown stops every child process). A second start brings the running
  window forward (`gui/single_instance.rs`: loopback port in `LumenData/instance.port`).
- GPU choice: `runtime::offload_devices` → `LlmInfo.gpu_devices` → `--device` (every discrete card; iGPU only when
  alone; never a software renderer). `vram_total` is the sum of those cards. `start_llm` retries once with
  `--ctx-size 8192` when a load runs out of VRAM (`is_out_of_memory`).

## Working notes for Claude
- Windows + PowerShell 5.1: no `&&`; read/write UTF-8 with `[IO.File]::ReadAllText/WriteAllText` (`Get-Content -Raw`
  decodes as ANSI and garbles `→`, `ă`, `ș`…). Keep `.ps1` files ASCII-only.
- `cmd /c` does not inherit PowerShell's `Set-Location`: `cd /d` inside the cmd string.
- PS 5.1: `[regex]::Replace(s, p, r, 1)` treats `1` as RegexOptions; use `([regex]'p').Replace(s, r, 1)`.
- A running `dist\Lumen\Lumen.exe` locks the exe; `run.bat` closes it. Killing it also kills llama-server.
- The user's real install is at `%LOCALAPPDATA%\Lumen`: never run setups/uninstallers against it in tests.
- Model downloads are 5–20 GB. For tests use a small GGUF (e.g. `dist\Lumen\LumenData\models\embedding\Qwen3-Embedding-0.6B`).
- Computer use: the native folder picker only accepts clicks.

## Layout
```
run.bat, scripts/build.ps1   one-click Windows build (toolchain auto-install, Inno Setup)
scripts/bump-version.ps1     version bump; release.ps1 pre-release checks + push main and the tag; release-notes.ps1 CHANGELOG section
scripts/installer-images.ps1 setup wizard pictures
.github/workflows/           ci.yml (3-OS checks; the 3 builds on a tag), release.yml (on a vX.Y.Z tag: ci.yml → release)
.github/scripts/version.sh   the version check shared by every Akulav repository
src-tauri/assets/            icons/*.svg (UI line icons), fonts/ (Inter, Linux/macOS), logo.png – embedded in the exe
src-tauri/installer/         lumen.iss, wizard-*.bmp (Windows setup); Info.plist (macOS app)
src-tauri/src/
  main.rs       start-up (runtime, hardware, the optional model load), the window, shutdown of child processes
  host.rs       AppHandle / Emitter / State / async_runtime: what the backend used from Tauri, without Tauri
  gui/          the GPUI window: app.rs (state, events, sidebar, keys, toasts), chat_view.rs, models_page.rs (Models + Engine pages),
                settings_page.rs (tabs: TABS; engine cards on the Engine page; + About; cards laid out with `widgets::card_grid`), markdown.rs (+ LaTeX→Unicode), input.rs (typed text from the system: `EntityInputHandler`), select.rs (mouse selection over the whole thread), widgets.rs (Editor with caret, buttons,
                icons), theme.rs (AutoNode tokens), projects.rs (sidebar projects, New project dialog, composer folder menu), fit.rs (model fit / recommendation), speech.rs, single_instance.rs
  commands.rs   what the window asks of the backend (thin wrappers)
  api.rs        optional local OpenAI-compatible API (Settings → Local API): HTTP/1.1 proxy to llama-server
  phone.rs      Lumen in a phone's browser (assets/web/): `/` + `/lumen/…` on the local API, always with the key
  imagegen.rs   image generation: SDXL catalog + LoRAs, stable-diffusion.cpp sd-server (downloaded per OS/backend),
                prompt safety check, VRAM handoff with the chat model, job progress (`image_progress` chat events)
  imagesave.rs  where copies of generated images go (`save_to` / the chat's folder / settings.image_dir), file names
  state.rs      AppState, Settings (serde-default JSON in LumenData/data/settings.json), Paths, logs
  db.rs         SQLite schema + queries (projects, chats, messages, chunks, files, stats)
  server.rs     spawns llama-server (chat) and the CPU embedding server; health/props; --fit; prompt-cache cap
  runtime.rs    downloads the llama.cpp build for this OS/backend from GitHub; GPU detection
  models.rs     curated catalog (no GPU … 24 GB, best first), local list/delete, HF download/search, vision projectors
  download.rs   resumable downloader with progress events
  mcp.rs        MCP client: mcpServers JSON (settings.mcp_config), stdio + Streamable HTTP, tools as mcp__<server>__<tool>
  llm.rs        SSE streaming client for /v1/chat/completions; readable server errors (bad allocation)
  chat.rs       prompt assembly, tool loop, title, context budget, compression, export
  tools.rs      model tools: project files (sandboxed, backups for undo), web tools
  codetools.rs  grep/outline/find_symbol/compare, git, run_command (confirmed by the user), process runner
  audit.rs      audit_code (whole codebase in batches); calc.rs calculate + current_datetime
  rag.rs        chunking (at functions), BM25 (diacritics-folded, camelCase split), embeddings, RRF fusion, incremental index, `freshen` per message
  map.rs        the project map for the system prompt (own comments, definitions, who uses what), file descriptions by the idle model
  research.rs   deep research: plan → search → read → reflect (≤3 rounds) → cited report
  web.rs        search via APIs (DuckDuckGo instant answers + Wikipedia, Brave, Tavily, SearXNG), page extraction
  extract.rs    text from code/text/PDF/DOCX; prompts.rs every system prompt
  metrics.rs    1 s sampler: RAM, VRAM, GPU/CPU load, llama-server /metrics → `metrics`; idle unload; crash check
  updater.rs    update check (Lumen + llama.cpp), SHA256-verified install per OS, relaunch, cleanup
  install.rs    Linux self-install (menu entry), --here, --uninstall; macOS "drag to Applications" dialog (not on Windows)
  macos.rs      where a macOS Lumen.app runs from (dmg / translocated / bare), update from the dmg
  win.rs        platform on Windows: job object, console-free spawns, PDH GPU counters, commit memory, window icons
  unix.rs       platform on Linux/macOS: parent-death signal, process groups, sysinfo RAM/CPU, free memory
```

## Backend → UI events
Sent with `host::Emitter::emit` into a channel that `gui/app.rs` awaits (`on_events`): `server-status`, `metrics`, `download-progress`, `index-progress`, `update-status` (UpdateInfo),
`update-prompt` (opens About), `reply-finished` (taskbar flash), `show-window` (second start), `mcp-status` (MCP servers' state), `chat-event`
(`chat-event.kind`: busy, message, message_update, assistant_start, delta, progress, tool_pending,
tool_start, tool_confirm / tool_confirmed (a process tool waits for the user; answered with `confirm_tool`),
tool_progress (audit_code batches), unsent, assistant_done, assistant_failed, compress_progress, compressed, ctx, title, error).

## Conventions & gotchas
- Never hold a `parking_lot` guard across `.await` (guards are !Send; commands get spawned).
- Every child process: `crate::platform::quiet(&mut cmd)` and `state.job.adopt(pid)`.
- **llama-server's RAM prompt cache**: it copies a whole conversation's state to RAM whenever a different prompt
  arrives (titles, summaries, research, other chats) – several GB for a 27B model. Past the commit limit that throws
  `std::bad_alloc` ("bad allocation"). `server::prompt_cache_mib` caps `--cache-ram` at ¼ of the free memory (≤ 4 GiB);
  llama-server skips a bigger state instead of allocating it. Don't remove the cap.
- GPUI gotchas: one `Lumen` view owns all UI state; backend calls that wait go through `Lumen::run` (tokio task, result
  handed back on the UI thread). Never block the UI thread on the network. Markdown blocks are cached per message id.
- Prompt-cache friendliness: keep the system prompt and old messages byte-stable; per-message RAG context is stored in
  `meta.prompt_content` and re-sent identically.
- Project map (`map.rs`): `prepare` fixes a chat's map at the start of a turn and keeps it byte-stable while the model stays loaded
  (renewed only by a compression); `for_chat` puts it in the system prompt. Descriptions (`notes` table) are written by `idle` only
  when nothing uses the model, and never when the last chat is big (they would push it out of the prompt cache).
- Hardware-aware recommendations: `runtime::detect_hardware` (devices from `--list-devices`: discrete / integrated /
  software) + installed RAM fill `LlmInfo`; `gui/fit.rs` `model_fit` / `recommend` pick from the catalog (keep it
  ordered best quality first). A fresh install has `backend: "auto"`, resolved at the first start by `runtime::auto_backend`.
- Vision: a model's projector is `models/<stem>.mmproj.gguf` (`models::add_vision`); `start_llm` adds `--mmproj` (and
  `--no-mmproj-offload` when VRAM is tight) and sets `info.vision`. llama-server turns `--cache-reuse` off for it.
- Attachments (`chat::take_attachments`): images copied to `data/attachments` (`meta.images`, sent as `image_url` data
  URLs by `build_messages`), file text in `meta.attached` (part of `prompt_content`). Regenerate/edit carry them over
  (`SendOpts.keep`). Dropping a folder on the window (`Lumen::on_drop`) opens its project (`open_folder`) as the chat's workspace.
- Assistants: `settings.assistants` (role + optional temperature), `chats.assistant_id`; `chat::system_prompt` and
  `gen_params_for` apply them.
- Images (`imagegen.rs`): the `generate_image` tool ends the turn (`chat::run_turn` `image_done`); one call carries up to
  `MAX_BATCH` (10) `prompts`, painted in a row by one `sd-server` per call (finished ones listed in `image_progress.done`,
  kept on stop/failure; display `images` holds them all); `sd-server` runs per
  job (`--api-key state.api_key`, `--model-dir LumenData/imagegen` with `checkpoints/` + `loras/`, recipe
  `sdxl-checkpoint`, file IDs from `/sdcpp/v1/model-files` and capabilities) and is stopped after it. `must_unload`
  decides whether the chat model leaves the GPU first; `chat::send` reloads the last model when none is loaded.
  `check_prompt` (sexual content + minors = refused) must stay; the catalog is uncensored by the owner's choice.
  Copies (`imagesave.rs`): outside the project only a folder the user named in the chat (or the settings' one) is
  allowed, new files only; a copy that fails is a note, not an error.
  The GUI keeps the PNGs in `data/attachments` and draws `meta.display.kind == "image"` tool messages full width.
- Context room (`chat.rs`): `make_room` before every request, `reply_limits` caps thinking per request
  (`thinking_budget_tokens` wins over `--reasoning-budget`; checked with a real llama-server), `plan_cut` / `tail_room`
  decide what a compression keeps. Never let thinking be as big as the window: that was the endless compression loop.
- A failed turn is an `event` message `{"kind":"error"}`; show errors through `server::brief` (no log lines).
- Typing: characters arrive as text (`gui/input.rs` → `TextBuf::input`), never from `key_char` (it ignores Caps Lock and AltGr); `on_key`
  leaves them unhandled so the system can send them. `Lumen::focused_editor` decides which box gets keys (only one on screen).
- A message that can't be stored goes back to its sender (`chat::give_back`): `unsent` chat-event → the composer or the chat's draft;
  from the phone, an error event with `unsent: true` (no "Try again": that would answer the question before it).
- `data/window.json`: the window's place (`gui/mod.rs`).
- Text in the thread is drawn through `self.sel` (`gui/select.rs`: `styled` / `text`, a unique stable key, in reading order),
  or it can't be selected.
- Images: `UPSCALER` (Real-ESRGAN anime 6B) + a second pass (`hires_params`), Lanczos when the upscaler is missing.
- The API port speaks http and https (`phone::tls`, own certificate per address in `data/https`); the QR code is https,
  because iPhones refuse plain http.
- The page (`assets/web`, plain HTML/CSS/JS, embedded: rebuild to see a change; strict CSP, no inline script or style):
  `/lumen/chats/{id}/live` streams JSON lines (`phone::live`), everything stored comes from `/lumen/chats/{id}` again when
  `rev` changes. Uploads arrive as `data:` URLs, never as a path. Changes made there reach the window as `chats-changed` /
  `chat-cut` events. `platform::firewall_allows` reads the firewall rules; the rule itself needs the user's UAC OK.
- Phone (`phone.rs`): nothing under `/lumen/` without a key, no file contents or thinking. Commands waiting for an OK are
  shown and answered there (`asking` / `answer`, the owner asked for it): only by the question's id, in its own chat, once.
- Local API (`api.rs`, documented in `docs/LOCAL_API.md`: update it with every change; its examples are meant to run as written): off by default, 127.0.0.1 only unless `api_lan` (which needs `api_key`); no CORS headers. `ensure_model`
  loads the model an app names, never while a reply runs (`in_use` / `generations`); apps get the `http://` address (they refuse
  our certificate); every request is logged (`[api] ip GET /v1/models -> 200`) and shown in Settings (`api_last`).
- `web::fetch` checks every hop itself: only a link the user gave (`given`) may lead to this computer or the local network.
- Tool file access goes through `tools::resolve` (keeps paths inside the project folder) and `backup()` before writing.
- llama-servers require `state.api_key` (`--api-key`): talk to them with `state.local` (sends the key), never `state.http`.
- Downloads: pass the expected SHA-256 to `download::download` (GitHub `digest` for llama.cpp, HF LFS oid for models).
- MCP tool calls are confirmed like `run_command` (scope `mcp:<server>`) unless the server has `trust: true`; their
  results don't count as user-given links.
- Web search uses official APIs only – no HTML scraping of search engines, no bot-check tricks. Wikipedia and
  DuckDuckGo get the honest `Lumen/<version>` User-Agent. Default provider: DuckDuckGo's keyless Instant Answer API
  topped up with Wikipedia (no full-web results; `html.duckduckgo.com` is off limits).
- Links with Web off: `fetch_url` is always in the tool list (stable prompt) but `tools::link_allowed` only opens links
  that appear in the user's messages or project-file tool results (not fetched pages / search results), and pages
  under them (a GitHub repo link also covers its raw.githubusercontent.com files). Web on: any page.
- Tool loop (`chat::run_turn`): at most `MAX_ROUNDS`; warned at `WRAP_UP_AT` rounds left; if they run out (or a reply has
  no text) a last round with `tool_choice: "none"` asks for the answer. A turn must never end silently.
- Replies keep running when the user leaves a chat. `state.live` holds each running reply's text/reasoning/tokens (or
  its running tool); `get_chat` returns it as `live` and the UI's `resumeLive` re-attaches (same `temp_id`). Clear it
  when a stream or tool ends. Only Stop, Esc in the chat view, deleting the chat, unload/switch (UI asks first) and
  quit end a reply.
- Chat names: `chat::quick_title` names a default-titled chat from its first message at send time
  (`state.provisional_titles`); `make_title` replaces it after the reply unless the user renamed it.
- Unload / model switch / quit call `chat::stop_all` first: a reply whose server vanished after a stop is a stop, not a
  crash (`recover` would otherwise restart the model the user just unloaded).
- Idle auto-unload (`settings.idle_unload_min`, metrics.rs `check_idle`): anything using the chat model registers in
  `state.generations` or calls `state.touch()`.
- English only (since 0.22: no Romanian UI, prompts, reply-language setting or setup language; `Settings::upgrade`
  replaces the old Romanian starter Translator). Keep new strings short and in the `gui/` file that shows them.
- Branding: "Made by Akulav" in the sidebar, welcome screen, About, exe/setup version info (build.rs), macOS plist.
- Design: `gui/theme.rs` = AutoNode tokens (`--bg #f4f6fa / #0a0c11`, accent `#2d6fe8`, brand gradient `#3a8dff → #5e5ce6`),
  light and dark follow the system; Lumen's own touch is the warm `glow` colour for reasoning. `theme.rs` tests contrast.
- Opt-in tests (`cargo test -- --ignored`): `install_pipeline…`-style network tests, `live_llama_server_telemetry`
  (`LUMEN_TEST_SERVER`, `LUMEN_TEST_MODEL`), `live_windows_update` (`LUMEN_TEST_SETUP`, `LUMEN_TEST_DIR`), `live_code_tools`.

## graphify

This project has a knowledge graph at graphify-out/ with god nodes, community structure, and cross-file relationships. It is local only (`graphify-out/` is git-ignored).

Rules:
- When graphify-out/graph.json exists, run `graphify query "<question>"` before your first grep, search or source-file read for a codebase question, and put this rule in every subagent prompt that explores code. Read raw files only for lines the graph or an earlier read already located. Use `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"` for focused concepts.
- Read graphify-out/GRAPH_REPORT.md only for broad architecture review or when query/path/explain do not surface enough context.
- After modifying code, run `graphify update .` to keep the graph current (AST-only, no API cost). If graphify-out/ is missing, rebuild it the same way.