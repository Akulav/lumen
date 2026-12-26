//! Settings, one tab per area (TABS; the engine's own settings are on the Engine page), and About & updates. Switches and choices apply at once; text fields apply
//! with "Save changes".

use gpui::{div, img, prelude::*, px, AnyElement, Context, FontWeight, ScrollHandle, SharedString, Window};

use serde_json::Value;

use super::app::Lumen;
use super::widgets::{self, Editor, Kind};
use crate::commands;
use crate::host::State;
use crate::mcp;
use crate::state::Assistant;

/// Settings' tabs: (key, icon, name). `Lumen::settings_tab` holds the open one.
pub const TABS: [(&str, &str, &str); 7] = [
    ("chat", "chat", "Chat"),
    ("assistants", "user", "Assistants"),
    ("images", "image", "Images"),
    ("tools", "globe", "Web & tools"),
    ("projects", "folder", "Projects"),
    ("api", "plug", "Phone & API"),
    ("system", "gear", "System"),
];

/// One assistant being edited in Settings → Assistants (a row that opens to show its fields).
pub struct AssistantEdit {
    /// None: added in this session, gets an id when saved
    pub id: Option<String>,
    pub name: Editor,
    pub instructions: Editor,
    pub temperature: Option<f32>,
    pub open: bool,
}

impl AssistantEdit {
    fn new(cx: &mut Context<Lumen>, a: Option<&Assistant>, open: bool) -> Self {
        let mut name = Editor::new(cx, "Name", false);
        name.max_len = 60;
        let mut instructions = Editor::area(cx, "Instructions: who it is and how it answers");
        if let Some(a) = a {
            name.set(a.name.clone());
            instructions.set(a.instructions.clone());
        }
        Self { id: a.map(|a| a.id.clone()).filter(|id| !id.is_empty()), name, instructions, temperature: a.and_then(|a| a.temperature), open }
    }
}

/// One MCP server being edited in Settings → Web & tools.
pub struct McpEdit {
    pub name: Editor,
    /// the command line (local program) or the http(s) address
    pub target: Editor,
    /// environment variables (program) or headers (address): `KEY=value; …`
    pub env: Editor,
    pub trust: bool,
    pub disabled: bool,
    /// kept as it was (only settable in pasted configurations)
    pub cwd: Option<String>,
    pub open: bool,
}

impl McpEdit {
    fn new(cx: &mut Context<Lumen>, c: Option<&mcp::ServerConfig>, open: bool) -> Self {
        let mut name = Editor::new(cx, "Name (e.g. files)", false);
        name.max_len = 40;
        let mut target = Editor::new(cx, "npx -y @modelcontextprotocol/server-filesystem C:/notes   or   https://…/mcp", false);
        let mut env = Editor::new(cx, "KEY=value; OTHER=value", false);
        if let Some(c) = c {
            name.set(c.name.clone());
            match (&c.command, &c.url) {
                (Some(cmd), _) => {
                    target.set(mcp::join_command(cmd, &c.args));
                    env.set(mcp::fmt_pairs(&c.env, "="));
                }
                (None, Some(u)) => {
                    target.set(u.clone());
                    env.set(mcp::fmt_pairs(&c.headers, ": "));
                }
                _ => {}
            }
        }
        Self { name, target, env, trust: c.is_some_and(|c| c.trust), disabled: c.is_some_and(|c| c.disabled), cwd: c.and_then(|c| c.cwd.clone()), open }
    }

    fn is_url(&self) -> bool {
        let t = self.target.text.trim();
        t.starts_with("http://") || t.starts_with("https://")
    }

    /// The server as configured, or why it can't be.
    fn config(&self) -> Result<mcp::ServerConfig, String> {
        let name = self.name.text.trim().to_string();
        let target = self.target.text.trim();
        if target.is_empty() {
            return Err(format!("MCP server \"{name}\" needs a command or an address."));
        }
        let mut c = mcp::ServerConfig { name, command: None, args: vec![], env: vec![], cwd: None, url: None, headers: vec![], trust: self.trust, disabled: self.disabled };
        if self.is_url() {
            c.url = Some(target.to_string());
            c.headers = mcp::parse_pairs(&self.env.text);
        } else {
            let mut words = mcp::split_command(target).into_iter();
            c.command = words.next();
            c.args = words.collect();
            c.env = mcp::parse_pairs(&self.env.text);
            c.cwd = self.cwd.clone();
        }
        Ok(c)
    }
}

pub fn project_editor(cx: &mut Context<Lumen>) -> Editor {
    Editor::area(cx, "Instructions for this project (how to build it, conventions…)")
}

impl Lumen {
    pub fn reload_settings_fields(&mut self, cx: &mut Context<Self>) {
        let s = self.settings.clone();
        let mut f = |k: &'static str, v: String, hint: &str, multi: bool, secret: bool| {
            let mut e = if multi { Editor::area(cx, hint.to_string()) } else { Editor::new(cx, hint.to_string(), false) };
            e.set(v);
            e.secret = secret;
            (k, e)
        };
        self.fields = [
            f("custom_instructions", s.custom_instructions.clone(), "Always-on guidance for every chat (e.g. \"I use Windows and PowerShell\")", true, false),
            f("search_key", s.search_key.clone(), "API key for Brave or Tavily", false, true),
            f("searxng_url", s.searxng_url.clone(), "https://your-searxng.example", false, false),
            f("api_port", s.api_port.to_string(), "1235", false, false),
            f("api_key", s.api_key.clone(), "Optional key (required for LAN access)", false, true),
        ]
        .into_iter()
        .collect();
        self.assistant_edits = s.assistants.iter().map(|a| AssistantEdit::new(cx, Some(a), false)).collect();
        self.mcp_edits = mcp::parse_config(&s.mcp_config).unwrap_or_default().iter().map(|c| McpEdit::new(cx, Some(c), false)).collect();
        self.project_edits = self
            .projects
            .clone()
            .into_iter()
            .map(|p| {
                let mut e = project_editor(cx);
                e.set(p.instructions);
                (p.id, e)
            })
            .collect();
        self.settings_dirty = false;
    }

    /// Adds the servers of an `mcpServers` JSON on the clipboard (a server with the same name is replaced).
    fn paste_mcp(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        match mcp::parse_config(&text) {
            Ok(list) if !list.is_empty() => {
                let n = list.len();
                for c in list {
                    let e = McpEdit::new(cx, Some(&c), false);
                    match self.mcp_edits.iter().position(|m| m.name.text.trim() == c.name) {
                        Some(i) => self.mcp_edits[i] = e,
                        None => self.mcp_edits.push(e),
                    }
                }
                self.settings_dirty = true;
                self.toast(format!("Added {n} server{} from the clipboard. Save changes to use them.", if n == 1 { "" } else { "s" }), false);
            }
            Ok(_) => self.toast("Copy an MCP configuration ({\"mcpServers\": {…}}) first, then paste it here.", true),
            Err(e) => self.toast(format!("The clipboard doesn't hold an MCP configuration: {e}"), true),
        }
        cx.notify();
    }

    /// Applies `self.settings` (and, when `with_fields`, the text fields) to the backend.
    pub fn save_settings(&mut self, cx: &mut Context<Self>) {
        let r = commands::set_settings(self.app.clone(), State(&self.st), self.settings.clone());
        match r {
            Ok(()) => self.settings = self.st.settings.read().clone(),
            Err(e) => self.toast(e, true),
        }
        self.api_line = commands::api_status(self.s());
        cx.notify();
    }

    /// Lumen in the phone's browser: one switch (it makes the key and opens the local API to the network), the
    /// address and a QR code with the key in it.
    fn render_phone_card(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        // (the server starts in the background: always its state now)
        self.api_line = commands::api_status(self.s());
        let s = &self.settings;
        let on = s.api_enabled && s.api_lan && !s.api_key.is_empty();
        let failed = self.api_line.strip_prefix("error: ").map(str::to_string).filter(|_| on);
        let addr = crate::phone::lan_ip().filter(|_| on);
        let qr = addr.as_ref().filter(|_| self.phone_qr).map(|ip| crate::phone::link(ip, s.api_port, &s.api_key));
        let port = s.api_port;
        let blocked = on && crate::phone::reachable() == Some(false);
        let seen = self.st.api_seen.read().clone().map(|(ip, at, ok)| {
            let min = (crate::state::now_ms() - at) / 60_000;
            let when = match min {
                0 => "just now".to_string(),
                1..=59 => format!("{min} min ago"),
                _ => format!("{} h ago", min / 60),
            };
            if ok {
                (format!("Connected: {ip}, {when}"), true)
            } else {
                (format!("{ip} reached this computer {when}, but stopped at the certificate warning. Accept it there to go on."), false)
            }
        });
        widgets::card(t)
            .child(widgets::section_title(t, "chat", "Lumen in your browser", "Your chats on your phone, tablet or another computer, answered by this one"))
            .child(widgets::switch_row("phone-on", "Use Lumen from other devices", "For devices on your own network, with a key", on, t).on_click(cx.listener(move |me, _, _, cx| {
                if on {
                    me.settings.api_lan = false;
                    me.phone_qr = false;
                } else {
                    if me.settings.api_key.is_empty() {
                        me.settings.api_key = crate::state::new_id();
                    }
                    me.settings.api_enabled = true;
                    me.settings.api_lan = true;
                    me.phone_qr = true;
                }
                let key = me.settings.api_key.clone();
                if let Some(f) = me.fields.get_mut("api_key") {
                    f.set(key);
                }
                me.save_settings(cx);
            })))
            .when_some(failed, |d, e| d.child(div().w_full().text_size(px(12.5)).text_color(t.bad).child(e)))
            .when(on && addr.is_none(), |d| d.child(div().w_full().text_size(px(12.5)).text_color(t.warn).child("This computer isn't on a network right now.")))
            .when(on && blocked, |d| {
                d.child(
                    div()
                        .w_full()
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(10.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(t.warn)
                        .child(div().w_full().text_size(px(13.5)).font_weight(gpui::FontWeight::SEMIBOLD).child("Windows Firewall is blocking your other devices"))
                        .child(div().w_full().text_size(px(12.5)).line_height(px(18.)).text_color(t.text2).child("Until Lumen is allowed, neither the page nor an app on them can reach it. Windows asks for the administrator's OK; the rule is only for Lumen, and only for devices on this network."))
                        .child(widgets::button("phone-firewall", if self.fw_busy { "Waiting for Windows…" } else { "Allow Lumen in the firewall" }, Kind::Primary, !self.fw_busy, t).on_click(cx.listener(|me, _, _, cx| {
                            if me.fw_busy {
                                return;
                            }
                            me.fw_busy = true;
                            me.run(cx, async { tokio::task::spawn_blocking(crate::platform::firewall_allow).await.unwrap_or_else(|e| Err(e.to_string())) }, |me, r, cx| {
                                me.fw_busy = false;
                                match r {
                                    Ok(()) => me.toast("Lumen is allowed. Open the page on your phone again.", false),
                                    Err(e) => me.toast(e, true),
                                }
                                cx.notify();
                            });
                            cx.notify();
                        }))),
                )
            })
            .when_some(seen.filter(|_| on), |d, (text, ok)| d.child(div().w_full().text_size(px(12.5)).text_color(if ok { t.good } else { t.warn }).child(text)))
            .when_some(addr, |d, ip| {
                let copy = format!("https://{ip}:{port}");
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().px(px(12.)).py(px(8.)).rounded(px(9.)).bg(t.surface2).font_family(super::theme::MONO).text_size(px(13.)).child(copy.clone()))
                        .child(widgets::icon_button("phone-copy", "copy", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Copy the address".into()], t.dark)).on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()))))
                        .child(widgets::button("phone-qr", if self.phone_qr { "Hide QR code" } else { "Show QR code" }, Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                            me.phone_qr = !me.phone_qr;
                            cx.notify();
                        }))),
                )
            })
            .when_some(qr.and_then(|l| qr_code(&l)), |d, code| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(code)
                        .child(div().w(px(320.)).flex().flex_col().gap(px(8.)).text_size(px(12.5)).line_height(px(18.)).text_color(t.text2).child(div().w_full().child("Scan it with the phone's camera, or open the address on another computer and type the key from below. The code signs in, so show it only to people who may read your chats.")).child(div().w_full().text_color(t.text).child("The first time, the phone warns that the connection isn't private: it doesn't know the certificate this computer made. On an iPhone tap Show Details, then \"visit this website\"; on Android Advanced, then Proceed.")).child(div().w_full().text_color(t.text3).child("Tip: add the page to the phone's home screen. Away from home, a private network such as Tailscale works with the same page."))),
                )
            })
    }

    /// What to type into (or scan with) another app, and what the last one asked for.
    fn render_connect(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let s = &self.settings;
        let ip = crate::phone::lan_ip().filter(|_| s.api_lan);
        let address = format!("http://{}:{}/v1", ip.as_deref().unwrap_or("127.0.0.1"), s.api_port);
        let key = s.api_key.clone();
        let last = self.st.api_last.read().clone().map(|(who, what, code, at)| {
            let min = (crate::state::now_ms() - at) / 60_000;
            let when = if min == 0 { "just now".to_string() } else if min < 60 { format!("{min} min ago") } else { format!("{} h ago", min / 60) };
            let how = match code {
                200 => "answered".to_string(),
                401 => "refused: its API key is missing or wrong".into(),
                404 => "Lumen has no such address: check what follows the port in the app".into(),
                409 => "refused: the model was busy".into(),
                499 => "the app hung up before the answer".into(),
                c => format!("error {c}"),
            };
            (format!("Last request: {what}, {how} ({who}, {when})"), code == 200)
        });
        let qr = match self.app_qr {
            "address" => qr_code(&address),
            "key" if !key.is_empty() => qr_code(&key),
            _ => None,
        };
        let row = |id: &'static str, name: &'static str, text: String, shown: String| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().w(px(64.)).flex_none().text_size(px(12.5)).text_color(t.text3).child(name))
                .child(div().whitespace_nowrap().px(px(12.)).py(px(7.)).rounded(px(9.)).bg(t.surface2).font_family(super::theme::MONO).text_size(px(13.)).child(shown))
                .child(widgets::icon_button(id, "copy", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Copy".into()], t.dark)).on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()))))
        };
        let pick = |id: &'static str, label: &'static str, what: &'static str, now: &'static str, cx: &mut Context<Self>| {
            widgets::button(id, if now == what { "Hide QR code" } else { label }, Kind::Secondary, true, t).on_click(cx.listener(move |me, _, _, cx| {
                me.app_qr = if me.app_qr == what { "" } else { what };
                cx.notify();
            }))
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child("Connect an app"))
            .child(row("app-address", "Address", address.clone(), address))
            .when(!key.is_empty(), |d| d.child(row("app-key", "API key", key.clone(), "\u{2022}".repeat(12))))
            .child(div().w_full().text_size(px(12.5)).line_height(px(18.)).text_color(t.text2).child("For any app that takes an OpenAI-compatible or custom server. The model loads with the app's first message, which can take a minute. Apps can't accept this computer's own certificate, so this address is plain http: use it only on a network you trust."))
            .when(ip.is_some(), |d| {
                let now = self.app_qr;
                d.child(div().flex().gap(px(8.)).child(pick("app-qr-address", "QR code: address", "address", now, cx)).when(!key.is_empty(), |d| d.child(pick("app-qr-key", "QR code: API key", "key", now, cx))))
            })
            .children(qr.filter(|_| ip.is_some()).map(|q| div().flex().child(q)))
            .when_some(last, |d, (text, ok)| d.child(div().w_full().text_size(px(12.5)).line_height(px(18.)).text_color(if ok { t.good } else { t.warn }).child(text)))
    }

    fn save_fields(&mut self, cx: &mut Context<Self>) {
        let get = |me: &Self, k: &str| me.fields.get(k).map(|e| e.text.clone()).unwrap_or_default();
        self.settings.custom_instructions = get(self, "custom_instructions");
        self.settings.search_key = get(self, "search_key").trim().to_string();
        self.settings.searxng_url = get(self, "searxng_url").trim().to_string();
        self.settings.api_key = get(self, "api_key").trim().to_string();
        match get(self, "api_port").trim().parse::<u16>() {
            Ok(p) if p >= 1024 => self.settings.api_port = p,
            _ => self.toast("The API port must be a number from 1024 to 65535.", true),
        }
        // MCP servers: rows without a name are dropped; each named one needs a command or an address
        let mut servers = Vec::new();
        for m in self.mcp_edits.iter().filter(|m| !m.name.text.trim().is_empty()) {
            match m.config() {
                Ok(c) if servers.iter().any(|s: &mcp::ServerConfig| s.name == c.name) => {
                    return self.toast(format!("Two MCP servers are called \"{}\"; rename one.", c.name), true);
                }
                Ok(c) => servers.push(c),
                Err(e) => return self.toast(e, true),
            }
        }
        let mcp_config = mcp::to_config(&servers);
        if let Err(e) = mcp::parse_config(&mcp_config) {
            return self.toast(e.to_string(), true);
        }
        self.settings.mcp_config = mcp_config;
        self.settings.assistants = self
            .assistant_edits
            .iter()
            .filter(|a| !a.name.text.trim().is_empty())
            .map(|a| Assistant {
                id: a.id.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                name: a.name.text.trim().to_string(),
                instructions: a.instructions.text.trim().to_string(),
                temperature: a.temperature,
            })
            .collect();
        let changed: Vec<(String, String, String)> = self
            .project_edits
            .iter()
            .filter_map(|(id, e)| self.projects.iter().find(|p| &p.id == id).filter(|p| p.instructions != e.text).map(|p| (id.clone(), p.name.clone(), e.text.clone())))
            .collect();
        for (id, name, instructions) in changed {
            if let Err(err) = commands::update_project(State(&self.st), id, name, instructions) {
                self.toast(err, true);
            }
        }
        self.refresh_lists();
        self.save_settings(cx);
        self.reload_settings_fields(cx);
        self.toast("Settings saved", false);
    }

    /// The cards of one settings area: a Settings tab, or "engine" (shown on the Engine page).
    pub fn settings_cards(&mut self, tab: &str, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.theme;
        let s = self.settings.clone();
        let label = |text: &str| div().text_size(px(12.5)).text_color(t.text2).child(text.to_string());

        // a switch that flips one bool setting and saves
        macro_rules! switch {
            ($id:literal, $field:ident, $label:expr, $note:expr) => {
                widgets::switch_row($id, $label, $note, s.$field, t).on_click(cx.listener(|me, _, _, cx| {
                    me.settings.$field = !me.settings.$field;
                    me.save_settings(cx);
                }))
            };
        }
        // a row of choices for one setting
        macro_rules! choice {
            ($id:literal, $field:ident, $opts:expr, $cur:expr) => {{
                let (row, items) = widgets::segmented($id, $opts, &$cur, t);
                // (in a row of its own, so it's as wide as its choices instead of the whole card)
                div().flex().child(row.children(items.into_iter().map(|(v, el)| {
                    el.on_click(cx.listener(move |me, _, _, cx| {
                        #[allow(irrefutable_let_patterns)]
                        if let Ok(x) = v.parse() {
                            me.settings.$field = x;
                            me.save_settings(cx);
                        }
                    }))
                })))
            }};
        }
        // a label above its control
        macro_rules! field {
            ($text:expr, $control:expr) => {
                div().flex().flex_col().gap(px(6.)).child(label($text)).child($control)
            };
        }
        let note = |text: &str| div().text_size(px(12.)).text_color(t.text3).child(text.to_string());

        match tab {
            "engine" => vec![
                widgets::card(t)
                    .child(widgets::section_title(t, "power", "Loading", "When the model takes up memory"))
                    .child(switch!("load-at-start", load_model_at_start, "Load the last model when Lumen starts", "Off: it loads with your first message, or from Models"))
                    .child(field!("Unload the model after being idle", choice!("idle", idle_unload_min, vec![("0", "Never".to_string()), ("10", "10 min".into()), ("30", "30 min".into()), ("60", "1 hour".into())], s.idle_unload_min.to_string())))
                    .child(note("An unloaded model comes back by itself with the next message."))
                    .into_any_element(),
                widgets::card(t)
                    .child(widgets::section_title(t, "server", "Model settings", "Apply from the next message (the model loads again with them)"))
                    .child(field!("Context size", choice!("ctx", ctx_size, vec![("0", "Auto (fit VRAM)".to_string()), ("8192", "8k".into()), ("16384", "16k".into()), ("32768", "32k".into()), ("65536", "64k".into()), ("131072", "128k".into())], s.ctx_size.to_string())))
                    .child(field!("KV cache precision", choice!("kv", kv_cache, vec![("f16", "f16 (best)".to_string()), ("q8_0", "q8_0 (half the memory)".into()), ("q4_0", "q4_0 (smallest)".into())], s.kv_cache)))
                    .child(field!("MoE expert layers kept in RAM", choice!("moe", n_cpu_moe, vec![("0", "Auto".to_string()), ("8", "8".into()), ("16", "16".into()), ("32", "32".into()), ("99", "All".into())], s.n_cpu_moe.to_string())))
                    .child(note("Auto lets llama.cpp's --fit decide how much of a mixture-of-experts model stays on the GPU."))
                    .into_any_element(),
            ],
            "assistants" => {
                let mut card = widgets::card(t).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().flex_1().min_w(px(0.)).child(widgets::section_title(t, "user", "Assistants", "Standing instructions you pick per chat, from the chat's header")))
                        .child(widgets::icon_button("add-assistant", "plus", "New", Kind::Secondary, true, t).on_click(cx.listener(|me, _, window, cx| {
                            for a in me.assistant_edits.iter_mut() {
                                a.open = false;
                            }
                            let a = AssistantEdit::new(cx, None, true);
                            window.focus(&a.name.focus);
                            me.assistant_edits.push(a);
                            me.settings_dirty = true;
                            cx.notify();
                        }))),
                );
                if self.assistant_edits.is_empty() {
                    card = card.child(note("No assistants yet. Add one to give a chat a role, like a secretary or a code reviewer."));
                }
                for (i, a) in self.assistant_edits.iter().enumerate() {
                    let name = a.name.text.trim();
                    let head = widgets::list_row(
                        ("as-row", i),
                        t,
                        a.open,
                        div().size(px(30.)).flex_none().rounded(px(15.)).bg(t.accent_soft).flex().items_center().justify_center().child(widgets::icon("user", 15., t.accent)),
                        if name.is_empty() { "New assistant".to_string() } else { name.to_string() },
                        if a.instructions.text.trim().is_empty() { "No instructions yet".to_string() } else { widgets::one_line(&a.instructions.text, 110) },
                        a.temperature.map(|x| widgets::chip(t, format!("temp {}", fmt_f(x)), t.text3)),
                    )
                    .on_click(cx.listener(move |me, _, _, cx| {
                        if let Some(a) = me.assistant_edits.get_mut(i) {
                            a.open = !a.open;
                        }
                        cx.notify();
                    }))
                    .child({
                        // the assistant new chats start with (saved assistants only: a new one needs Save first)
                        let id = a.id.clone().filter(|id| s.assistants.iter().any(|x| &x.id == id));
                        let is_default = id.is_some() && id == s.default_assistant;
                        widgets::icon_button(("as-default", i), "check", if is_default { "Default" } else { "Make default" }, if is_default { Kind::Primary } else { Kind::Ghost }, id.is_some(), t)
                            // (one width for both labels, so every row's chevron and chip line up)
                            .w(px(136.))
                            .tooltip(widgets::tip(vec![if is_default { "New chats start with this assistant. Click to go back to Lumen's own." } else { "Start every new chat with this assistant" }.into()], t.dark))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                cx.stop_propagation();
                                me.settings.default_assistant = if is_default { None } else { id.clone() };
                                me.save_settings(cx);
                            }))
                    })
                    .child(widgets::icon_button(("as-del", i), "trash", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Remove this assistant".into(), "Saved with Save changes".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                        cx.stop_propagation();
                        if i < me.assistant_edits.len() {
                            me.assistant_edits.remove(i);
                            me.settings_dirty = true;
                        }
                        cx.notify();
                    })));
                    let mut row = div().flex().flex_col().rounded(px(12.)).border_1().border_color(if a.open { t.line2 } else { t.line }).child(head);
                    if a.open {
                        row = row.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .px(px(12.))
                                .pb(px(12.))
                                .child(field!("Name", self.boxed(&a.name, ("as-name", i), window)))
                                .child(field!("Instructions", self.boxed(&a.instructions, ("as-ins", i), window)))
                                .child(field!("Temperature", {
                                    let cur = a.temperature.map(fmt_f).unwrap_or_else(|| "chat".into());
                                    let opts = vec![("chat", format!("From Chat ({})", fmt_f(s.temperature))), ("0.2", "Precise 0.2".into()), ("0.4", "Focused 0.4".into()), ("0.7", "Balanced 0.7".into()), ("1", "Creative 1.0".into())];
                                    let (seg, items) = widgets::segmented("as-temp", opts, &cur, t);
                                    div().flex().child(seg.children(items.into_iter().map(|(v, el)| {
                                        el.on_click(cx.listener(move |me, _, _, cx| {
                                            if let Some(a) = me.assistant_edits.get_mut(i) {
                                                a.temperature = v.parse().ok();
                                                me.settings_dirty = true;
                                            }
                                            cx.notify();
                                        }))
                                    })))
                                })),
                        );
                    }
                    card = card.child(row);
                }
                // starter assistants not in the list (new ones arrive with updates, e.g. Secretary)
                let have: Vec<&str> = self.assistant_edits.iter().filter_map(|a| a.id.as_deref()).collect();
                let templates: Vec<Assistant> = crate::state::default_assistants().into_iter().filter(|a| !have.contains(&a.id.as_str())).collect();
                if !templates.is_empty() {
                    card = card.child(div().flex().flex_wrap().items_center().gap(px(6.)).pt(px(4.)).child(div().text_size(px(12.)).text_color(t.text3).mr(px(4.)).child("Add a ready-made one:")).children(templates.into_iter().map(|tpl| {
                        widgets::icon_button(SharedString::from(format!("tpl-{}", tpl.id)), "plus", tpl.name.clone(), Kind::Secondary, true, t)
                            .h(px(28.))
                            .tooltip(widgets::tip(vec![tpl.name.clone(), widgets::one_line(&tpl.instructions, 160)], t.dark))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                for a in me.assistant_edits.iter_mut() {
                                    a.open = false;
                                }
                                me.assistant_edits.push(AssistantEdit::new(cx, Some(&tpl), true));
                                me.settings_dirty = true;
                                cx.notify();
                            }))
                    })));
                }
                vec![card.into_any_element()]
            }
            "images" => {
                let have = crate::imagegen::installed(&self.st);
                let has = |key: &str, id: &str| have[key].as_array().is_some_and(|a| a.iter().any(|x| x == id));
                let current = crate::imagegen::find_model(&s.image_model);
                let enabled: Vec<&str> = crate::imagegen::enabled_loras(&current, &s.image_loras).iter().map(|l| l.id).collect();
                let busy = self.downloads.keys().any(|k| k.starts_with("img:") || k == "image-engine");
                // the model list
                let mut models = widgets::card(t).child(widgets::section_title(t, "image", "Image model", "Ask for a picture in any chat (\"draw…\", \"generate an image of…\"); the chat model writes the prompt"));
                for (i, m) in crate::imagegen::catalog().into_iter().enumerate() {
                    let selected = m.id == current.id;
                    let downloaded = has("models", m.id);
                    let id = m.id.to_string();
                    models = models.child(
                        div()
                            .id(("img-model", i))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .p(px(12.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(if selected { t.brand_a } else { t.line })
                            .when(selected, |d| d.bg(t.surface2))
                            .cursor_pointer()
                            .on_click(cx.listener(move |me, _, _, cx| {
                                if me.settings.image_model != id {
                                    me.settings.image_model = id.clone();
                                    me.settings.image_loras = None;
                                    me.save_settings(cx);
                                }
                            }))
                            .child(div().size(px(16.)).flex_none().rounded_full().border_2().border_color(if selected { t.brand_a } else { t.line2 }).when(selected, |d| d.child(div().m(px(3.)).size(px(6.)).rounded_full().bg(t.brand_a))))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(div().flex().flex_wrap().items_center().gap(px(8.)).child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(m.name)).child(widgets::chip(t, m.tag, t.accent)).child(widgets::chip(t, if downloaded { "Downloaded".to_string() } else { format!("{:.1} GB, downloads on first use", m.size_gb) }, if downloaded { t.good } else { t.text3 })))
                                    .child(div().text_size(px(12.)).text_color(t.text3).child(m.desc)),
                            ),
                    );
                }
                // LoRAs of the chosen model
                let mut loras = widgets::card(t).child(widgets::section_title(t, "layers", format!("LoRAs for {}", current.name), "Small add-ons that change detail or speed; downloaded with the model"));
                for (i, l) in current.loras.iter().enumerate() {
                    let on = enabled.contains(&l.id);
                    let lid = l.id.to_string();
                    let defaults: Vec<String> = enabled.iter().map(|s| s.to_string()).collect();
                    loras = loras.child(
                        widgets::switch_row(("img-lora", i), format!("{} · {}{}", l.name, if l.size_mb >= 1000 { format!("{:.1} GB", l.size_mb as f32 / 1024.) } else { format!("{} MB", l.size_mb) }, if has("loras", l.id) { " · downloaded" } else { "" }), l.note, on, t).on_click(cx.listener(move |me, _, _, cx| {
                            let mut list = me.settings.image_loras.clone().unwrap_or_else(|| defaults.clone());
                            if let Some(p) = list.iter().position(|x| *x == lid) {
                                list.remove(p);
                            } else {
                                list.push(lid.clone());
                            }
                            me.settings.image_loras = Some(list);
                            me.save_settings(cx);
                        })),
                    );
                }
                // quality: a five-stop slider
                let q = s.image_quality.clamp(1, 5);
                let base = crate::imagegen::quality(q);
                let (w, h) = crate::imagegen::dimensions("square", base.base);
                let size_note = if base.hires > 0.0 { format!("{}×{} upscaled to {}×{}", w, h, (w as f32 * base.hires) as u32, (h as f32 * base.hires) as u32) } else { format!("{w}×{h} (portrait/landscape at about the same pixel count)") };
                // five equal columns, each with its dot and name centred; the track joins the dots' centres
                let slider = div().w_full().flex().children((1..=5u8).map(|stop| {
                    let filled = stop <= q;
                    let half = |on: bool, show: bool| div().flex_1().h(px(4.)).when(show, |d| d.bg(if on { t.accent } else { t.line2 }));
                    div()
                        .id(("img-q", stop as usize))
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.settings.image_quality = stop;
                            me.save_settings(cx);
                        }))
                        .child(
                            div()
                                .w_full()
                                .relative()
                                .h(px(16.))
                                .flex()
                                .items_center()
                                .child(half(filled, stop > 1))
                                .child(half(stop < q, stop < 5))
                                .child(div().absolute().size_full().flex().items_center().justify_center().child(div().size(px(if stop == q { 16. } else { 10. })).rounded_full().bg(if filled { t.accent } else { t.line2 }).border_2().border_color(t.surface))),
                        )
                        .child(div().text_size(px(11.5)).text_color(if stop == q { t.text } else { t.text3 }).whitespace_nowrap().child(crate::imagegen::QUALITY_NAMES[stop as usize - 1].split(" (").next().unwrap_or_default()))
                }));
                vec![
                    models.into_any_element(),
                    loras.into_any_element(),
                    widgets::card(t)
                        .child(widgets::section_title(t, "sparkle", "Quality", format!("{} · {}", crate::imagegen::QUALITY_NAMES[q as usize - 1], size_note)))
                        .child(slider)
                        .child(note("Higher quality takes longer: Fast is a few seconds on a modern GPU, Ultra about four times Standard."))
                        .into_any_element(),
                    widgets::card(t)
                        .child(widgets::section_title(t, "folder", "Saving", "Every image stays in its chat; copies go here"))
                        .child(switch!("img-project", image_to_project, "Save in the chat's folder", "When the chat works in a folder (the Folder button under the message box)"))
                        .child(field!(
                            "Folder for other chats",
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).px(px(12.)).py(px(9.)).rounded(px(9.)).bg(t.surface2).text_size(px(12.5)).text_color(t.text2).child(if s.image_dir.is_empty() { "None: only in the chat".to_string() } else { s.image_dir.clone() }))
                                .child(widgets::button("img-dir", "Choose…", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                                    me.run(cx, commands::pick_folder(), |me, dir, cx| {
                                        if let Some(dir) = dir {
                                            me.settings.image_dir = dir;
                                            me.save_settings(cx);
                                        }
                                    });
                                })))
                                .when(!s.image_dir.is_empty(), |d| {
                                    d.child(widgets::icon_button("img-dir-x", "x", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Save no copies".into()], t.dark)).on_click(cx.listener(|me, _, _, cx| {
                                        me.settings.image_dir.clear();
                                        me.save_settings(cx);
                                    })))
                                })
                        ))
                        .child(note("Or say it in the chat: \"draw a fox and save it in D:\\Art\", \"put it on my desktop\"."))
                        .into_any_element(),
                    widgets::card(t)
                        .child(widgets::section_title(t, "shield", "How it works", "Nothing to install or set up"))
                        .child(note("The first picture downloads the image engine (stable-diffusion.cpp, ~30 MB) and the model (~7 GB). If the chat model and the image model don't fit in VRAM together, the chat model steps aside while the picture is made and loads again with your next message."))
                        .child(note("Adult content between adults is allowed. Sexual or nude content involving minors is always refused."))
                        .child(
                            div().flex().gap(px(8.)).child(
                                widgets::icon_button("img-dl", "download", if busy { "Downloading…" } else if has("models", current.id) { "Model downloaded" } else { "Download the model now" }, Kind::Secondary, !busy && !has("models", current.id), t).on_click(cx.listener(|me, _, _, cx| {
                                    let app = me.app.clone();
                                    let (m, l, backend) = {
                                        let s = me.st.settings.read();
                                        let m = crate::imagegen::find_model(&s.image_model);
                                        let l = crate::imagegen::enabled_loras(&m, &s.image_loras);
                                        (m, l, s.backend.clone())
                                    };
                                    let st = me.st.clone();
                                    me.run(
                                        cx,
                                        async move {
                                            let c = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                                            crate::imagegen::ensure_runtime(&app, crate::imagegen::flavor(&backend), c.clone()).await.map_err(|e| e.to_string())?;
                                            crate::imagegen::ensure_file(&app, m.repo, m.file, &crate::imagegen::checkpoint_path(&st, &m), m.name, c.clone()).await.map_err(|e| e.to_string())?;
                                            for x in &l {
                                                crate::imagegen::ensure_file(&app, x.repo, x.file, &crate::imagegen::lora_path(&st, x), x.name, c.clone()).await.map_err(|e| e.to_string())?;
                                            }
                                            Ok::<(), String>(())
                                        },
                                        |me, r, _| match r {
                                            Ok(()) => me.toast("Image model ready", false),
                                            Err(e) => me.toast(e, true),
                                        },
                                    );
                                })),
                            ),
                        )
                        .into_any_element(),
                ]
            }
            "tools" => {
                let live: Vec<Value> = self.mcp["servers"].as_array().or(self.mcp.as_array()).cloned().unwrap_or_default();
                let saved = !mcp::parse_config(&s.mcp_config).unwrap_or_default().is_empty();
                // (the buttons get their own row: in a half-width card they squeezed the title)
                let mut mcp_card = widgets::card(t).child(widgets::section_title(t, "plug", "MCP servers", "Programs or addresses that give the model more tools")).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(widgets::icon_button("mcp-add", "plus", "Add server", Kind::Secondary, true, t).on_click(cx.listener(|me, _, window, cx| {
                            for m in me.mcp_edits.iter_mut() {
                                m.open = false;
                            }
                            let m = McpEdit::new(cx, None, true);
                            window.focus(&m.name.focus);
                            me.mcp_edits.push(m);
                            me.settings_dirty = true;
                            cx.notify();
                        })))
                        .child(widgets::icon_button("mcp-paste", "clip", "Paste config", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Add servers from the clipboard".into(), "Copy an {\"mcpServers\": …} block from a server's README first".into()], t.dark)).on_click(cx.listener(|me, _, _, cx| me.paste_mcp(cx))))
                        .child(widgets::icon_button("mcp-re", "refresh", "", Kind::Ghost, saved, t).tooltip(widgets::tip(vec!["Reconnect".into(), "Start the saved servers again".into()], t.dark)).on_click(cx.listener(|me, _, _, cx| {
                            commands::mcp_reconnect(me.app.clone(), State(&me.st));
                            me.toast("Reconnecting to the MCP servers…", false);
                            cx.notify();
                        }))),
                );
                if self.mcp_edits.is_empty() {
                    mcp_card = mcp_card.child(note("No servers yet. Add one (a program to start, or an http address), or paste a configuration you copied."));
                }
                for (i, m) in self.mcp_edits.iter().enumerate() {
                    let name = m.name.text.trim().to_string();
                    let st = live.iter().find(|x| x["name"].as_str() == Some(name.as_str()));
                    let state = st.and_then(|x| x["state"].as_str()).unwrap_or(if m.disabled { "off" } else { "not started" }).to_string();
                    let tools = st.and_then(|x| x["tools"].as_array()).map(|a| a.len()).unwrap_or(0);
                    let error = st.and_then(|x| x["error"].as_str()).filter(|e| !e.is_empty()).map(str::to_string);
                    let color = match state.as_str() {
                        "ready" | "connected" => t.good,
                        "error" | "failed" => t.bad,
                        "off" => t.text3,
                        _ => t.warn,
                    };
                    let summary = if m.target.text.trim().is_empty() { "No command or address yet".to_string() } else { widgets::one_line(&m.target.text, 90) };
                    let badge = div().flex().gap(px(6.)).when(m.trust, |d| d.child(widgets::chip(t, "trusted", t.warn))).child(widgets::chip(t, if state == "ready" { format!("{tools} tools") } else { state.clone() }, color));
                    let head = widgets::list_row(("mcp-row", i), t, m.open, div().size(px(30.)).flex_none().flex().items_center().justify_center().child(widgets::dot(color, 9.)), if name.is_empty() { "New server".to_string() } else { name.clone() }, summary, Some(badge))
                        .on_click(cx.listener(move |me, _, _, cx| {
                            if let Some(m) = me.mcp_edits.get_mut(i) {
                                m.open = !m.open;
                            }
                            cx.notify();
                        }))
                        .child(widgets::icon_button(("mcp-del", i), "trash", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Remove this server".into(), "Saved with Save changes".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                            cx.stop_propagation();
                            if i < me.mcp_edits.len() {
                                me.mcp_edits.remove(i);
                                me.settings_dirty = true;
                            }
                            cx.notify();
                        })));
                    let mut row = div().flex().flex_col().rounded(px(12.)).border_1().border_color(if m.open { t.line2 } else { t.line }).child(head);
                    if m.open {
                        let url = m.is_url();
                        row = row.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .px(px(12.))
                                .pb(px(12.))
                                .child(field!("Name", self.boxed(&m.name, ("mcp-name", i), window)))
                                .child(field!("Command to start it, or its http(s) address", self.boxed(&m.target, ("mcp-target", i), window)))
                                .child(field!(if url { "Headers (optional)" } else { "Environment variables (optional)" }, self.boxed(&m.env, ("mcp-env", i), window)))
                                .when_some(error, |d, e| d.child(div().text_size(px(12.)).text_color(t.bad).child(e)))
                                .child(widgets::switch_row(("mcp-on", i), "Enabled", "Off: kept here, but not started", !m.disabled, t).on_click(cx.listener(move |me, _, _, cx| {
                                    if let Some(m) = me.mcp_edits.get_mut(i) {
                                        m.disabled = !m.disabled;
                                        me.settings_dirty = true;
                                    }
                                    cx.notify();
                                })))
                                .child(widgets::switch_row(("mcp-trust", i), "Trust its tools", "Its tools run without asking you first", m.trust, t).on_click(cx.listener(move |me, _, _, cx| {
                                    if let Some(m) = me.mcp_edits.get_mut(i) {
                                        m.trust = !m.trust;
                                        me.settings_dirty = true;
                                    }
                                    cx.notify();
                                }))),
                        );
                    }
                    mcp_card = mcp_card.child(row);
                }
                mcp_card = mcp_card.child(note("Each tool call asks you first unless its server is trusted. Changes apply with Save changes."));
                vec![
                    widgets::card(t)
                        .child(widgets::section_title(t, "globe", "Web search", "Used when Web is on in a chat; official search APIs only"))
                        .child(field!("Search with", choice!("provider", search_provider, vec![("duckduckgo", "DuckDuckGo + Wikipedia".to_string()), ("wikipedia", "Wikipedia".into()), ("brave", "Brave".into()), ("tavily", "Tavily".into()), ("searxng", "SearXNG".into())], s.search_provider)))
                        .when(s.search_provider == "brave" || s.search_provider == "tavily", |d| d.child(field!("API key", self.boxed_field("search_key", window))))
                        .when(s.search_provider == "searxng", |d| d.child(field!("SearXNG address", self.boxed_field("searxng_url", window))))
                        .into_any_element(),
                    mcp_card.into_any_element(),
                ]
            }
            "projects" => {
                let mut card = widgets::card(t).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().flex_1().min_w(px(0.)).child(widgets::section_title(t, "folder", "Projects", "Folders the model can work in")))
                        .child(widgets::icon_button("add-project", "plus", "New project", Kind::Secondary, true, t).on_click(cx.listener(|me, _, window, cx| me.show_new_project(false, window, cx)))),
                );
                if self.projects.is_empty() {
                    card = card.child(note("No projects yet. Make one here or in the sidebar, or drop a folder on the window."));
                }
                for (i, p) in self.projects.clone().into_iter().enumerate() {
                    let stats = commands::get_project(self.s(), p.id.clone()).unwrap_or_default();
                    let indexing = stats["indexing"].as_bool().unwrap_or(false);
                    let line = format!(
                        "{} files, {} chunks{}",
                        stats["stats"]["files"].as_i64().unwrap_or(0),
                        stats["stats"]["chunks"].as_i64().unwrap_or(0),
                        if indexing { " · indexing…" } else { "" }
                    );
                    let (pid1, pid2, pid3, folder) = (p.id.clone(), p.id.clone(), p.id.clone(), p.folder.clone());
                    let map = self.project_map.as_ref().filter(|m| m.0 == p.id).map(|m| render_map(&m.1, i, t));
                    let editor = self.project_edits.iter().find(|(id, _)| *id == p.id).map(|(_, e)| self.boxed(e, ("proj-ins", i), window));
                    card = card.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .p(px(12.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(t.line)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(p.name.clone())).child(div().text_size(px(12.)).text_color(t.text2).child(p.folder.clone())).child(div().text_size(px(11.5)).text_color(t.text3).overflow_hidden().whitespace_nowrap().text_ellipsis().child(line)))
                                    .child(widgets::icon_button(("proj-open", i), "folder", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Open the folder".into()], t.dark)).on_click(move |_, _, _| {
                                        let _ = commands::open_path(folder.clone());
                                    }))
                                    .child(widgets::icon_button(("proj-map", i), "layers", "Map", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["What the model knows about this project".into(), "before it opens a file".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                                        if me.project_map.take().is_none_or(|m| m.0 != pid3) {
                                            me.load_map(pid3.clone(), cx);
                                        }
                                        cx.notify();
                                    })))
                                    .child(widgets::icon_button(("proj-reindex", i), "refresh", "", Kind::Ghost, !indexing, t).tooltip(widgets::tip(vec!["Index again".into(), "After big changes made outside Lumen".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                                        commands::reindex_project(me.app.clone(), pid1.clone());
                                        me.toast("Indexing the project again…", false);
                                        cx.notify();
                                    })))
                                    .child(widgets::icon_button(("proj-del", i), "trash", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Remove the project".into(), "Its chats stay; the folder is not touched".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                                        if let Err(e) = commands::delete_project(State(&me.st), pid2.clone()) {
                                            me.toast(e, true);
                                        }
                                        me.refresh_lists();
                                        me.reload_settings_fields(cx);
                                        cx.notify();
                                    }))),
                            )
                            .children(map)
                            .children(editor),
                    );
                }
                vec![
                    widgets::card(t)
                        .child(widgets::section_title(t, "search", "Finding files", "How the model looks through a project"))
                        .child(switch!("semantic", semantic_search, "Semantic search", "Embeddings on the CPU help the model find relevant files (a small extra model)"))
                        .child(switch!("describe", describe_files, "Describe files", "While the model is idle it writes a line about files that don't say what they are, for the project map"))
                        .into_any_element(),
                    card.into_any_element(),
                ]
            }
            "api" => vec![self.render_phone_card(cx).into_any_element(), widgets::card(t)
                .child(widgets::section_title(t, "plug", "Local API", "An OpenAI-compatible endpoint for other programs"))
                .child(switch!("api-on", api_enabled, "Enable the local API", if self.api_line.is_empty() { "Off: other programs can't reach Lumen's model".to_string() } else { self.api_line.clone() }))
                .child(switch!("api-lan", api_lan, "Allow other devices on the network", "Needs an API key; off: only this computer"))
                .child(div().flex().gap(px(12.)).child(div().w(px(140.)).child(field!("Port", self.boxed_field("api_port", window)))).child(div().flex_1().min_w(px(0.)).child(field!("API key", self.boxed_field("api_key", window)))))
                .child(note("Port and key apply with Save changes."))
                .when(s.api_enabled, |d| d.child(self.render_connect(cx)))
                .into_any_element()],
            "system" => vec![
                widgets::card(t)
                    .child(widgets::section_title(t, "folder", "Data", "Chats, models, the engine and settings live next to the program"))
                    .child(div().px(px(12.)).py(px(9.)).rounded(px(9.)).bg(t.surface2).text_size(px(12.5)).text_color(t.text2).font_family(super::theme::MONO).child(self.st.paths.root.display().to_string()))
                    .child(div().flex().child(widgets::icon_button("open-data", "folder", "Open data folder", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, _| {
                        let _ = commands::open_path(me.st.paths.root.to_string_lossy().into_owned());
                    }))))
                    .into_any_element(),
                widgets::card(t)
                    .child(widgets::section_title(t, "refresh", "Updates", "New Lumen and llama.cpp releases"))
                    .child(switch!("updates", check_updates, "Check for updates", "Looks on GitHub every 6 hours; nothing installs without asking (About)"))
                    .into_any_element(),
            ],
            _ => vec![
                widgets::card(t)
                    .child(widgets::section_title(t, "chat", "Replies", "How the model writes"))
                    .child(field!("Temperature (creativity)", choice!("temp", temperature, vec![("0.2", "Precise 0.2".to_string()), ("0.5", "Balanced 0.5".into()), ("0.7", "Default 0.7".into()), ("1", "Creative 1.0".into())], fmt_f(s.temperature))))
                    .child(field!("Top-p", choice!("top-p", top_p, vec![("0.8", "0.8".to_string()), ("0.9", "0.9".into()), ("0.95", "0.95".into()), ("1", "1.0".into())], fmt_f(s.top_p))))
                    .child(switch!("thinking", thinking, "Think by default", "New messages start with Think on (slower, better for hard questions)"))
                    .into_any_element(),
                widgets::card(t)
                    .child(widgets::section_title(t, "compress", "Long chats", "Keeps a long chat inside the context window"))
                    .child(field!("Compress older messages when the context is this full", choice!("compress", compress_at, vec![("0.6", "60%".to_string()), ("0.72", "72%".into()), ("0.85", "85%".into()), ("0.95", "95%".into())], fmt_f(s.compress_at))))
                    .into_any_element(),
                widgets::card(t)
                    .child(widgets::section_title(t, "edit", "Custom instructions", "Added to every chat"))
                    .child(self.boxed_field("custom_instructions", window))
                    .child(note("Applies with Save changes."))
                    .into_any_element(),
            ],
        }
    }

    pub fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let tab = self.settings_tab;
        let body = self.settings_cards(tab, window, cx);
        // cards side by side where they fit: rows fill the page, cards in a row are equally tall
        // (images: the model list on the left, LoRAs and quality stacked beside it, how it works below)
        let spans: &[(u16, u16)] = match tab {
            "chat" | "system" | "tools" => &[(1, 1), (1, 1)],
            "images" => &[(1, 3), (1, 1), (1, 1), (1, 1)],
            _ => &[],
        };
        let stack = spans.is_empty() || widgets::page_width(window, 1100.) - 56. < widgets::GRID_MIN;
        let body = widgets::card_grid(body, 2, spans, stack);
        // the tabs share the bar's whole width, each centred in its part
        let tabs = div().flex().flex_wrap().gap(px(4.)).p(px(4.)).rounded(px(12.)).bg(t.surface2).border_1().border_color(t.line).children(TABS.iter().map(|&(key, ic, name)| {
            let on = key == tab;
            let hover = t.surface3;
            div()
                .id(SharedString::from(format!("stab-{key}")))
                .flex_1()
                .min_w(px(112.))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .gap(px(7.))
                .h(px(32.))
                .px(px(12.))
                .rounded(px(9.))
                .text_size(px(13.))
                .cursor_pointer()
                .when(on, |d| d.bg(t.surface).text_color(t.text).font_weight(FontWeight::MEDIUM))
                .when(!on, move |d| d.text_color(t.text2).hover(move |st| st.bg(hover)))
                .child(widgets::icon(ic, 15., if on { t.accent } else { t.text3 }))
                .child(name)
                .on_click(cx.listener(move |me, _, _, cx| {
                    me.settings_tab = key;
                    me.page_scroll = ScrollHandle::new();
                    cx.notify();
                }))
        }));

        let dirty = self.settings_dirty;
        div().id("settings-page").size_full().overflow_y_scroll().flex().flex_col().items_center().track_scroll(&self.page_scroll).child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .w(px(widgets::page_width(window, 1100.)))
                .flex_none()
                .p(px(28.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(12.))
                        .child(div().flex_1().min_w(px(0.)).child(widgets::page_header(t, "Settings", "Settings", "Switches and choices apply at once; text fields with Save changes.")))
                        .when(dirty, |d| d.child(widgets::chip(t, "Unsaved changes", t.warn)))
                        .child(widgets::button("save-settings", "Save changes", Kind::Primary, dirty, t).on_click(cx.listener(|me, _, _, cx| me.save_fields(cx)))),
                )
                .child(tabs)
                .child(body),
        )
    }

    fn boxed_field(&self, key: &'static str, window: &Window) -> gpui::Stateful<gpui::Div> {
        match self.fields.get(key) {
            Some(e) => self.boxed(e, SharedString::from(format!("f-{key}")), window),
            None => div().id(SharedString::from(format!("f-{key}"))),
        }
    }

    /// An editor in its box: one line, or a multi-line area that grows and then scrolls.
    fn boxed(&self, e: &Editor, id: impl Into<gpui::ElementId>, window: &Window) -> gpui::Stateful<gpui::Div> {
        if e.multiline {
            e.area_box(id, self.theme, window, 84., 260.)
        } else {
            e.field(id, self.theme, window)
        }
    }

    pub fn render_about(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let u = self.updates.clone();
        let update_card = {
            let mut c = widgets::card(t).child(widgets::section_title(t, "refresh", "Updates", if u.checked_at > 0 { "Checked on GitHub".to_string() } else { "Not checked yet".to_string() }));
            if u.self_built {
                c = c.child(div().text_size(px(13.)).text_color(t.text3).child("This copy was built from source, so it doesn't update itself."));
            }
            if let Some(a) = &u.app {
                c = c
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(format!("Lumen {} is available", a.version)))
                    .child({
                        let url = a.url.clone();
                        div().flex().child(widgets::button("whats-new", "What's new (release notes)", Kind::Ghost, true, t).on_click(move |_, _, _| {
                            let _ = commands::open_url(url.clone());
                        }))
                    })
                    .when(!u.self_built, |d| {
                        d.child(div().flex().child(widgets::icon_button("install-update", "download", if u.installing { "Installing…" } else { "Install and restart" }, Kind::Primary, !u.installing, t).on_click(cx.listener(|me, _, _, cx| {
                            let app = me.app.clone();
                            me.run(cx, async move { commands::install_update(app).await }, |me, r, _| {
                                if let Err(e) = r {
                                    me.toast(e, true);
                                }
                            });
                        }))))
                    });
            } else if u.checked_at > 0 {
                c = c.child(div().text_size(px(13.)).text_color(t.good).child("Lumen is up to date."));
            }
            // llama.cpp (the engine) updates on its own, whenever you like
            let runtime = crate::runtime::installed_version(&self.st, &self.settings.backend).unwrap_or_else(|| "not installed yet".into());
            c = c.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .child(div().flex_1().min_w(px(0.)).child(match &u.runtime {
                        Some(r) => format!("llama.cpp {r} is available (installed: {runtime})."),
                        None => format!("llama.cpp {runtime}"),
                    }))
                    .when(u.runtime.is_some(), |d| {
                        d.child(
                            widgets::icon_button("about-rt-update", "download", if self.llama_updating { "Updating…" } else { "Update llama.cpp" }, Kind::Primary, !self.llama_updating, t)
                                .on_click(cx.listener(|me, _, _, cx| me.update_llama(cx))),
                        )
                    }),
            );
            if !u.error.is_empty() {
                c = c.child(div().text_size(px(12.5)).text_color(t.bad).child(u.error.clone()));
            }
            c.child(div().flex().child(widgets::button("check-now", if u.checking { "Checking…" } else { "Check now" }, Kind::Secondary, !u.checking, t).on_click(cx.listener(|me, _, _, cx| {
                let app = me.app.clone();
                me.run(cx, async move { commands::check_updates(app).await }, |me, _, _| me.updates = me.st.updates.read().clone());
            }))))
        };
        let shortcut = |k: &str, what: &str| div().flex().gap(px(12.)).text_size(px(12.5)).child(div().w(px(150.)).text_color(t.text3).child(k.to_string())).child(what.to_string());
        div().id("about-page").size_full().overflow_y_scroll().flex().flex_col().items_center().child(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .w(px(widgets::page_width(window, 820.)))
                .flex_none()
                .p(px(28.))
                .child(
                    widgets::card(t).child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .child(img(widgets::logo()).size(px(72.)).rounded(px(16.)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(div().text_size(px(26.)).font_weight(FontWeight::BOLD).child("Lumen"))
                                    .child(div().text_size(px(13.)).text_color(t.text2).child(format!("Version {} · hassle-free local AI", self.version)))
                                    .child(div().text_size(px(13.)).text_color(t.accent).child("Made by Akulav")),
                            ),
                    ),
                )
                .child(update_card)
                .child(
                    widgets::card(t)
                        .child(widgets::section_title(t, "shield", "Private by design", "Your chats never leave this computer"))
                        .child(div().text_size(px(13.)).text_color(t.text2).child("Models run in llama.cpp on your own GPU or CPU. Lumen only goes online to download models and llama.cpp, to check for updates, and for web search when you turn Web on.")),
                )
                .child(
                    widgets::card(t)
                        .child(widgets::section_title(t, "bolt", "Keyboard", "Shortcuts"))
                        .child(shortcut("Enter", "Send"))
                        .child(shortcut("Shift+Enter", "New line"))
                        .child(shortcut("Esc", "Stop the reply / close a menu"))
                        .child(shortcut("Ctrl+N", "New chat"))
                        .child(shortcut("Ctrl+,", "Settings"))
                        .child(shortcut("Ctrl+A, Ctrl+C/X/V", "Select all, copy, cut, paste in a text box")),
                ),
        )
    }
}

fn fmt_f(x: f32) -> String {
    let s = format!("{x:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// A QR code, dark on white in both themes (scanners expect that).
fn qr_code(text: &str) -> Option<gpui::Div> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M).ok()?;
    let n = code.width();
    let dark: Vec<bool> = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    let cell = (200. / n as f32).floor().max(3.);
    Some(div().flex_none().p(px(cell * 4.)).rounded(px(12.)).bg(gpui::rgb(0xffffff)).child(
        gpui::canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                for (i, _) in dark.iter().enumerate().filter(|(_, d)| **d) {
                    let at = gpui::point(b.origin.x + px((i % n) as f32 * cell), b.origin.y + px((i / n) as f32 * cell));
                    window.paint_quad(gpui::fill(gpui::Bounds::new(at, gpui::size(px(cell), px(cell))), gpui::rgb(0x000000)));
                }
            },
        )
        .size(px(n as f32 * cell)),
    ))
}

impl Lumen {
    pub fn load_map(&mut self, pid: String, cx: &mut Context<Self>) {
        let (app, id) = (self.app.clone(), pid.clone());
        self.run(cx, async move { crate::map::show(app, id).await }, move |me, r, _| match r {
            Ok(v) => me.project_map = Some((pid, v)),
            Err(e) => me.toast(e, true),
        });
    }
}

/// The project map as the model gets it.
fn render_map(v: &serde_json::Value, i: usize, t: super::theme::Theme) -> impl IntoElement {
    let (done, todo) = (v["described"].as_u64().unwrap_or(0), v["todo"].as_u64().unwrap_or(0));
    let mut line = format!("About {} tokens", v["tokens"].as_u64().unwrap_or(0));
    if done > 0 {
        line.push_str(&format!(" · {done} files described by the model"));
    }
    if todo > 0 {
        line.push_str(&format!(" · {todo} to describe when it is idle"));
    }
    let lines: Vec<String> = v["text"].as_str().unwrap_or("").lines().map(str::to_string).collect();
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().text_size(px(11.5)).text_color(t.text3).child(line))
        .child(
            div()
                .id(("proj-map-text", i))
                .max_h(px(320.))
                .overflow_y_scroll()
                .p(px(10.))
                .rounded(px(8.))
                .bg(t.code_bg)
                .font_family(super::theme::MONO)
                .text_size(px(11.5))
                .text_color(t.text2)
                .children(lines.into_iter().map(|l| div().pl(px(if l.starts_with("  ") { 14. } else { 0. })).child(l.trim_start().to_string()))),
        )
}
