//! Settings, one tab per area (TABS), and About & updates. Switches and choices apply at once; text fields apply
//! with "Save changes".

use gpui::{div, img, prelude::*, px, AnyElement, Context, FontWeight, ScrollHandle, SharedString, Window};

use super::app::Lumen;
use super::widgets::{self, Editor, Kind};
use crate::commands;
use crate::host::State;
use crate::state::Assistant;

/// Settings' tabs: (key, icon, name). `Lumen::settings_tab` holds the open one.
pub const TABS: [(&str, &str, &str); 7] = [
    ("chat", "chat", "Chat"),
    ("engine", "server", "Engine"),
    ("assistants", "user", "Assistants"),
    ("tools", "globe", "Web & tools"),
    ("projects", "folder", "Projects"),
    ("api", "plug", "Local API"),
    ("system", "gear", "System"),
];

impl Lumen {
    pub fn reload_settings_fields(&mut self, cx: &mut Context<Self>) {
        let s = self.settings.clone();
        let mut f = |k: &'static str, v: String, hint: &str, multi: bool, secret: bool| {
            let mut e = Editor::new(cx, hint.to_string(), multi);
            e.set(v);
            e.secret = secret;
            (k, e)
        };
        self.fields = [
            f("custom_instructions", s.custom_instructions.clone(), "Always-on guidance for every chat (e.g. \"I use Windows and PowerShell\")", true, false),
            f("search_key", s.search_key.clone(), "API key for Brave or Tavily", false, true),
            f("searxng_url", s.searxng_url.clone(), "https://your-searxng.example", false, false),
            f("mcp_config", s.mcp_config.clone(), "{\"mcpServers\": {\"name\": {\"command\": \"npx\", \"args\": [\"…\"]}}}", true, false),
            f("api_port", s.api_port.to_string(), "8080", false, false),
            f("api_key", s.api_key.clone(), "Optional key (required for LAN access)", false, true),
        ]
        .into_iter()
        .collect();
        self.assistant_edits = s
            .assistants
            .iter()
            .map(|a| {
                let mut n = Editor::new(cx, "Name", false);
                n.set(a.name.clone());
                let mut i = Editor::new(cx, "Instructions: who it is and how it answers", true);
                i.set(a.instructions.clone());
                (n, i)
            })
            .collect();
        self.project_edits = self
            .projects
            .clone()
            .into_iter()
            .map(|p| {
                let mut e = Editor::new(cx, "Instructions for this project (how to build it, conventions…)", true);
                e.set(p.instructions);
                (p.id, e)
            })
            .collect();
        self.settings_dirty = false;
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

    fn save_fields(&mut self, cx: &mut Context<Self>) {
        let get = |me: &Self, k: &str| me.fields.get(k).map(|e| e.text.clone()).unwrap_or_default();
        self.settings.custom_instructions = get(self, "custom_instructions");
        self.settings.search_key = get(self, "search_key").trim().to_string();
        self.settings.searxng_url = get(self, "searxng_url").trim().to_string();
        self.settings.mcp_config = get(self, "mcp_config");
        self.settings.api_key = get(self, "api_key").trim().to_string();
        match get(self, "api_port").trim().parse::<u16>() {
            Ok(p) if p >= 1024 => self.settings.api_port = p,
            _ => self.toast("The API port must be a number from 1024 to 65535.", true),
        }
        if !self.settings.mcp_config.trim().is_empty() && serde_json::from_str::<serde_json::Value>(&self.settings.mcp_config).is_err() {
            self.toast("The MCP configuration is not valid JSON; fix it before saving.", true);
            return;
        }
        let olds = self.settings.assistants.clone();
        self.settings.assistants = self
            .assistant_edits
            .iter()
            .enumerate()
            .filter(|(_, (n, _))| !n.text.trim().is_empty())
            .map(|(i, (n, ins))| Assistant {
                id: olds.get(i).map(|a| a.id.clone()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                name: n.text.trim().to_string(),
                instructions: ins.text.trim().to_string(),
                temperature: olds.get(i).and_then(|a| a.temperature),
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

    pub fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

        let tab = self.settings_tab;
        let body: Vec<AnyElement> = match tab {
            "engine" => vec![
                widgets::card(t)
                    .child(widgets::section_title(t, "power", "Loading", "When the model takes up memory"))
                    .child(switch!("load-at-start", load_model_at_start, "Load the last model when Lumen starts", "Off: it loads with your first message, or from Models"))
                    .child(field!("Unload the model after being idle", choice!("idle", idle_unload_min, vec![("0", "Never".to_string()), ("10", "10 min".into()), ("30", "30 min".into()), ("60", "1 hour".into())], s.idle_unload_min.to_string())))
                    .child(note("An unloaded model comes back by itself with the next message."))
                    .into_any_element(),
                widgets::card(t)
                    .child(widgets::section_title(t, "server", "Engine", "Applies the next time a model loads"))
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
                        .child(widgets::icon_button("add-assistant", "plus", "Add", Kind::Secondary, true, t).on_click(cx.listener(|me, _, window, cx| {
                            let n = Editor::new(cx, "Name", false);
                            let i = Editor::new(cx, "Instructions: who it is and how it answers", true);
                            window.focus(&n.focus);
                            me.assistant_edits.push((n, i));
                            me.settings_dirty = true;
                            cx.notify();
                        }))),
                );
                if self.assistant_edits.is_empty() {
                    card = card.child(note("No assistants yet. Add one to give a chat a role, like a translator or a code reviewer."));
                }
                for (i, (n, ins)) in self.assistant_edits.iter().enumerate() {
                    let name = n.render(("as-name", i), t, window).h(px(34.)).px(px(12.)).flex().items_center().rounded(px(9.)).bg(t.surface2).border_1().border_color(t.line2).font_weight(FontWeight::MEDIUM);
                    let body = ins.render(("as-ins", i), t, window).min_h(px(64.)).p(px(12.)).rounded(px(9.)).bg(t.surface2).border_1().border_color(t.line2);
                    card = card.child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .p(px(12.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(t.line)
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(8.)).child(name).child(body))
                            .child(widgets::icon_button(("as-del", i), "trash", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Remove this assistant".into(), "Saved with Save changes".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                                if i < me.assistant_edits.len() {
                                    me.assistant_edits.remove(i);
                                    me.settings_dirty = true;
                                }
                                cx.notify();
                            }))),
                    );
                }
                vec![card.into_any_element()]
            }
            "tools" => {
                let mcp_rows: Vec<(String, String)> = self.mcp["servers"].as_array().or(self.mcp.as_array()).map(|a| a.iter().map(|s| (s["name"].as_str().unwrap_or("?").to_string(), s["state"].as_str().or(s["status"].as_str()).unwrap_or("").to_string())).collect()).unwrap_or_default();
                let no_servers = mcp_rows.is_empty();
                vec![
                    widgets::card(t)
                        .child(widgets::section_title(t, "globe", "Web search", "Used when Web is on in a chat; official search APIs only"))
                        .child(field!("Search with", choice!("provider", search_provider, vec![("duckduckgo", "DuckDuckGo + Wikipedia".to_string()), ("wikipedia", "Wikipedia".into()), ("brave", "Brave".into()), ("tavily", "Tavily".into()), ("searxng", "SearXNG".into())], s.search_provider)))
                        .when(s.search_provider == "brave" || s.search_provider == "tavily", |d| d.child(field!("API key", self.boxed_field("search_key", window))))
                        .when(s.search_provider == "searxng", |d| d.child(field!("SearXNG address", self.boxed_field("searxng_url", window))))
                        .into_any_element(),
                    widgets::card(t)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(div().flex_1().min_w(px(0.)).child(widgets::section_title(t, "plug", "MCP servers", "Tools from Model Context Protocol servers")))
                                .child(widgets::button("mcp-re", "Reconnect", Kind::Secondary, !no_servers, t).on_click(cx.listener(|me, _, _, cx| {
                                    commands::mcp_reconnect(me.app.clone(), State(&me.st));
                                    cx.notify();
                                }))),
                        )
                        .when(no_servers, |d| d.child(note("No servers yet. Paste an mcpServers configuration below and save.")))
                        .children(mcp_rows.into_iter().map(|(n, s)| div().flex().items_center().gap(px(8.)).text_size(px(12.5)).child(widgets::dot(if s == "ready" || s == "connected" { t.good } else if s.contains("error") || s == "failed" { t.bad } else { t.warn }, 8.)).child(n).child(div().text_color(t.text3).child(s))))
                        .child(field!("Configuration (JSON)", self.boxed_field("mcp_config", window).min_h(px(110.)).font_family(super::theme::MONO)))
                        .child(note("Each tool call asks you first, unless its server has \"trust\": true."))
                        .into_any_element(),
                ]
            }
            "projects" => {
                let mut card = widgets::card(t).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().flex_1().min_w(px(0.)).child(widgets::section_title(t, "folder", "Projects", "Folders the model can work in")))
                        .child(widgets::icon_button("add-project", "plus", "Add", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| me.pick_project(cx)))),
                );
                if self.projects.is_empty() {
                    card = card.child(note("No projects yet. Add a folder here, drop one on the window, or use the folder button in the sidebar."));
                }
                for (i, p) in self.projects.clone().into_iter().enumerate() {
                    let stats = commands::get_project(self.s(), p.id.clone()).unwrap_or_default();
                    let indexing = stats["indexing"].as_bool().unwrap_or(false);
                    let line = format!(
                        "{} · {} files, {} chunks{}",
                        p.folder,
                        stats["stats"]["files"].as_i64().unwrap_or(0),
                        stats["stats"]["chunks"].as_i64().unwrap_or(0),
                        if indexing { " · indexing…" } else { "" }
                    );
                    let (pid1, pid2, folder) = (p.id.clone(), p.id.clone(), p.folder.clone());
                    let editor = self.project_edits.iter().find(|(id, _)| *id == p.id).map(|(_, e)| e.render(("proj-ins", i), t, window).min_h(px(48.)).p(px(12.)).rounded(px(9.)).bg(t.surface2).border_1().border_color(t.line2));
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
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(p.name.clone())).child(div().text_size(px(11.5)).text_color(t.text3).overflow_hidden().whitespace_nowrap().text_ellipsis().child(line)))
                                    .child(widgets::icon_button(("proj-open", i), "folder", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Open the folder".into()], t.dark)).on_click(move |_, _, _| {
                                        let _ = commands::open_path(folder.clone());
                                    }))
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
                            .children(editor),
                    );
                }
                vec![
                    widgets::card(t)
                        .child(widgets::section_title(t, "search", "Finding files", "How the model looks through a project"))
                        .child(switch!("semantic", semantic_search, "Semantic search", "Embeddings on the CPU help the model find relevant files (a small extra model)"))
                        .into_any_element(),
                    card.into_any_element(),
                ]
            }
            "api" => vec![widgets::card(t)
                .child(widgets::section_title(t, "plug", "Local API", "An OpenAI-compatible endpoint for other programs"))
                .child(switch!("api-on", api_enabled, "Enable the local API", self.api_line.clone()))
                .child(switch!("api-lan", api_lan, "Allow other devices on the network", "Needs an API key; off: only this computer"))
                .child(div().flex().gap(px(12.)).child(div().w(px(140.)).child(field!("Port", self.boxed_field("api_port", window)))).child(div().flex_1().min_w(px(0.)).child(field!("API key", self.boxed_field("api_key", window)))))
                .child(note("Port and key apply with Save changes."))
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
                    .child(field!("Reply language", choice!("reply-lang", reply_lang, vec![("auto", "Same as my message".to_string()), ("en", "English".into()), ("ro", "Romanian".into())], s.reply_lang)))
                    .child(field!("Temperature (creativity)", choice!("temp", temperature, vec![("0.2", "Precise 0.2".to_string()), ("0.5", "Balanced 0.5".into()), ("0.7", "Default 0.7".into()), ("1", "Creative 1.0".into())], fmt_f(s.temperature))))
                    .child(field!("Top-p", choice!("top-p", top_p, vec![("0.8", "0.8".to_string()), ("0.9", "0.9".into()), ("0.95", "0.95".into()), ("1", "1.0".into())], fmt_f(s.top_p))))
                    .child(switch!("thinking", thinking, "Think by default", "New messages start with Think on (slower, better for hard questions)"))
                    .into_any_element(),
                widgets::card(t)
                    .child(widgets::section_title(t, "compress", "Long chats", "Keeps a long chat inside the context window"))
                    .child(field!("Compress older messages when the context is this full", choice!("compress", compress_at, vec![("0.6", "60%".to_string()), ("0.75", "75%".into()), ("0.85", "85%".into()), ("0.95", "95%".into())], fmt_f(s.compress_at))))
                    .into_any_element(),
                widgets::card(t)
                    .child(widgets::section_title(t, "edit", "Custom instructions", "Added to every chat"))
                    .child(self.boxed_field("custom_instructions", window).min_h(px(96.)))
                    .child(note("Applies with Save changes."))
                    .into_any_element(),
            ],
        };

        let tabs = div().flex().flex_wrap().gap(px(4.)).p(px(4.)).rounded(px(12.)).bg(t.surface2).border_1().border_color(t.line).children(TABS.iter().map(|&(key, ic, name)| {
            let on = key == tab;
            let hover = t.surface3;
            div()
                .id(SharedString::from(format!("stab-{key}")))
                .flex()
                .items_center()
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
                .w_full()
                .p(px(28.))
                .max_w(px(900.))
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
                .children(body),
        )
    }

    fn boxed_field(&self, key: &'static str, window: &Window) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        match self.fields.get(key) {
            Some(e) => {
                let focused = e.focus.is_focused(window);
                let base = e.render(SharedString::from(format!("f-{key}")), t, window).px(px(12.)).rounded(px(10.)).bg(t.surface).border_1().border_color(if focused { t.brand_a } else { t.line2 });
                if e.multiline {
                    base.py(px(8.))
                } else {
                    base.h(px(36.)).flex().items_center()
                }
            }
            None => div().id(SharedString::from(format!("f-{key}"))),
        }
    }

    pub fn render_about(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            if let Some(r) = &u.runtime {
                c = c.child(div().text_size(px(13.)).child(format!("llama.cpp {r} is available (Models & engine → Update llama.cpp).")));
            }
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
                .w_full()
                .p(px(28.))
                .max_w(px(820.))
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
