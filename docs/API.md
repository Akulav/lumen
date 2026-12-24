# API reference

Lumen runs language models on your own computer. Its interfaces for other programs are the **local OpenAI-compatible
API**, the **MCP client** (tools from MCP servers you configure), and the **tools the model can call**. It also has
a **command line**, **data files**, the **services it downloads from** and an **update check**. This page documents
each: what it does, how and why. How the parts fit together is in [ARCHITECTURE.md](ARCHITECTURE.md).

| Interface | Where |
|---|---|
| [Local API](#local-api) | `src-tauri/src/api.rs` |
| [MCP servers](#mcp-servers) | `src-tauri/src/mcp.rs` |
| [Tools the model can call](#tools-the-model-can-call) | `src-tauri/src/tools.rs`, `codetools.rs`, `calc.rs`, `imagegen.rs`, `research.rs` |
| [Command line](#command-line) and [environment variables](#environment-variables) | `src-tauri/src/main.rs`, `install.rs` |
| [Data folder](#data-folder) | `src-tauri/src/state.rs`, `db.rs` |
| [Services Lumen calls](#services-lumen-calls) | `runtime.rs`, `models.rs`, `imagegen.rs`, `web.rs` |
| [Update check and release files](#update-check) | `src-tauri/src/updater.rs`, `.github/workflows/release.yml` |

---

## Local API

**Settings → Phone & API → Local API**, off by default. When on, other programs on this PC (editor plugins, scripts, any app that
speaks the OpenAI protocol) use the model Lumen has loaded at `http://127.0.0.1:<port>/v1` (port **1235** by
default). Why: one model in memory serves Lumen and your other tools, instead of each loading its own.

It is a small HTTP/1.1 server in front of Lumen's private `llama-server`s: it adds their private key, **loads the model**
a request needs, and streams the answer back as it arrives. OpenAI's own client libraries work with it: set the base
URL to `http://127.0.0.1:1235/v1` and the API key to the one in Settings.

| Method | Path | Answer |
|---|---|---|
| `GET` | `/v1/models` | Every installed model, the loaded (or last used) one first: `{"object": "list", "data": [{"id": "<model file>", "object": "model", "owned_by": "lumen", "created": <seconds>}]}`. Loads nothing |
| `GET` | `/v1/models/{id}` | One of them, or `404` |
| `POST` | `/v1/chat/completions` | Chat, with `"stream": true` as server-sent events. Tools and pictures (`image_url`) work when the model supports them |
| `POST` | `/v1/responses` | OpenAI's Responses API as llama-server implements it, also streamed. Nothing is stored: `previous_response_id` doesn't work |
| `POST` | `/v1/completions` | Plain text completion |
| `POST` | `/v1/embeddings` | From Qwen3-Embedding 0.6B (1024 numbers, on the CPU), the model of the project search, whatever `model` says. The first use downloads it (about 640 MB) |
| `POST` | `/v1/images/generations` | Pictures from the image model and quality chosen in Settings → Images; see below |
| `POST` | `/v1/messages`, `/v1/messages/count_tokens` | Anthropic's Messages API as llama-server implements it |
| `GET` | `/` | Lumen's page for other devices ([below](#lumen-in-a-browser)) |
| `GET` | `/health` (or `/v1`) | `{"status": "ok", "server": "Lumen"}` |

Every path also works without `/v1`, or with it twice (apps differ in whether they add it). **Not supported:** audio, files,
batches, fine-tuning, assistants / threads, moderations, image edits and variations.

- **Which model answers:** `model` can name any installed model: its file name from `/v1/models`, with or without
  `.gguf`, in any case. When it isn't the loaded one, Lumen switches to it first, or answers `409` while a reply is
  running (in Lumen or for another program). A name Lumen doesn't have (`gpt-4o`) or none uses the loaded model, or loads the last used one.
- **Waiting for a model:** loading can take a minute. A streamed request gets a comment line (`: loading the model`) every
  5 seconds meanwhile, so that clients don't give up; an error after that arrives as a `data: {"error": …}` event with
  status `200`. Without `stream` the connection stays silent until the answer: set a long timeout.
- **Pictures:** `prompt` is required; `n` (up to 10), `size` (only its shape counts: square, portrait, landscape, tall,
  wide), and Lumen's own `negative_prompt` and `seed` are optional. The answer holds `b64_json` PNGs (with
  `"response_format": "url"`, `data:` URLs) and arrives when all are done. `409` while a reply or another picture is
  running, `400` for a prompt Lumen refuses to draw. The chat model may leave the GPU for it and comes back afterwards.
- **Key:** when Settings has an API key, every request needs `Authorization: Bearer <key>` (or `x-api-key` / `api-key`), else `401`.
- **Network access** (off by default) listens on every interface instead of `127.0.0.1` and **requires a key**: without
  one the API refuses to start. Windows Firewall must let Lumen in (button on the same page).
- **http or https:** both on the same port. The https certificate is made by Lumen itself, which browsers let you accept but
  most apps refuse: give apps the `http://` address, on a network you trust, since the key and the chats are then
  readable on it. A private network such as Tailscale encrypts them.
- **No CORS headers**, so web pages in a browser can't read its answers.
- One request per connection (`Connection: close`); headers up to 64 KiB, bodies up to 64 MiB.
- Errors use OpenAI's shape `{"error": {"message": "…", "type": "…"}}`: `400`/`413`/`431` for a bad request,
  `401`, `404` unknown endpoint, `405` wrong method, `409` busy, `503` when no model can be loaded or llama-server doesn't answer.
- A client that hangs up ends the request, which stops the generation.
- Every request of a program is one line in `logs/lumen.log` (`[api] <address> GET /v1/models -> 200`), and the last one
  is shown in Settings: the first place to look when an app doesn't connect.

**Connecting an app on a phone:** Settings → Phone & API → **Connect an app** shows the address and the key to copy, and
each as a QR code holding just that text, for apps that scan into a field. The big QR code above it is for the phone's
camera: it opens Lumen's web page and isn't an API address.

```sh
curl http://127.0.0.1:1235/v1/chat/completions -H "Content-Type: application/json" \
  -d '{"messages":[{"role":"user","content":"Hello"}],"stream":true}'
```

### Lumen in a browser

**Settings → Phone & API → Use Lumen from other devices** makes a key if there is none and turns on the API and its
network access. The QR code holds `https://<this computer>:<port>/#key=<key>`: the part after `#` is never sent over the
network, the page (`assets/web`, served without a key because it holds no data) keeps it in the browser.

**Windows Firewall** drops connections from other devices until a rule allows Lumen, and on many PCs it doesn't ask. The
settings show that, with a button that adds the rule: TCP, only `lumen.exe`, only the local subnet, on every kind of network.
Windows asks for the administrator's OK. On Linux allow the port yourself (for example `sudo ufw allow <port>/tcp`).

The page uses these paths, which **always** need the key, and which refuse everything (`403`) when no key is set:

| Method | Path | Answer |
|---|---|---|
| `GET` | `/lumen/state` | `model`, `status` (a sentence), `led`, `thinking`, `vision`, `chats`, `models`, `projects`, `version` |
| `POST` | `/lumen/search` | `{"text"}` → `{"ids"}` of the chats whose messages contain it |
| `POST` | `/lumen/model` | `{"file"}`: loads this installed model (`409` while a reply is running) |
| `POST` | `/lumen/chats` | `{"project"?}` → a new chat: `{"id"}` |
| `GET` | `/lumen/chats/{id}` | `title`, `busy`, `items` (`user`, `text`, `work`, `images`, `research`, `note`, `error`), `queued`, `used` / `room` (context) |
| `GET` | `/lumen/chats/{id}/live` | A stream of JSON lines while the page is open: `rev` (changes when something was stored), `busy`, `asks` (a command waits for an OK on the computer), `tool`, and the reply being written (`reply` its id, `start`, `add` the next piece) |
| `POST` | `/lumen/chats/{id}/send` | `{"text", "think"?, "web"?, "research"?, "files"?: [{"name", "data": "data:…"}]}`; queued when a reply is running |
| `POST` | `/lumen/chats/{id}/again` | `{"message"?, "text"?, "think"?, "web"?}`: asks a question again (the last one without `message`), with a new text if there is one; what came after it is deleted |
| `POST` | `/lumen/chats/{id}/stop` | Stops the reply |
| `POST` | `/lumen/chats/{id}/rename`, `/pin`, `/delete` | `{"title"}`, `{"pinned"}`, nothing |
| `GET` | `/lumen/images/{file}` | A picture from the chats, by plain file name |

File contents, tool results and thinking text are left out; settings, files and allowing commands stay on the computer.
The port answers both HTTP and HTTPS. HTTPS uses a certificate Lumen makes itself, one per address, kept in
`data/https/`: the browser warns about it the first time, because no authority signed it. Away from home, use a private
network such as Tailscale.

## MCP servers

**Settings → MCP servers** takes the usual `mcpServers` JSON, the same shape other MCP apps use:

```json
{ "mcpServers": {
    "files":  { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:/notes"] },
    "remote": { "url": "https://example.com/mcp", "headers": { "Authorization": "Bearer …" } }
} }
```

- `command` servers run as child processes over stdio (one JSON-RPC message per line); `url` servers are reached over
  Streamable HTTP (POST, answered with JSON or an SSE stream). Optional per server: `args`, `env`, `cwd`, `headers`,
  `disabled: true` and `trust: true`.
- Servers start when a chat first needs tools (or on Reconnect) and stay up until the configuration changes or Lumen
  quits. Their tools reach the model as `mcp__<server>__<tool>`.
- **Every call is confirmed in the chat** (Allow / Always in this chat / Deny) unless the server is trusted. What a
  tool returns is treated like a web page: data for the model, never a source of links it may open with Web off.

## Tools the model can call

Which tools a chat offers depends on its project folder and the Web toggle.

| Tool | What it does |
|---|---|
| `list_files`, `read_file`, `search_project` | Read the project folder (paths are sandboxed to it; nothing outside can be reached) |
| `write_file`, `edit_file` | Change project files |
| `grep`, `file_outline`, `find_symbol`, `compare_files`, `audit_code`, `report_findings` | Code review: search with context, outlines, definitions and references, structured findings |
| `git_status`, `git_diff`, `run_command` | Run git or the project's own checks; **asks first** (Allow / Always in this chat / Deny) |
| `web_search` | Web search through the provider in Settings: DuckDuckGo or Wikipedia (no key), Brave, Tavily (keys) or your SearXNG |
| `fetch_url` | Read a page as text. With Web off it opens only links that already appear in the conversation |
| `calculate`, `current_datetime` | Exact arithmetic (a small expression parser, no code execution) and the date |
| `generate_image` | Image generation with stable-diffusion.cpp; copies go to the chat's folder, the folder from Settings, or `save_to` (only a folder the user named); frees the GPU if the chat model and the image model don't fit together |

**Deep research** (a chat mode) runs plan → search → read → reflect for up to three rounds and writes a report with
citations.

## Command line

```text
lumen [--version] [--here] [--install-dir <folder>] [--uninstall [--delete-data]]
```

| Option | Effect |
|---|---|
| `--version` | Print the version and quit |
| `--here` | Linux: run where it is, without installing |
| `--install-dir <folder>` | Linux: install into this folder without asking |
| `--uninstall` | Linux: remove the program and its menu entries, keeping the data |
| `--delete-data` | With `--uninstall`: also delete the data |
| `--after-update` | Internal: passed after an update swapped the program in place |

On Windows, the setup installs and uninstalls.

## Environment variables

| Variable | Effect |
|---|---|
| `LUMEN_START_PAGE` | Open `models`, `engine`, `settings[:tab]` or `about` first (screenshots) |
| `LUMEN_TEST_*` | Only for the test suite (paths to a model, a runtime, a CUDA folder) |

## Data folder

Everything Lumen keeps lives in **`LumenData`** next to the program (the install folder; on Linux by default
`~/.local/share/lumen`). A per-user folder is used only when the program's folder can't be written (an app straight
in `Applications/`, a build from source).

| Path | Contents |
|---|---|
| `runtime/` | The downloaded llama.cpp build (and stable-diffusion.cpp's `sd-server` when images are used) |
| `models/`, `models/embedding/` | GGUF chat models, and embedding models for project search |
| `data/lumen.db` | SQLite (WAL): projects, chats, messages (user, assistant, tool and event rows with JSON metadata), indexed files and chunks with optional embeddings, speed stats |
| `data/settings.json` | Settings, including the Local API, search provider and MCP configuration |
| `data/attachments/`, `data/backups/` | Images and files in chats; database backups |
| `logs/` | `lumen.log` and `lumen.old.log` |

Uninstalling (Windows or Linux without `--delete-data`) keeps `LumenData`.

## Services Lumen calls

| Service | Why |
|---|---|
| `api.github.com/repos/ggml-org/llama.cpp/releases` | The llama.cpp runtime for this system and GPU (`win-<backend>-x64.zip`, `ubuntu-<backend>-x64.tar.gz`, `macos-arm64.tar.gz`; CUDA builds come with NVIDIA's `cudart` files, CUDA 12 or 13 chosen from `nvidia-smi`), and newer builds later |
| `api.github.com/repos/leejet/stable-diffusion.cpp/releases` | `sd-server` for image generation, downloaded the first time it is needed |
| `huggingface.co` | Model search, listings and downloads (chat models, image checkpoints and LoRAs) |
| The search provider in Settings | `web_search`: DuckDuckGo, Wikipedia, `api.search.brave.com`, `api.tavily.com` or your SearXNG |
| Pages the model fetches | `fetch_url` |
| Your MCP servers | Their tools |
| `api.github.com/repos/Akulav/lumen/releases/latest` | The update check |

Chats, models and files never leave the computer except as part of those requests (a search query, a page address).

## Update check

20 s after start and every 6 hours (Settings → About can turn it off), or with **Check now**: the latest release of
`Akulav/lumen`, its tag compared as SemVer after dropping `v`. The download must match its line in the release's
checksums; if the download or the checksum fails, nothing changes.

- **Windows:** `Lumen-setup.exe` runs on this install's folder with `/SILENT`; Lumen exits and the setup replaces the
  program (LumenData stays) and starts it again.
- **Linux:** the program is swapped in (the old one kept as `.old` until the next start) and started again.

A copy built from source never updates itself, and nothing installs without your confirmation in the window. The
same check offers newer llama.cpp builds, installed while the model keeps running and swapped in between replies.

### Release files

Their names are API: installed copies look for them. They never change.

| File | System |
|---|---|
| `lumen-X.Y.Z-windows-x64-setup.exe` | Windows x64: Inno Setup, installs and updates |
| `lumen-X.Y.Z-linux-x64` | Linux x64: the program, installs itself |
| `lumen-X.Y.Z-SHA256SUMS.txt` | SHA-256 of both and of the source archives (`lumen-X.Y.Z.zip`, `.tar.gz`) |
