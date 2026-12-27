# Changelog

All notable changes to Lumen. The format follows [Keep a Changelog](https://keepachangelog.com/),
versions follow [Semantic Versioning](https://semver.org/). Note changes under **[Unreleased]** as you go;
`npm run version:bump [patch|minor|major|x.y.z]` turns that section into the new version; pushing the tag `vX.Y.Z`
publishes the release ([docs/RELEASING.md](docs/RELEASING.md)).

## [Unreleased]

## [1.9.0] - 2026-12-28

### Added
- **Undo and redo** in every text box (Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z).
- **Paste a picture** into the message box with Ctrl+V: a screenshot, or "Copy image" in a browser.
- Each chat keeps its own unsent message and files; a pencil in the list marks them.
- The window opens where you left it, and the first time it fits smaller screens.
- Chat list: chats are grouped by day, pin and delete appear under the mouse, and a long history shows its latest chats first.
- Ctrl+K searches the chats; Esc clears the search.

### Changed
- Copy buttons show a check for a moment.
- Removing a project asks first, and the delete question names what it deletes.
- Settings → Images: the "How it works" card is gone; *Download the model now* is under the image models.

### Fixed
- **Removing a project deleted its chats**, although the button says they stay.
- Typing: Caps Lock, characters typed with AltGr (`ș`, `@`, `€` on many keyboards), accents and input methods didn't work.
- A message that couldn't be sent (a picture the model can't see, a file that can't be read) was lost, and *Try again* then replaced
  the answer before it. It goes back to the message box now; so do queued messages when you stop the reply.
- Enter in the delete question sent the message behind it. It confirms now, and Esc cancels.
- What was typed on another page could end up in the message box of the chat.
- An edited message was lost when the chat was still answering.
- Pictures stayed on the disk after their chat or question was deleted.
- An unplugged drive or renamed folder emptied the project's index.
- Settings could be lost when Lumen was closed while saving them; an unreadable settings file is kept as `settings.broken.json`.
- Settings: "Unsaved changes" appeared after only moving the caret, and a wrong API port still said "Settings saved".
- Replies: bold text with code or a link inside, links with parentheses, code blocks in lists and code blocks inside code blocks.
- *New chat* did nothing visible from another page when the open chat was empty.
- *Undo this change* says what it did, also the second time.

## [1.8.1] - 2026-12-27

### Changed
- Releases have one file per system again. The second copies under the names from before 1.2.0 are gone: a Lumen older than 1.2.0
  can't update itself any more, download the current file once.

### Fixed
- **Undo** deleted a file the model had replaced when its old content wasn't UTF-8 text. Such files are no longer written over.
- Text in the answers of MCP servers could get broken letters.
- Word documents that contain text like `&lt;` were read wrong.

### Security
- Local API without a key: a website open in your browser could send it requests. These get `403` now.
- Local API with network access: devices without the key could fill the memory with large requests.
- Web pages the model opens can no longer lead it to this computer or your local network through a redirect or a name that points there.
- A crafted web page, request, Word file or calculation could crash Lumen.
- Git status and diff no longer run programs named in a downloaded project's own settings to check signatures or fetch missing files,
  and leave out changes inside submodules.
- The question before an MCP tool runs says when part of its input isn't shown.
- Updated libraries with known vulnerabilities (serde_json, url).

## [1.8.0] - 2026-12-26

### Added
- **Project map**: before the model starts in a project it gets a short map of the folder: what each file is for, its main definitions
  with line numbers, and how many files use it. It goes straight to the right place instead of opening files to find out what is there.
  **Settings → Projects → Map** shows it. It takes about a twentieth of the context (at most about 4000 tokens).
- While the model is idle it writes a line about files that don't say what they are, for the map (Settings → Projects → **Describe files**).
- **Commands that wait for your OK** can be seen and answered on your phone and through the API (`/lumen/chats/{id}/confirm`).

### Changed
- The project index notices files changed outside Lumen with every message; before, only *Index again* did.
- Code is cut at functions and classes instead of in the middle, and a question that names one finds where it is defined first.
  Existing projects are indexed again once, with their next message.
- `file_outline` says which files use a file and which it uses; `list_files` says what the files are for.
- Excerpts attached to a message take a limited part of the context, and code the chat already holds isn't sent again.

### Fixed
- Project search found nothing until every file had its embedding, which took minutes in a big project.
- Files changed while a project was being indexed could stay without an embedding.
- With a small context, the excerpts attached to a message could be more than the model can read.
- A command waiting for your OK wasn't shown when you opened its chat later, so the reply hung.

## [1.7.1] - 2026-12-24

### Added
- [docs/LOCAL_API.md](docs/LOCAL_API.md): the full documentation of the local API, with examples: every endpoint and field, connecting apps,
  errors, limits, troubleshooting and security.

### Fixed
- Answers of the local API named the model by its whole path on this computer, with the Windows user name in it. Now only its file name.

## [1.7.0] - 2026-12-24

### Added
- **Settings → Phone & API → Connect an app**: the address and key other apps need, to copy or as QR codes, and what the
  last app asked for and whether it worked.
- The local API lists every installed model, and an app can pick one by name: Lumen loads it (not in the middle of a reply).
- The local API has OpenAI's Responses API (`/v1/responses`), image generation (`/v1/images/generations`) and Anthropic's Messages API (`/v1/messages`).

### Changed
- While a model loads, a streaming request gets a sign of life every 5 seconds, so phone apps don't give up.
- The API accepts more ways of sending the key and the address (`x-api-key`, `/v1/v1/…`, chunked bodies).
- Every API request is in the log, to see why an app doesn't connect. [docs/API.md](docs/API.md) says what is supported and what isn't.

### Fixed
- `/v1/embeddings` went to the chat model, which can't make them; it now uses Lumen's embedding model.
- The model could be unloaded for being idle while another program was using it.

## [1.6.0] - 2026-12-24

### Added

- **Lumen in your browser, rebuilt** for phones and computers: a sidebar (on a phone a drawer you can swipe) with your chats by date, search through titles and messages, rename, pin and delete, projects, and the model to use. Replies are written live, with formatted text, tables, formulas and coloured code to copy. You can edit a question, ask again, turn on Web and Research, send pictures and files (also by paste or drag and drop), and open pictures large with their prompts, to copy, save or share. Light and dark follow the device.
- **Allow Lumen in the firewall**: Settings → Phone & API says when Windows Firewall blocks your other devices and lets them in with one button (for Lumen only, and only for devices on your network). It also shows when a device last connected, or that it stopped at the certificate warning.

### Fixed

- **The page didn't open on other devices at all** on PCs where Windows Firewall blocks new programs without asking.
- A tool call that the model wrote only halfway made every later reply in that chat fail.
- After a picture, the chat model sometimes didn't come back, because the graphics card's memory wasn't free yet. Lumen now waits and tries again.
- Sending a picture while no model was loaded was refused, even when the model that loads next can see pictures.
- Switching the page or the local API off and on quickly could say that its port is taken.

## [1.5.0] - 2026-12-24

### Added

- **Select text in the conversation** with the mouse and copy it with Ctrl+C: messages, answers, code, tables, thinking, tool results and errors, also across several messages. A double-click takes a word, a triple-click the paragraph, Shift+click extends the selection, and dragging past the edge scrolls.
- **Image prompts to copy and save**: *prompts* under a picture shows the prompt and the negative prompt, each with a copy button. The copy button beside the picture takes both with the seed, size and model, and *Save the prompts as text…* writes a `.txt` named like each picture.

### Fixed

- **The phone page didn't open on iPhones** that only allow HTTPS. Lumen now serves it over HTTPS with a certificate it makes itself: scan the QR code again and accept the phone's warning once. This also encrypts the key and the chats on the network. Plain `http://` still works for programs that use the API.
- A chat could open slightly above its end.
- Opening the steps or prompts of a message made the page glide away from them.

## [1.4.0] - 2026-12-23

### Added

- **Lumen on your phone**: Settings → Phone & API → *Use Lumen from your phone* shows a QR code; scan it and your chats open in the phone's browser, answered by this computer. Read, write, start chats, stop a reply, see generated images. It works on your own network and always needs the key; allowing commands stays on the computer. Apps that speak the OpenAI protocol can use the same address with `/v1`.
- **Sharper images**: generated images are enlarged with an anime upscaler (Real-ESRGAN) and then drawn over a second time for fine detail. The upscaler (18 MB) is downloaded once; without it Lumen enlarges the plain way as before.
- The status shows **the image model that is painting** instead of "No model loaded".
- *Try again* and *Copy details* under a reply that failed, and *Jump to the latest* when you have scrolled up.
- Animations: messages, pages and corner messages ease in, and running work pulses.

### Changed

- **Thinking and tool steps are one quiet line** ("Thought for 42s · read 3 files") that opens with a click, instead of a new block for every step. The chat glides to new text instead of jumping.
- Corner messages are redesigned: fixed width, text that always fits, a close button, at most three at a time, and errors say what went wrong instead of showing the engine's log.

### Fixed

- **The endless compress → think → compress loop** on small context windows. Thinking is limited to what the window has left (it could be as long as the whole window), it no longer counts as used context, a long running task can be compressed in the middle, and compressing makes real room or doesn't run at all.
- A reply that only thought and then stopped is asked again for the answer.
- A reply that failed is recorded in the chat with its reason; it used to be a short corner message, and the chat looked as if it had just stopped.
- Messages sent while an image was being made, or while the model was loading, could stay without an answer: they wait for the model now. Two loads at the same time can no longer get in each other's way.
- Stop works while the model is still reading a long prompt, and while an image model downloads.
- An answer cut off by a lost connection to the engine is reported instead of being kept as complete.
- Making a picture could hang forever after the image engine refused a request. Lumen restarts the engine, and says so when a model file can't be used.
- If the image engine doesn't start, the chat model is loaded again.
- Changing a setting after switching models brought the previous model back at the next load.
- Deleting or editing messages after a compression could leave a summary of messages that no longer exist.
- The chat's header no longer overlaps on narrower windows.

## [1.3.0] - 2026-12-23

### Added

- **Projects in the sidebar**: a Projects list above the chats shows each project and the folder it is in. **+** (or *New project…*) makes one: give it a name, see exactly where it is saved, change the place, or use an existing folder. New projects go to `Lumen Projects` in Documents unless you pick another place (Lumen remembers it).
- **Folder button under the message box**: give any chat a folder, switch it to another project, open the folder or stop working in it. The chat's header shows the folder's path.
- **Generated images are saved where you want them**: in the chat's folder when it has one, otherwise in the folder chosen in Settings → Images → Saving. You can also say it in the chat ("save it in D:\Art", "put it on my desktop"); the model can only use a folder you named. Files are named after the prompt and never overwrite anything.
- *Save to a folder…* under every generated image, and a line that says where it was saved.

### Changed

- Settings → Projects shows each project's folder on its own line. The folder button beside the chat search is gone: the Projects list replaces it.

### Fixed

- Chats that work in a folder were missing from the sidebar: they disappeared from the list as soon as they got a project. All chats are listed now.
- Settings → Projects showed no instructions box for projects made before the last start.

## [1.2.0] - 2026-12-22

### Changed

- Release files are named the same way in every Akulav project: `lumen-X.Y.Z-windows-x64-setup.exe`, `lumen-X.Y.Z-linux-x64` and `lumen-X.Y.Z-SHA256SUMS.txt`. The app looks for these names from now on. This release also carries the old names, so installed copies update to it as usual.

### Removed

- macOS builds: releases are for Windows and Linux only. Installed macOS copies keep working but get no more updates.

## [1.1.2] - 2026-12-21

### Added

- [docs/API.md](docs/API.md): the full API reference (local OpenAI-compatible API, MCP servers, model tools, data folder, update check).
- [docs/RELEASING.md](docs/RELEASING.md): versions, the changelog and how a tag becomes a release with checksums.

### Changed

- Releases follow the convention shared by every Akulav app ([docs/RELEASING.md](docs/RELEASING.md)): pushing a `vX.Y.Z` tag publishes the release (a push to `main` only runs the checks), and `SHA256SUMS.txt` now also lists the SHA-256 of the source archives. The workflows are `ci.yml` (checks and builds) and `release.yml`. The release file names are unchanged, so installed copies keep updating.
- `npm run release` pushes `main`, then tags `vX.Y.Z` and pushes the tag.

## [1.1.1] - 2026-12-14

### Changed
- **One macOS file per release.** Releases no longer carry the bare `lumen-macos-arm64` program, kept until now only
  for the updater of macOS installs up to 0.26: macOS gets `Lumen-macos-arm64.dmg` alone, which installs and updates.
  A Mac still on 0.26 or older updates once by hand from the dmg.

## [1.1.0] - 2026-12-12

### Added
- Several images from one request: ask for "10 pictures of…" and the model writes a prompt for each and Lumen paints
  them one after another (up to 10 per request), without asking again. The image engine starts once for the whole
  batch, finished pictures show in the progress card while the rest are made, and the batch appears as a grid
  (click a picture for full size; "prompts" lists what made each one). Stopping halfway keeps the pictures already
  done, and a prompt that is refused is skipped instead of failing the whole batch.

## [1.0.1] - 2026-12-12

### Fixed
- Engine page: with a model loaded, a long model name squeezed the card's title into one letter a line. The model's
  name now has a line of its own under the title (cut with "…" when it is longer than the card, full name on hover),
  and card titles can no longer be squeezed that narrow anywhere.
- An engine error in the sidebar pointed to Models; it now points to the Engine page.

## [1.0.0] - 2026-12-12

Lumen 1.0: local chat, models, engine, images, tools and updates on Windows, Linux and macOS, polished and checked
page by page.

### Changed
- **Update llama.cpp only when there is something to update**: the button appears in About & updates and on the
  Engine page (as "Update to b…") only once the update check found a newer build.
- **Safer llama.cpp update**: the new build downloads and unpacks while the model keeps answering; the model stops only
  for the swap and loads again right after. It waits for a running reply instead of cutting it off, a second click
  while it runs is ignored, and if the new build can't be put in place the old one comes back.
- Settings → Assistants: every row lines up top to bottom (the "Default" button is as wide as "Make default").
- Settings → Images: the quality slider's names sit under their dots.
- Settings → Web & tools: the MCP buttons get their own row, so the card's title no longer squeezes into three lines.
- Settings → Local API: the "Enable" switch lines up with its label, which now says what Off means.

### Removed
- Illustrious XL 2.0 from the image models. If it was your image model, Lumen switches to JANKU v7.77; a downloaded
  file stays in `LumenData/imagegen/checkpoints` until you delete it.

### Fixed
- A test of the log file failed now and then: it read the file while another test was halfway through writing a line.

## [0.29.0] - 2026-12-12

### Changed
- **Engine and Settings use the whole page**: their cards sit two side by side, each row filling the page edge to edge,
  and cards in a row are equally tall, so tops and bottoms line up. The Engine page now fits on one screen: status and
  live numbers | hardware and backend, loading | model settings, then the log. Settings → Images shows the model list
  beside LoRAs and quality.
- Settings' tabs share the whole tab bar, each centred in its part.
- Recommended models fill their card in equal columns (as many as fit), with the Download buttons lined up; before, a
  fixed card width left a wide gap on the right.
- **Update llama.cpp from About & updates**, next to the Lumen update; highlighted when a newer build is out.
- Card subtitles wrap instead of being cut off; the image quality slider shows short names (the subtitle has the rest).

## [0.28.1] - 2026-12-12

### Changed
- **Models and Engine are two pages**: Models has downloads, installed models, recommendations and Hugging Face
  search; Engine has llama-server's state and live numbers, the hardware and backend, how models load (moved here from
  Settings: loading, idle unload, context size, KV cache, MoE layers) and the engine log.
- **A new context size applies from the next message.** Raising a chat's limit above the model's window (the meter now
  goes Auto → 8k → 16k → 32k → 64k → 128k), or changing Engine → Context size, KV cache precision or MoE layers, loads
  the model again with it when you send the next message. Before, a chat's limit above the window only changed its
  label, and engine changes waited until you loaded a model by hand. (Not while another chat is answering: then it
  waits for a later message.)

### Fixed
- The context meter shows the size the next message gets, as soon as you change it, in every chat (new ones too).
  Before, it kept the total the chat had when it was opened, also after a model loaded with another size. When a size
  doesn't fit the graphics memory and the model gets less, the meter shows what it really got.
- The context meter's text no longer runs past its edge, and its numbers use the same "k" as the choices (64k, not
  66k).
- A fixed context size that doesn't fit the graphics memory retries with 8k, like Auto already did.

## [0.27.0] - 2026-12-09

### Changed
- **macOS installs like any Mac app**: the release now has `Lumen-macos-arm64.dmg`. Open it, drag Lumen onto the
  Applications shortcut, start it from Launchpad. No terminal, no flags, no install-folder question. Lumen is signed
  ad hoc (no Apple developer account), so macOS may refuse the first start: System Settings → Privacy & Security →
  *Open Anyway*. Started from the disk image, from a copy macOS hasn't let out of quarantine yet, or as the bare
  program, Lumen says to drag it to Applications first (or runs from there if you insist).
- macOS: a Lumen.app in Applications keeps its models and chats in `~/Library/Application Support/Lumen`; nothing is
  ever written inside the app. Installs that already have a `LumenData` next to Lumen.app (the
  `~/Applications/Lumen` layout up to 0.26) keep using it.
- macOS updates replace the whole Lumen.app with the one from the new disk image (SHA-256 checked first; the old app
  is kept until the next start and put back if anything fails). If Lumen.app's folder can't be written to, the update
  says so and changes nothing.

### Removed
- macOS: the self-install of the bare program (folder prompt, `--here`, `--install-dir`, `--uninstall`). Uninstall by
  dragging Lumen.app to the Bin. Linux is unchanged.

### Migration
- The bare `lumen-macos-arm64` is still published next to the dmg, only for macOS installs up to 0.26: their updater
  looks for that file and swaps it into their Lumen.app, which then runs as 0.27 and from then on updates from the dmg.
  Without it those installs would see no update at all. It can go once they have moved on.

## [0.26.1] - 2026-12-09

### Fixed
- Tooltips with long lines (the context meter's, for one) no longer draw the wrapped lines on top of each other.

## [0.26.0] - 2026-12-09

### Added
- Smaller models for a **16 GB Mac** (and 10–12 GB cards) in Models → Recommended, all 7–8.5 GB so they stay on
  the GPU: **Gemma 4 12B** (Q5_K_XL, the new pick for a 16 GB Mac, and Q4_K_XL), **LFM2.5 24B-A2B** (MoE, 2B
  active, very fast), and two uncensored ones: **Gemma 4 12B Uncensored** (HauhauCS) and **Qwen3.5 9B
  Abliterated** (huihui-ai).

## [0.25.0] - 2026-12-09

### Added
- **Qwen4 35B-A3B Uncensored** (MoE, 3B active) in Models → Recommended: four sizes (Q4_K_M, IQ4_XS, IQ3_XXS,
  IQ2_XS, 22–35 GB) from bartowski's quants of OpenUncensored's model, for 12–24 GB cards with the experts that
  don't fit in RAM. They carry an "Uncensored" chip and are never picked as "Best for this PC".

## [0.24.0] - 2026-11-30

### Added
- **Send while it works**, like Claude: a message sent while the model is replying is queued (shown faded under the
  reply) and reaches the model at its next step, or starts the next turn as soon as the reply ends. Stop drops the
  queue.

### Fixed
- After an image was made, the chat model stayed unloaded until the next message (it looked as if every model had
  unloaded); it now loads back right away, in the background.
- A message sent while the model was loading (or unloaded) vanished until the model was ready; it now shows at once,
  with "Loading the chat model…" under it.

## [0.23.1] - 2026-11-30

### Fixed
- Settings, Models & engine and About stopped scrolling before their end, so the last settings and models could not
  be reached. Same cause as the chat fix in 0.23.0 (wrapped text measured against the wrong width); the pages now have
  an exact width too.

## [0.23.0] - 2026-11-30

### Added
- **Image generation.** Ask for a picture in any chat ("draw…", "generate an image of…"). The chat model plans the
  picture and writes the prompt in the style the image model expects, then Lumen makes it, with a live progress card
  (download on first use, loading, each sampling step, upscaling). Everything happens behind the scenes: the image
  engine (stable-diffusion.cpp, SHA-256 checked) and the model download by themselves, and when the chat model and the
  image model don't fit in VRAM together the chat model steps aside and loads again with your next message.
- **Settings → Images**: pick the image model (JANKU v7.77, NoobAI-XL 1.1, Illustrious XL 2.0 for anime;
  CyberRealistic Pony 18 and RealVisXL 5 for photos; all uncensored SDXL models except RealVisXL), switch its
  recommended LoRAs on or off (detail, micro details, a fast 8-step mode), and set the quality with a slider from Fast
  to Ultra (2× upscale). Images show full width in the chat; click to open them full size.
- Sexual or nude images involving minors are always refused, whatever is asked; images that mention children get
  nudity pushed out by the negative prompt.
- **Default assistant**: "Make default" on an assistant (Settings → Assistants) starts every new chat with it.
- **More ready-made assistants**: Tutor, Summarizer, Email & message writer, Brainstorm partner, Command-line helper
  and Chef (Settings → Assistants → "Add a ready-made one").

### Fixed
- A chat whose model had been unloaded (idle, by hand) refused the next message with "No model is loaded yet"; the
  last model now loads again by itself.
- The end of a chat could not be scrolled into view: replies with long wrapped paragraphs or bullet lists were measured
  shorter than they are, so their last lines (and whatever came after) stayed hidden under the message box. The
  reading column now has an exact width, so text is measured as it is drawn. Code blocks wrap instead of scrolling
  sideways.

## [0.22.0] - 2026-11-30

### Added
- **Several MCP servers without editing JSON**: Settings → Web & tools lists the servers as rows (status, tool count,
  trusted); "Add server" asks for a name, the command to start it (or its http address) and optional environment
  variables / headers, with Enabled and Trust switches. "Paste config" adds every server of an `{"mcpServers": …}`
  block copied from a README. They are still saved in the usual `mcpServers` format.
- **Secretary assistant**: drafts emails and messages, turns notes into action items, plans the day, prepares
  agendas and minutes. New installs get it; existing ones add it from Settings → Assistants ("Add a ready-made one").
- Each assistant can have its own temperature.

### Changed
- **English only.** The Reply language setting, the Romanian prompts, Romanian Wikipedia searches and the Romanian
  setup language are gone; replies are in English unless you ask for another language. The starter Translator now
  translates into English (an edited Translator is kept as it is).
- Assistants are compact rows that open to edit (no more page of open text boxes).
- The context meter in the chat header always shows the chat's limit: **AUTO** (the model's window) or e.g. **16k MAX**.
- The assistant menu marks the current assistant and links to "Manage assistants…".

### Fixed
- The assistant menu was drawn under the conversation, and clicking an assistant in it could close it without
  choosing.
- Text boxes: clicking places the caret where you click; drag, Shift+arrows, double-click (word) and triple-click
  (line) select; Ctrl+←/→ and Ctrl+Backspace/Delete work by word; the caret no longer re-wraps the text as it moves;
  one-line fields scroll sideways instead of growing past their box (the sidebar search did); long text in the
  composer and in Settings scrolls to keep the caret in view; Enter adds a line in multi-line Settings fields; the
  placeholder of an empty field is no longer cut off.
- Deleting an assistant could give the ones after it each other's ids (a chat then showed the wrong assistant).
- The context meter showed "0 / 1" before any model was loaded.
- Models page: the engine status and "Open folder" sit at the right of their cards again.

## [0.21.1] - 2026-11-30

### Fixed
- Opening the chat database twice at the same moment could fail with "duplicate column name: assistant_id" (seen
  when the tests ran in parallel on Windows); adding that column is now safe when another start got there first.

## [0.21.0] - 2026-11-30

### Changed
- **Settings in tabs**: Chat, Engine, Assistants, Web & tools, Projects, Local API and System, each with its own
  cards, so one area fits on screen instead of one long page. Every choice has its label above it, choice rows are as
  wide as their choices, empty lists say what to do, and unsaved text fields show "Unsaved changes" next to Save.
- **The model no longer loads when Lumen starts.** It loads with your first message (or from Models), so opening
  Lumen doesn't take up graphics memory. Settings → Engine → "Load the last model when Lumen starts" turns the old
  behaviour back on; it starts off for everyone, also after updating.

## [0.20.2] - 2026-11-30

### Fixed
- Models, Settings and About stay centred in a maximized or wide window (they were stuck to the left).

## [0.20.1] - 2026-11-30

### Fixed
- The 0.20.0 builds failed on GitHub (so 0.20.0 was never published): Linux stopped compiling because a newer `libc` dropped a constant that GPUI's archive code still uses (pinned to 0.2.189), and the newest Clippy flagged a loop in Settings. The unused `semver` dependency is gone.

## [0.20.0] - 2026-11-29

### Changed
- **A new window, in pure Rust**: the Tauri webview and its HTML/JS interface are replaced by a native window drawn
  on the GPU with GPUI (the toolkit of the Zed editor). It has the system's own title bar, so Windows 11 shows its
  full-size minimise / maximise / close buttons with snap layouts. No browser engine is inside any more: the program
  starts faster and uses far less memory (see below), and nothing in a reply can run as web code.
- **New look**: the AutoNode / AkulavBox design (light and dark follow the system, accent `#2d6fe8`, blue → indigo
  gradient on main buttons) with a warm colour for the model's reasoning.
- **GPU choice**: llama-server is now told which GPUs to use: every discrete card (with several cards the model is
  split across them and their VRAM adds up in the recommendations), an integrated GPU only when there is no discrete
  one, never a software renderer. Before, llama.cpp could put layers on an integrated GPU next to a fast card. The
  devices are looked up again after switching the backend.
- **Out of VRAM**: when another program (a game, say) takes VRAM while a model loads and the load fails for lack of
  memory, Lumen retries once with an 8k context instead of stopping with an error.
- Every window part kept its features: chats (search, pin, rename, export, delete, per-chat context limit), Think /
  Web / Research, attachments (picker and drag-and-drop; a dropped folder becomes the chat's project), assistants,
  tool confirmations, Undo for file changes, compression, the Models page (engine telemetry, installed models, add
  vision, catalog with fit badges, Hugging Face search, downloads), Settings (chat, engine, web, assistants, local
  API, MCP, projects), About and updates.
- Math in replies is shown as readable Unicode (fractions, roots, Greek, super- and subscripts, operators) instead of
  KaTeX typesetting; Mermaid diagrams show their source with a "diagram" label instead of a drawing.

### Added
- **NPU detection**: an NPU (Intel AI Boost, AMD Ryzen AI, Qualcomm, Apple Neural Engine) is shown on the Models page.
  llama.cpp has no NPU backend, so models still run on the GPU or CPU.
- The taskbar button flashes when a reply finishes, or a command waits for your OK, while Lumen is in the background.
- Starting Lumen again while it runs brings its window to the front.
- The Models page shows the engine log (with a copy button) and which GPUs the engine uses.
- Text boxes have a real caret: ← → Home End ↑ ↓, Delete, Ctrl+A / C / X / V.

### Removed
- The tray icon and "close to tray": closing the window ends Lumen and stops the engine.
- The Romanian interface (replies can still be in Romanian: Settings → Reply language).
- The `LumenData/webview` folder and the bundled web libraries (marked, DOMPurify, highlight.js, KaTeX, Mermaid).
- Node.js is no longer needed to build Lumen.

## [0.19.0] - 2026-11-24

### Added
- **Work in a folder**: drop a folder on the window and the chat works in it. Lumen opens (or creates) the folder's
  project, so the model can list, search, read and edit the files there; every change can still be undone.
- **Attach files**: drop files on the window, pick them with the new paperclip button, or paste a screenshot. Text,
  code, PDF and Word files go with the message (very long ones are cut, and the chip shows it); attachments are kept
  when you regenerate or edit the message.
- **Images**: models can now read images. On the Models page, "Add image support" downloads a model's vision part
  (about 0.6–0.9 GB, from the same Hugging Face repo); attached or pasted images then go to the model. Every model in
  the catalog has one. When VRAM is tight the vision part stays in RAM.
- **Assistants**: saved roles with their own instructions and temperature (Settings → Assistants), picked per chat
  with the Assistant button under the message box. Three starters: Translator, Writing editor, Code reviewer.
- **Local API**: an optional OpenAI-compatible server (Settings → Local API, off by default) so editor plugins, scripts
  and other apps can use the loaded model at `http://127.0.0.1:1235/v1`. Optional key; network access only with a key.
  It loads the last model if none is loaded.
- **Math and diagrams**: LaTeX in replies (`$…$`, `$$…$$`, `\(…\)`, `\[…\]`) is typeset with KaTeX, and ```` ```mermaid ````
  blocks are drawn as diagrams (the code is one click away).
- **Read aloud**: a speaker button on every reply reads it with the system's voices (a Romanian voice for Romanian text
  when one is installed); press again to stop.

### Changed
- Settings tabs wrap onto a second line instead of scrolling out of sight.

## [0.18.0] - 2026-11-24

### Added
- Model recommendations now fit the PC they run on. Lumen reads the installed RAM and every GPU llama.cpp sees
  (picking the biggest dedicated card, recognising integrated graphics and software renderers) and recommends the
  best catalog model that runs well there: the 27B models on 16–24 GB cards, Qwen3.5 9B on 8–12 GB, Qwen3.5 4B or 2B
  on small cards and laptops, and on a PC without a GPU a model that runs on the processor (the 35B-A3B MoE with
  32 GB of RAM or more, else 4B). Every model shows how it would run here: fits in VRAM, partial RAM offload, runs on
  the CPU, slow, or too big. The Models page and the welcome card show the GPU, VRAM and RAM they went by.
- New catalog models: Qwen3.5 9B Q8_0 (10–12 GB cards), Qwen3.5 4B and Qwen3.5 2B (laptops, no GPU, older PCs).
- A fresh install picks its engine by itself: CUDA when an NVIDIA driver is present, Vulkan otherwise (Metal on macOS).

### Fixed
- A PC without a graphics card was recommended the 13 GB model meant for 16 GB cards.
- With no GPU (or only a software renderer such as llvmpipe) llama-server no longer tries to offload to it: the
  model runs on the CPU directly.

## [0.17.0] - 2026-11-21

### Changed
- Settings are split into tabs – General, Engine, Chat, Web & MCP, Shortcuts, About – so each part fits on one screen
  instead of one long scrolling page. The tab bar stays at the top and the chosen tab is kept while you change settings.

## [0.16.1] - 2026-11-21

### Fixed
- MCP servers reached by URL failed the handshake with `HTTP 405 Method Not Allowed` when the address redirects
  (http to https, a proxy, another path): the redirect turned Lumen's POST into a GET. Lumen now follows redirects on
  the same host itself, keeps the POST and remembers the new address; a redirect to another site or from https to
  http is not followed, so the server's headers (a token) never go elsewhere.

## [0.16.0] - 2026-11-21

### Added
- **MCP servers**: Settings → MCP servers takes the usual `mcpServers` JSON. Local servers (`command` + `args`, over
  stdio) and remote ones (`url` + `headers`, Streamable HTTP) start with the first chat that needs tools; their tools
  reach the model as `mcp__<server>__<tool>`. Every call is confirmed in the chat (Run / Always in this chat / Deny)
  unless the server has `"trust": true`. Settings shows each server's state and tools, with Reconnect.

### Security
- The llama.cpp engine is installed only when it matches the SHA-256 GitHub publishes for the download; models and
  the embedding model are checked against Hugging Face's SHA-256. A damaged download is deleted.
- The local llama-servers require a random key per run, so web pages and other programs can't use the model through
  its port.
- Dependency updates for security advisories: `zip` 9 (symlink escapes when unpacking), `rusqlite` 0.43 (bundled
  SQLite fix), `pdf-extract` 0.12 (stack overflow on nested PDFs).

### Changed
- Windows 11 look: dark-mode colours (#202020 / #2b2b2b layers, subtle borders), the Windows accent, 4 px controls and
  8 px cards, Segoe UI Variable; no gradients or glows.
- Links point to the renamed repository `Akulav/lumen`.

### Fixed
- The Windows setup could not close a running Lumen in a folder whose name contains an apostrophe.

### Removed
- Moving data and apps from layouts before 0.15: the macOS `~/Library/Application Support/Lumen` data and old
  `/Applications/Lumen.app` / `~/Applications/Lumen.app`, the webview data in `com.akulav.lumen`, and the setup's
  takeover of the old NSIS install (Lumen 0.8 and earlier). Those versions need a fresh install (Windows: uninstall
  the old Lumen first; your `LumenData` stays).

## [0.15.1] - 2026-11-12

### Fixed
- Opening the database waits and retries when another connection is setting it up at the same moment instead of
  failing with "database is locked" (made the Linux CI tests fail now and then on a fresh test folder).

## [0.15.0] - 2026-11-12

### Changed
- **Everything lives in the folder you install Lumen to**: models, chats, settings, the engine and now also the
  window's own browser data (`LumenData/webview`) go to `LumenData` next to the program, never to `%LOCALAPPDATA%` or
  `~/.local/share`. Install on `D:\` and your models go to `D:\` too.
- Linux and macOS: the first start asks where to install with the system's folder picker (default
  `~/.local/share/lumen` or `~/Applications/Lumen`; `--install-dir <folder>` skips the question). The folder is
  remembered, so a newer download updates that copy. On macOS the data now sits next to `Lumen.app` instead of in
  `~/Library/Application Support/Lumen`; an older `Lumen.app` and its data move into the new folder.
- New README in the same style as the other Akulav apps.

## [0.14.1] - 2026-11-10

### Security
- Git tools no longer run programs named in a project's own `.git/config`: `core.fsmonitor`, clean/smudge filters
  (Git LFS's standard commands stay on) and textconv drivers are switched off for `git_status` / `git_diff`.
- Project file tools refuse paths that leave the project through a symlink or junction.
- `fetch_url` opens addresses on this computer or the local network (localhost, 192.168.x.x, *.local…) only when
  the user gave the link, also with Web on; allowed links are compared after resolving `..` and `user@` like the
  request does.
- The window has a Content-Security-Policy: no remote images in replies (a page could otherwise make the model leak
  text through an image URL), scripts only from the app.
- Opening a path from the UI is limited to folders; model downloads accept only `owner/name` repositories.

### Fixed
- A second reply in the same chat (double send, regenerate or edit while answering) is refused instead of taking
  over the first one's Stop button; regenerate no longer deletes the answer first and then fails.
- Errors before a reply starts ("No model is loaded yet", chat busy) are shown in the chat instead of vanishing;
  regenerate errors are no longer shown twice.
- Downloading the same model twice at once is refused (both wrote into one `.part` file).
- `fetch_url` stops reading at 25 MB instead of loading the whole response into memory first.

## [0.14.0] - 2026-11-08

### Changed
- Exactly three release files, one per system, and the same file installs and updates: `Lumen-setup.exe`,
  `lumen-linux-x64` and `lumen-macos-arm64` (plus `SHA256SUMS.txt`). The macOS disk image is gone: started from
  Downloads, `lumen-macos-arm64` builds `~/Applications/Lumen.app` around itself (icon, ad-hoc signature) and opens it;
  an existing `/Applications/Lumen.app` from the disk image is updated in place instead.
- macOS: `--uninstall` now removes Lumen.app (`--delete-data` also the data); `--here` runs without installing.
- Linux / macOS: a copy started with `--here` stays portable after an update instead of installing itself.

## [0.13.0] - 2026-11-08

### Added
- CUDA engine for NVIDIA cards (Windows and Linux): Settings → GPU backend → CUDA. Lumen checks the NVIDIA driver,
  picks llama.cpp's CUDA 12 or CUDA 13 build to match the driver and card, and installs NVIDIA's runtime libraries
  with it (first download ≈ 600 MB). Usually faster than Vulkan on NVIDIA, especially at reading long prompts. On an
  NVIDIA card it is marked as recommended; without an NVIDIA driver it says so before downloading anything.

## [0.12.1] - 2026-11-07

### Fixed
- Context meter: with no model loaded it measured against a 2,048-token window ("40k / 2k"). It now uses the
  window of the model loaded last (remembered across restarts), shows only the tokens used if no model was ever
  loaded, and switches to the real window as soon as a model loads.

## [0.12.0] - 2026-11-07

### Added
- Error messages can be copied (Copy button on error toasts), and clicking the status bar's cut-off message shows it in
  full.

### Fixed
- Error messages could run off the screen or vanish before you read them, with no way to close them. Toasts now have
  a close button, stay while you hover them, wrap long text (paths, crash logs) and scroll inside instead of growing
  past the window; at most four show at once and a repeated message doesn't stack. Esc closes them. The error box in a
  chat wraps, has a height limit and can be dismissed; long dialogs scroll.

### Removed
- Two unused interface strings; a formatting nit.

## [0.11.0] - 2026-11-07

### Added
- A new chat gets a name the moment you send its first message (from your words); the model's own title replaces it
  when the reply is done. Long project tasks no longer sit as "New chat", and a stopped turn keeps its name.
  Renaming the chat yourself always wins.

### Fixed
- Going to another chat or page while Lumen is writing no longer looks like it stopped: the reply keeps running, and
  when you come back the chat shows what it has written so far (or the tool it is running) and keeps streaming.
- Esc stopped the reply even when you were on Settings or Models, renaming a chat or editing a message. It now stops
  it only in the chat view, when you're not typing elsewhere.
- Loading another model or unloading while a reply is running now asks first (it restarts the engine).

## [0.10.0] - 2026-11-07

### Added
- Lumen can read links you give it even with Web off: a link in your message, or in a project file it read (e.g. a
  TODO that points to a GitHub repository), and pages under that link (for a GitHub repository also its raw files).
  Web search and other addresses still need Web on. Before, the model said it couldn't open the link.

### Fixed
- Unloading or switching the model while a reply was being written made Lumen think llama-server had crashed: it
  restarted the model you had just unloaded and the reply was lost without a word. Unload, switch and quit now stop
  the reply first.
- A page that needs a login (a private GitHub repository answers 404) now says so to the model, instead of a bare
  "HTTP 404".

## [0.9.0] - 2026-11-07

### Added
- Linux (x86-64) and macOS (Apple Silicon) versions, built automatically with Windows on every release. Linux: one
  program that installs itself (app menu entry); macOS: Lumen.app in a disk image. llama.cpp runs with Vulkan/ROCm/CPU
  on Linux and Metal on macOS.
- New Windows setup (Inno Setup, English/Romanian): `Lumen-setup.exe` is the only Windows file and also the update.
  Existing installs (0.8 and earlier) are taken over in place; LumenData is kept.
- Check for updates button in the sidebar and Settings, next to the Update button.
- "Made by Akulav" on the welcome screen, in the setup, the exe and the macOS app.
- Delete a chat from a project's page (trash button on each chat in the list).
- Delete a single exchange: the trash button on your message removes it and Lumen's reply (with its tool steps),
  without deleting the whole chat.
- When a reply finishes while Lumen is in the background, the taskbar button flashes (Dock icon bounces on macOS);
  when Lumen is hidden in the tray, the tray tooltip says a reply is ready.

### Changed
- Releases build and publish all three systems with one checksum list; the release notes list the file per system.
- README and CLAUDE.md rewritten for the new layout.

### Fixed
- A long request ("check the project and see what features may be missing") could end with reasoning and tool calls
  but no answer and no error: it used all 40 tool rounds, and the turn then just stopped. Now the model is told when
  5 rounds are left, and if the rounds still run out it is asked once more, with tools off, to answer from what it
  found (a reply with reasoning but no text gets the same). If even that gives no text, the chat says why.
- "bad allocation" in long chats: llama-server copied whole conversations into its RAM prompt cache (up to 8 GB) and
  ran out of memory (RAM + page file). The cache is now sized from the free memory, and the error is explained.

## [0.8.1] - 2026-11-05

### Fixed
- When llama-server crashed or dropped the connection mid-reply (seen at the end of a long code audit), the turn
  failed with a connection error, and Lumen kept showing the model as ready, so every later message failed too.
  Now:
  - a lost connection restarts the model server and retries the reply once (a toast says so);
  - `audit_code` does the same per batch, and if the server dies again it stops early and keeps the findings so far;
  - a server that exits on its own is noticed within a second: the status bar says it stopped (with the exit code,
    e.g. access violation or failed assertion), and the next message reloads the model.
- The server log is now also written to `LumenData\logs\lumen.log` (rotated at 8 MB), so the reason for a crash
  survives closing the app.

## [0.8.0] - 2026-11-05

### Added
- A proper installer: English/Romanian language choice, Lumen icon, branded welcome/finish and header images,
  publisher "Akulav", Start menu shortcut, optional desktop shortcut and "run Lumen" at the end. Installs per user
  without administrator rights.
- `run.bat` now builds the installer next to the portable exe (`dist\Lumen_X.Y.Z_x64-setup.exe`);
  `run.bat quick` builds only the portable exe.

### Fixed
- The taskbar, Alt+Tab and Task Manager showed a generic icon for Lumen: the window only had a small icon. It now
  also gets a big one, picked from the app icon for the screen's DPI.
- Uninstalling with "Delete the application data" ticked now also removes `LumenData` (models, chats, settings)
  of an installed copy; before, it stayed behind in `%LOCALAPPDATA%\Lumen`. Updates keep everything.

## [0.7.1] - 2026-11-05

### Fixed
- "request exceeds the available context size" in long conversations: when llama-server rejects a prompt, Lumen now
  also summarises the earlier turns (not only old tool results) before it retries, and it compresses a little
  earlier before sending (at 80 % of the window instead of 90 %), leaving room for the estimate's error and the reply.

## [0.7.0] - 2026-11-05

### Added
- `audit_code`: audits a whole project or folder of any size. The source files are reviewed in batches that fit
  the model's window, each in a fresh context, and all findings land in one review card (with how many files and
  batches were covered). The tool card shows live progress, and Stop works between batches. Lockfiles, minified,
  vendored and generated files are skipped.

### Fixed
- Long tool sessions in a single message (for example "audit this project") no longer run out of context and fail.
  Compression only summarised earlier messages, so one long turn kept growing until llama-server rejected it. Now:
  - each tool result is cut to fit the room left in the window (start and end kept, with a hint to ask for less);
  - when the prompt gets near the limit, the oldest tool results are replaced by a one-line note (still shown in
    full in the chat), so the model keeps working;
  - if llama-server still reports a context overflow, Lumen prunes harder and retries once, then explains what to do
    instead of failing with a raw error.
- The system prompt tells the model that its context is limited: use `audit_code` for big reviews, read files in
  ranges, and prefer `grep`/`find_symbol` over reading everything.

## [0.6.1] - 2026-11-05

### Fixed
- Chats started from the sidebar could not see a project's files even after the folder was indexed, because only
  chats created on the project page were linked to it. New chat (and Ctrl+N) now creates the chat in the project
  you are in (its page or one of its chats, the button says "New chat in …").
- Any chat can be linked to a project, moved to another one or taken out of it: the "Link to project" button in
  the top bar of a standalone chat, or "Move to project" in the chat menu. The files and tools work from the next
  message.

## [0.6.0] - 2026-11-05

### Added
- Code review tools the model uses on its own in project chats: `grep` (exact/regex search with context lines),
  `file_outline` (functions, classes and other definitions with line numbers), `find_symbol` (definitions and every
  usage of an identifier), `compare_files`, `git_status` and `git_diff` (uncommitted, staged or against a
  branch/commit; works with Git for Windows or the git bundled with GitHub Desktop).
- `run_command`: the model can run the project's own tests, linter, type-checker or build. Every command waits for
  your OK in the chat (Run / Always in this chat / Deny); git asks the same way. Runs without a console window, is
  killed with its child processes on timeout or Stop, and its output comes back to the model.
- Code review card: the model reports findings with file, line, severity, problem and fix, sorted by severity
  with the offending line shown; copy the whole review as Markdown.
- General tools in every chat: `calculate` (exact arithmetic and math functions) and `current_datetime`.
- The system prompt now tells the model when to review code by itself (scope with git, read callers, run checks,
  then report findings).

### Changed
- Diff cards without an Undo (git diffs, file comparisons) no longer show the button, and the stray empty last
  line in diff cards is gone.

## [0.5.0] - 2026-11-04

### Added
- Update check: Lumen looks for new Lumen and llama.cpp releases on GitHub at start-up and every 6 hours
  (Settings → About, can be turned off). When one exists, an Update entry appears in the sidebar and in the
  tray's right-click menu, and Settings shows what's new.
- One-click Lumen update: downloads the release, verifies it against the release's SHA256SUMS.txt, installs it
  (portable copies swap the exe, installed copies run the installer) and restarts.
- llama.cpp engine updates are offered the same way; the model is reloaded afterwards.
- Engine telemetry panel (chip icon in the status bar): GPU and CPU load of llama-server, VRAM/shared/RAM,
  uptime, live/last/average generation speed, prompt-processing speed, and the server's token and request
  counters since the model loaded. Everything stays on the PC.
- GPU and CPU load in the status bar, and prompt-processing speed under each reply.

## [0.4.0] - 2026-11-04

### Added
- Auto-unload: the model is unloaded after a set idle time to free VRAM (Settings → Engine, default 30 min,
  or Never). The next message reloads it automatically, and the status bar says why it was unloaded.
- DuckDuckGo search provider (no API key), now the default for new installs. It uses DuckDuckGo's official
  Instant Answer API (topic summaries and official sites) and fills the rest with Wikipedia results.
  Existing installs keep their saved provider; switch in Settings → Web search.

### Fixed
- Changing a setting after loading a different model no longer resets "Load last model on start" to the old model.

### Changed
- Releases publish automatically: pushing a new `package.json` version to `main` makes the Release workflow
  create the `vX.Y.Z` tag, build and publish. No local tag push (or GitHub sign-in from the terminal) needed.

## [0.3.0] - 2026-11-04

### Added
- LICENSE: source-available terms (run releases and modify privately; no redistribution or commercial use).
- Export a chat as Markdown (chat menu or Ctrl+Shift+E), including reasoning and tool calls.
- Sidebar search also finds chats by what was said in them, not only by title.
- Custom instructions (Settings → Chat): always-on guidance added to every chat's system prompt.
- Unsent text is kept per chat when switching between chats.
- "Jump to latest" button when you scroll up in a long chat.
- Keyboard shortcuts: Ctrl+K (search), Ctrl+, (settings), Esc closes menus and dialogs before it stops a
  generation, Enter confirms dialogs. All shortcuts are listed in Settings.
- Message timestamps on hover.

### Changed
- Remaining hard-coded English UI strings (settings sections, status bar tooltips, model list) are translated.
- The Wikipedia User-Agent now reports the real app version.

### Removed
- Internal cleanup: unused `once_cell` dependency, unused catalog/state fields, duplicated server-spawn,
  log, row-mapping and UI helpers; project deletion now runs in a single transaction. Clippy is warning-free.

## [0.2.1] - 2026-11-03
### Added
- GitHub Actions: `CI` checks every push/PR (cargo check, UI syntax, version match); `Release` builds the
  exe + NSIS installer on `v*` tags and publishes a GitHub release with a portable zip, the installer
  and SHA256 checksums. The release notes come from this changelog.
- `npm run release` (scripts/release.ps1): checks the version and notes, then tags and pushes.

### Fixed
- `version:bump` no longer garbles non-ASCII characters in CHANGELOG.md on Windows PowerShell 5.
- `version:bump` also updates the app's version in `Cargo.lock`, so `cargo check --locked` keeps passing.

## [0.2.0] - 2026-11-03
### Added
- `run.bat`: one-click build that installs Node.js, Rust and the MSVC build tools when missing.
- Single-source versioning (package.json → Tauri, synced into Cargo.toml) and this changelog.
- Version and "Made by Akulav" shown in the sidebar and Settings → About.
- `CLAUDE.md` with architecture notes, a proper `.gitignore`, and code comments.

### Changed
- Web search uses official APIs (Brave, Tavily, SearXNG) with Wikipedia as the keyless fallback.
- Reasoning budget is capped at 8k tokens so small models cannot think forever.

## [0.1.0] - 2026-11-03
### Added
- First release: chats, projects with hybrid RAG and file editing (diff + undo), deep research,
  auto-compression, live context meter, model manager, tok/s + VRAM/RAM metrics, tray, EN/RO UI.
