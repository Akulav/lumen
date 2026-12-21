<div align="center">

<img src="src-tauri/assets/logo.png" alt="Lumen" width="128" height="128">

# Lumen

**Chat with local AI models on your own computer, made by Akulav.**

No cloud. No telemetry. No setup to babysit. One file per system that installs and updates itself.

[![Version](https://img.shields.io/github/v/release/Akulav/lumen?style=for-the-badge&label=version&color=8b5cf6)](CHANGELOG.md)
[![Downloads](https://img.shields.io/github/downloads/Akulav/lumen/total?style=for-the-badge&color=f4b740)](https://github.com/Akulav/lumen/releases)
[![Commits](https://img.shields.io/github/last-commit/Akulav/lumen/main?style=for-the-badge&label=updated)](https://github.com/Akulav/lumen/commits/main)
[![Build](https://img.shields.io/github/actions/workflow/status/Akulav/lumen/ci.yml?branch=main&style=for-the-badge&label=build)](https://github.com/Akulav/lumen/actions/workflows/ci.yml)

![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D6?style=flat-square&logo=windows&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-x64-FCC624?style=flat-square&logo=linux&logoColor=black)
![macOS](https://img.shields.io/badge/macOS-Apple%20Silicon-000000?style=flat-square&logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/made%20with-Rust%20%2B%20GPUI-B7410E?style=flat-square&logo=rust&logoColor=white)
![License](https://img.shields.io/badge/license-source--available-5c6270?style=flat-square)

[Download](#%EF%B8%8F-download) · [Features](#-features) · [Getting started](#-getting-started) · [MCP servers](#-mcp-servers) · [Data](#-where-your-data-lives) · [Privacy](#-privacy-and-safety) · [Docs](#-documentation)

### [⬇ Download the latest release](https://github.com/Akulav/lumen/releases/latest)

<sub>Every version is a <a href="https://github.com/Akulav/lumen/releases">GitHub Release</a> with one file per system, its source archives (.zip, .tar.gz) and <code>SHA256SUMS.txt</code> with the SHA-256 checksum of each.</sub>

</div>

---

## ⬇️ Download

One file per system. The same file installs Lumen the first time and updates it later.

| Platform | File | Notes |
| :-- | :-- | :-- |
| 🪟 **Windows 10 / 11** (x64) | [`Lumen-setup.exe`](https://github.com/Akulav/lumen/releases/latest/download/Lumen-setup.exe) | Asks where to install. No admin rights needed. |
| 🐧 **Linux** (x64) | [`lumen-linux-x64`](https://github.com/Akulav/lumen/releases/latest/download/lumen-linux-x64) | X11 or Wayland desktop, Vulkan-capable graphics driver |
| 🍎 **macOS** (Apple Silicon) | [`Lumen-macos-arm64.dmg`](https://github.com/Akulav/lumen/releases/latest/download/Lumen-macos-arm64.dmg) | macOS 11+. Open it and drag Lumen to Applications. |

Every release also ships `SHA256SUMS.txt` so you can verify your download.

## ✨ Features

<table>
<tr>
<td width="50%" valign="top">

### 🏠 Local only
- The chat model, project-search embeddings and every chat run on your computer.
- Lumen downloads the official **llama.cpp** engine itself (Vulkan, CUDA, ROCm, CPU, Metal).
- Web search is optional, off by default, and uses official APIs only.

</td>
<td width="50%" valign="top">

### 🛠️ Works on your code
- Link a folder: hybrid search (BM25 + embeddings), grep, outline, find symbols, git status / diff.
- Edits are diff cards with **Undo**; whole-codebase audits; runs your tests after you allow the command.
- **Deep research** plans, searches, reads and writes a cited report.
- **MCP servers**: tools from any Model Context Protocol server (local program or URL), each call confirmed.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### 💬 Chats & models
- Chats saved, titled, pinned, searched and exported; a **Think** toggle shows the reasoning live.
- Curated picks from no GPU up to 24 GB cards, any GGUF from Hugging Face, resumable downloads, automatic context size.
- **Picks the engine and GPU itself**: CUDA for NVIDIA, Vulkan for AMD / Intel, Metal on Macs; every discrete card is
  used (several cards share the layers and their VRAM adds up), integrated GPUs beside them and software renderers are
  left out, NPUs are detected and shown. Each model gets a "runs on your GPU / GPU + RAM / too big" badge.
- Live GPU / CPU / VRAM / tokens-per-second telemetry.

</td>
<td width="50%" valign="top">

### 🔄 Always up to date
- **You choose the install folder** once; Lumen, your models and chats live there.
- **One-click updates** of Lumen and llama.cpp from GitHub, verified with SHA-256, into the same folder.
- The engine stops with Lumen, even if Lumen crashes. Idle unload frees the VRAM.
- A native window drawn on the GPU (GPUI) with the system's own title bar: no browser engine inside.

</td>
</tr>
</table>

## 🚀 Getting started

### Windows
1. Download **`Lumen-setup.exe`** and run it.
2. Pick the install folder (default `%LOCALAPPDATA%\Lumen`, any folder you can write to works, e.g. `D:\AI\Lumen`;
   models of 5–20 GB go there too). It adds Start-menu and (optional) Desktop shortcuts and an entry in
   *Settings → Apps*.
3. Updates install into the same folder without asking: in-app with one click, or by running a newer setup.

Uninstall from *Settings → Apps*. The uninstaller asks whether to delete `LumenData` too (default: keep).

### Linux
```bash
chmod +x lumen-linux-x64
./lumen-linux-x64
```
It asks for an install folder with your system's folder picker (default `~/.local/share/lumen`; or pass
`--install-dir <folder>`), copies itself there and adds an app-menu entry. Cancelling runs it from where it is.
Running a newer download later updates the installed copy in its folder. Uninstall with `<folder>/lumen --uninstall`.

### macOS (Apple Silicon)
Open `Lumen-macos-arm64.dmg` and drag **Lumen** onto the **Applications** folder next to it, then start Lumen from
Launchpad or Applications. Lumen is signed ad hoc, not by an Apple developer account, so the first start may be
refused ("Apple could not verify…"): open *System Settings → Privacy & Security* and click **Open Anyway** (once).
Its data goes to `~/Library/Application Support/Lumen`. Uninstall by dragging Lumen.app to the Bin (delete that
folder too to remove models and chats).

### First chat
1. **Start Lumen.** It downloads the llama.cpp engine (about 100 MB) on its own.
2. **Pick a model** in **Models**. On a 16 GB card the recommended **Qwen3.8 27B UD-IQ4_XS** (13.3 GB) fits in VRAM.
3. **Chat**, or link a folder as a **Project** to talk about your own files.

> [!TIP]
> Web search works without a key (DuckDuckGo instant answers + Wikipedia). For full web results add a free
> [Brave Search API](https://brave.com/search/api/) key (or Tavily, or your own SearXNG) in **Settings → Web search**.

## 🔌 MCP servers

In **Settings → MCP servers**, paste servers in the usual `mcpServers` JSON format (the same one other MCP apps use):

```json
{
  "mcpServers": {
    "files": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:/notes"] },
    "remote": { "url": "https://example.com/mcp", "headers": { "Authorization": "Bearer …" } }
  }
}
```

- `command` + `args` (+ `env`, `cwd`) starts a local program over stdio; `url` (+ `headers`) talks Streamable HTTP.
- Servers start with the first chat that needs tools; Settings shows each one's state and tools, and **Reconnect** restarts them.
- The model sees their tools as `mcp__<server>__<tool>`. Lumen asks in the chat before every call (*Run* / *Always in this
  chat* / *Deny*) unless the server has `"trust": true`; `disabled: true` keeps a server configured but off.

## 📁 Where your data lives

**In the install folder you chose**, in `LumenData` next to the program. Install on `D:\AI\Lumen` and every model,
chat and the engine go to `D:\AI\Lumen\LumenData`. The folder is remembered (Windows: by the setup; Linux: in
`~/.config/lumen/install-dir`), so updates keep everything in place. Only if that folder can't be written to does
Lumen fall back to the OS's app-data folder. **macOS:** a Lumen.app in Applications keeps its data in
`~/Library/Application Support/Lumen` like any Mac app; one in a folder of your own (or one that already has a
`LumenData` next to it, as installs before 0.27 do) keeps `LumenData` next to `Lumen.app`.

| Path | Contents |
| :-- | :-- |
| `LumenData/models/` | downloaded models (and the embedding model) |
| `LumenData/runtime/` | the llama.cpp engine |
| `LumenData/data/` | chats (SQLite), settings, backups of edited project files |
| `LumenData/logs/` | Lumen's and llama-server's log |

## 🖥️ Command line

| Flag | Meaning |
| :-- | :-- |
| `--version` | Print the version and exit |
| `--here` | Linux: run where the program is instead of installing it |
| `--install-dir <folder>` | Linux: install into this folder without asking |
| `--uninstall [--delete-data]` | Linux: remove the program and its menu entry (and the data) |

Closing the window ends Lumen and stops the engine. Starting Lumen while it already runs brings its window to the front.

## 🔒 Privacy and safety

- Chats, projects, models and telemetry never leave the computer. The network is used for downloads (models, the
  engine, updates) and, only when you turn it on, web search through official APIs.
- File tools stay inside the project folder and back a file up before changing it; commands run only after you allow
  them in the window.
- Updates install only files whose SHA-256 matches the release's `SHA256SUMS.txt`; the llama.cpp engine only when it
  matches the SHA-256 GitHub publishes for it, and models are checked against Hugging Face's SHA-256.
- The local llama.cpp servers answer only to Lumen (a random key per run), so web pages can't use your model.
- MCP tools run only after you allow them; what they return never unlocks links for the model.

<details>
<summary><b>🛠️ For maintainers: updates, releases and building</b></summary>

### Publishing a release

Releases follow the convention shared by every Akulav app ([docs/RELEASING.md](docs/RELEASING.md)):

1. Note changes under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md), then `npm run version:bump` (`patch` | `minor` | `major`; keeps `package.json`, `src-tauri/Cargo.toml` and `Cargo.lock` in sync).
2. Commit as `vX.Y.Z: …`, tag `vX.Y.Z` and push the commit and the tag (`npm run release` checks everything first, then does both).
3. The tag runs [`release.yml`](.github/workflows/release.yml): the checks and builds in
   [`ci.yml`](.github/workflows/ci.yml) run again, then a GitHub release is published with exactly `Lumen-setup.exe`, `lumen-linux-x64` and `Lumen-macos-arm64.dmg`,
   plus `SHA256SUMS.txt` (which also covers the source archives). The notes come from the changelog.

### How updates are applied

An update downloads this system's file, checks it against `SHA256SUMS.txt`, then

- **Windows:** runs `Lumen-setup.exe` silently on your install folder; it replaces the program and starts it.
- **Linux:** swaps the program in place and starts it again.
- **macOS:** opens the new disk image out of sight, replaces Lumen.app with the one inside (the old one is removed at
  the next start) and opens it again. If Lumen.app's folder can't be written to, it says so and changes nothing.

The llama.cpp engine is offered the same way. A copy built from source never replaces itself with a download.

### Building from source

- **Windows:** `run.bat` installs missing tools with winget (Rust, MSVC Build Tools, Inno Setup), builds
  `lumen.exe` and the setup into `dist\` and starts Lumen (`run.bat build` / `quick` / `dev` / `clean`).
- **Any system:** `cargo build --release --locked` in `src-tauri` → `src-tauri/target/release/lumen(.exe)`, one
  self-contained file. Linux needs `libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev
  libfontconfig1-dev libfreetype6-dev libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libxcb-randr0-dev libxcb-xfixes0-dev
  libxcb-shape0-dev libxcb-render0-dev pkg-config`.
- Tests: `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked` in `src-tauri`.

</details>

## 📚 Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) – how the app is put together: processes, modules, data flow, security.
- [CHANGELOG.md](CHANGELOG.md) – what changed in each release.
- [docs/API.md](docs/API.md): the API reference: the local OpenAI-compatible API, MCP servers, the tools the model can call, the data folder and the update check
- [docs/RELEASING.md](docs/RELEASING.md): versions, the changelog, and how a tag becomes a GitHub release with checksums

## 🙏 Credits

Inference by [llama.cpp](https://github.com/ggml-org/llama.cpp). The window is drawn with Zed's
[GPUI](https://www.gpui.rs); icons are [Lucide](https://lucide.dev)-style line icons, Linux and macOS use the bundled
[Inter](https://rsms.me/inter/) font. Tools from MCP servers follow the [Model Context Protocol](https://modelcontextprotocol.io).

---

<div align="center">

**Made with ❤️ by [Akulav](https://github.com/Akulav)**

<sub>© 2026 Akulav. Source-available under the <a href="LICENSE">Akulav Source-Available License</a>.</sub>

</div>
