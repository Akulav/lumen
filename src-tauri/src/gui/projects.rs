//! Projects in the window: the sidebar's list, the "New project" dialog and the composer's folder menu.

use gpui::{div, prelude::*, px, AnyElement, Context, FontWeight, MouseButton, SharedString, Window};
use serde_json::Value;

use super::app::{Lumen, Page};
use super::widgets::{self, icon, Editor, Kind};
use crate::commands;
use crate::host::State;

/// Projects the sidebar lists before "All projects".
const SHOWN: usize = 6;

/// The "New project" dialog.
pub struct NewProject {
    pub name: Editor,
    /// the folder the project's own folder is made in
    parent: String,
    /// the project goes to the open chat (from its folder menu) instead of a new one
    for_chat: bool,
    error: Option<String>,
}

/// A path that fits: its end says more than its start.
pub fn short_path(path: &str, max: usize) -> String {
    let n = path.chars().count();
    if n <= max {
        return path.to_string();
    }
    format!("…{}", path.chars().skip(n - (max - 1)).collect::<String>())
}

impl Lumen {
    pub fn show_new_project(&mut self, for_chat: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut name = Editor::new(cx, "Project name", false);
        name.max_len = 80;
        window.focus(&name.focus);
        self.folder_menu = false;
        self.new_project = Some(NewProject { name, parent: commands::projects_dir(self.s()), for_chat, error: None });
        cx.notify();
    }

    /// The dialog's Create (also Enter).
    pub fn create_new_project(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.new_project else { return };
        let (parent, for_chat) = (p.parent.clone(), p.for_chat);
        match commands::new_project(self.app.clone(), State(&self.st), parent.clone(), p.name.text.clone()) {
            Ok(v) => {
                self.new_project = None;
                if parent != commands::projects_dir(self.s()) {
                    self.settings.projects_dir = parent;
                    self.save_settings(cx);
                }
                self.project_opened(&v, for_chat, cx);
            }
            Err(e) => {
                if let Some(p) = self.new_project.as_mut() {
                    p.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    /// Asks for an existing folder and works in it: in the open chat, or in a new one.
    pub fn pick_project(&mut self, for_chat: bool, cx: &mut Context<Self>) {
        let app = self.app.clone();
        self.run(cx, async move { commands::pick_folder().await }, move |me, folder, cx| {
            let Some(folder) = folder else { return };
            match commands::open_folder(app.clone(), State(&me.st), folder) {
                Ok(v) => {
                    me.new_project = None;
                    me.project_opened(&v, for_chat, cx);
                }
                Err(e) => me.toast(e, true),
            }
        });
    }

    /// Goes on with a project that was just made or opened (`v` from `commands::open_folder`).
    pub fn project_opened(&mut self, v: &Value, for_chat: bool, cx: &mut Context<Self>) {
        let Some(pid) = v["project"]["id"].as_str().map(str::to_string) else { return };
        self.refresh_lists();
        // (Settings → Projects shows its instructions box too)
        if !self.project_edits.iter().any(|(id, _)| *id == pid) {
            let mut e = super::settings_page::project_editor(cx);
            e.set(v["project"]["instructions"].as_str().unwrap_or(""));
            self.project_edits.push((pid.clone(), e));
        }
        let ok = if for_chat { self.set_folder(Some(pid), cx) } else { self.chat_in(Some(pid), cx) };
        if ok {
            let folder = v["project"]["folder"].as_str().unwrap_or("the folder");
            self.toast(if v["created"] == true { format!("Project ready in {folder}") } else { format!("Working in {folder}") }, false);
        }
    }

    /// A new chat in a project.
    fn chat_in(&mut self, pid: Option<String>, cx: &mut Context<Self>) -> bool {
        match commands::create_chat(self.s(), pid, None) {
            Ok(c) => {
                self.refresh_lists();
                self.open_chat(c["id"].as_str().unwrap_or_default(), cx);
                true
            }
            Err(e) => {
                self.toast(e, true);
                false
            }
        }
    }

    /// The open chat works in this project's folder from its next message (None: in no folder).
    pub fn set_folder(&mut self, pid: Option<String>, cx: &mut Context<Self>) -> bool {
        self.folder_menu = false;
        let Some(id) = self.open.as_ref().map(|o| o.chat.id.clone()) else { return self.chat_in(pid, cx) };
        match commands::set_chat_project(self.s(), id.clone(), pid) {
            Ok(()) => {
                self.refresh_lists();
                self.open_chat(&id, cx);
                true
            }
            Err(e) => {
                self.toast(e, true);
                false
            }
        }
    }

    /// The sidebar's projects: a click opens the project's latest chat, + starts a new one in it.
    pub fn render_projects(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let hover = t.surface3;
        let q = self.search.text.trim().to_lowercase();
        let found: Vec<_> = self.projects.iter().filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q)).cloned().collect();
        let more = found.len().saturating_sub(SHOWN);
        let current = self.open.as_ref().and_then(|o| o.chat.project_id.clone());
        let small = |id: SharedString, name: &'static str, tip: Vec<String>| {
            div().id(id).p(px(5.)).rounded(px(6.)).cursor_pointer().hover(move |s| s.bg(t.line2)).tooltip(widgets::tip(tip, t.dark)).child(icon(name, 13., t.text3))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .pl(px(10.))
                    .pr(px(4.))
                    .pt(px(8.))
                    .pb(px(2.))
                    .child(div().flex_1().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text3).child("PROJECTS"))
                    .child(small("new-project-plus".into(), "plus", vec!["New project".into()]).on_click(cx.listener(|me, _, window, cx| me.show_new_project(false, window, cx)))),
            )
            .children(found.into_iter().take(SHOWN).map(|p| {
                let (id, id2, folder) = (p.id.clone(), p.id.clone(), p.folder.clone());
                let on = current.as_ref() == Some(&p.id);
                div()
                    .id(SharedString::from(format!("proj-{}", p.id)))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .py(px(4.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .tooltip(widgets::tip(vec![p.name.clone(), p.folder.clone()], t.dark))
                    .child(icon("folder", 15., if on { t.accent } else { t.text3 }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().text_size(px(13.)).text_color(if on { t.text } else { t.text2 }).overflow_hidden().whitespace_nowrap().text_ellipsis().child(p.name.clone()))
                            .child(div().text_size(px(11.)).text_color(t.text3).overflow_hidden().whitespace_nowrap().child(short_path(&p.folder, 27))),
                    )
                    .child(small(format!("proj-dir-{}", p.id).into(), "link", vec!["Show the folder".into(), p.folder.clone()]).on_click(cx.listener(move |me, _, _, cx| {
                        cx.stop_propagation();
                        if let Err(e) = commands::open_path(folder.clone()) {
                            me.toast(e, true);
                        }
                        cx.notify();
                    })))
                    .child(small(format!("proj-new-{}", p.id).into(), "plus", vec!["New chat in this project".into()]).on_click(cx.listener(move |me, _, window, cx| {
                        cx.stop_propagation();
                        me.new_chat(Some(id2.clone()), window, cx);
                    })))
                    .on_click(cx.listener(move |me, _, window, cx| {
                        let latest = me.chats.iter().filter(|c| c.project_id.as_ref() == Some(&id)).max_by_key(|c| c.updated).map(|c| c.id.clone());
                        match latest {
                            Some(c) => me.open_chat(&c, cx),
                            None => me.new_chat(Some(id.clone()), window, cx),
                        }
                        window.focus(&me.composer.focus);
                    }))
            }))
            .when(self.projects.is_empty(), |d| {
                d.child(
                    div()
                        .id("new-project-row")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(34.))
                        .px(px(10.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .text_color(t.text2)
                        .hover(move |s| s.bg(hover))
                        .child(icon("folder", 15., t.text3))
                        .child("New project…")
                        .on_click(cx.listener(|me, _, window, cx| me.show_new_project(false, window, cx))),
                )
            })
            .when(more > 0, |d| {
                d.child(
                    div().id("all-projects").px(px(10.)).py(px(5.)).rounded(px(9.)).cursor_pointer().text_size(px(12.)).text_color(t.text3).hover(move |s| s.bg(hover)).child(format!("{more} more in Settings…")).on_click(cx.listener(|me, _, _, cx| {
                        me.page = Page::Settings;
                        me.settings_tab = "projects";
                        cx.notify();
                    })),
                )
            })
    }

    pub fn render_new_project(&self, p: &NewProject, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let name = p.name.text.trim();
        let full = std::path::Path::new(&p.parent).join(if name.is_empty() { "…" } else { name });
        let for_chat = p.for_chat;
        let label = |s: &'static str| div().text_size(px(12.5)).text_color(t.text2).child(s);
        div()
            .id("new-project-modal")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000080))
            .child(
                widgets::card(t)
                    .w(px(520.))
                    .shadow_lg()
                    .child(widgets::section_title(t, "folder", "New project", "A folder whose files the model can read, search and edit"))
                    .child(div().flex().flex_col().gap(px(6.)).child(label("Name")).child(p.name.field("new-project-name", t, window)))
                    .child(
                        div().flex().flex_col().gap(px(6.)).child(label("Saved in")).child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).px(px(12.)).py(px(9.)).rounded(px(9.)).bg(t.surface2).text_size(px(12.5)).text_color(t.text2).child(full.display().to_string()))
                                .child(widgets::button("project-place", "Change…", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                                    me.run(cx, commands::pick_folder(), |me, dir, _| {
                                        if let (Some(dir), Some(p)) = (dir, me.new_project.as_mut()) {
                                            p.parent = dir;
                                            p.error = None;
                                        }
                                    });
                                }))),
                        ),
                    )
                    .when_some(p.error.clone(), |d, e| d.child(div().text_size(px(12.5)).text_color(t.bad).child(e)))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(widgets::icon_button("existing-folder", "folder", "Use an existing folder…", Kind::Ghost, true, t).on_click(cx.listener(move |me, _, _, cx| me.pick_project(for_chat, cx))))
                            .child(div().flex_1())
                            .child(widgets::button("cancel-project", "Cancel", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                                me.new_project = None;
                                cx.notify();
                            })))
                            .child(widgets::button("create-project", "Create", Kind::Primary, !name.is_empty(), t).on_click(cx.listener(|me, _, _, cx| me.create_new_project(cx)))),
                    ),
            )
    }

    /// The composer's folder button: which folder the chat works in, and a menu to change it.
    pub fn render_folder_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let current = self.open.as_ref().and_then(|o| o.chat.project_id.as_ref()).and_then(|id| self.projects.iter().find(|p| &p.id == id)).cloned();
        let tip = match &current {
            Some(p) => vec!["This chat works in".to_string(), p.folder.clone()],
            None => vec!["Give this chat a folder".to_string(), "The model can read and edit its files, and saves images there".into()],
        };
        let label = current.as_ref().map_or("Folder".to_string(), |p| widgets::one_line(&p.name, 24));
        div()
            .relative()
            .child(
                widgets::toggle_pill("folder-btn", "folder", label, current.is_some(), t)
                    .when(!self.folder_menu, |d| d.tooltip(widgets::tip(tip, t.dark)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.folder_menu = !me.folder_menu;
                        cx.notify();
                    })),
            )
            .when(self.folder_menu, |d| d.child(gpui::deferred(self.render_folder_menu(current.map(|p| (p.id, p.folder)), cx)).with_priority(1)))
    }

    fn render_folder_menu(&self, current: Option<(String, String)>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let hover = t.surface3;
        let row = |id: SharedString, name: &'static str, label: String| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(7.))
                .cursor_pointer()
                .text_size(px(13.))
                .hover(move |s| s.bg(hover))
                .child(icon(name, 14., t.text3))
                .child(div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(label))
        };
        let line = || div().h(px(1.)).flex_none().my(px(4.)).bg(t.line);
        let mut m = div()
            .id("folder-menu")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .absolute()
            .bottom(px(34.))
            .left_0()
            .w(px(320.))
            .max_h(px(380.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(4.))
            .rounded(px(10.))
            .bg(t.surface2)
            .border_1()
            .border_color(t.line2)
            .shadow_lg()
            .child(row("fm-pick".into(), "folder", "Choose a folder…".into()).on_click(cx.listener(|me, _, _, cx| {
                me.folder_menu = false;
                me.pick_project(true, cx);
                cx.notify();
            })))
            .child(row("fm-new".into(), "plus", "New project…".into()).on_click(cx.listener(|me, _, window, cx| me.show_new_project(true, window, cx))));
        if let Some((_, folder)) = &current {
            let folder = folder.clone();
            m = m
                .child(row("fm-open".into(), "link", "Show the folder".into()).on_click(cx.listener(move |me, _, _, cx| {
                    me.folder_menu = false;
                    if let Err(e) = commands::open_path(folder.clone()) {
                        me.toast(e, true);
                    }
                    cx.notify();
                })))
                .child(row("fm-none".into(), "x", "Stop working in this folder".into()).on_click(cx.listener(|me, _, _, cx| {
                    me.set_folder(None, cx);
                    cx.notify();
                })));
        }
        if !self.projects.is_empty() {
            m = m.child(line());
        }
        for p in self.projects.iter().cloned() {
            let on = current.as_ref().is_some_and(|(id, _)| *id == p.id);
            let id = p.id.clone();
            m = m.child(
                row(format!("fm-{}", p.id).into(), "folder", p.name.clone())
                    .tooltip(widgets::tip(vec![p.folder.clone()], t.dark))
                    .when(on, |d| d.bg(t.accent_soft).child(icon("check", 14., t.accent)))
                    .on_click(cx.listener(move |me, _, _, cx| {
                        me.set_folder(Some(id.clone()), cx);
                        cx.notify();
                    })),
            );
        }
        m.into_any_element()
    }
}
