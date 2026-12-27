//! The chat: header (title, assistant, context meter, actions), the conversation (markdown replies, reasoning,
//! tool steps, research and compression events, the live reply), the tool-confirmation bar and the composer.

use std::sync::Arc;
use std::time::Instant;

use gpui::{div, prelude::*, px, AnyElement, ClipboardItem, Context, FontWeight, InteractiveText, SharedString, Window};
use serde_json::Value;

use super::app::{ease_out, Live, Lumen, Page};
use super::fit;
use super::markdown::{Block, Inline, Span};
use super::select::{Gap, Selection};
use super::theme::{Theme, MONO};
use super::widgets::{self, icon, Kind};
use crate::commands;
use crate::db::Message;
use crate::host::State;

const READ_WIDTH: f32 = 860.;

/// One step of the work between a question and its answer.
enum Step<'a> {
    Think { id: &'a str, text: &'a str, secs: Option<u64> },
    Tool(&'a Message),
    Compress(&'a Message),
}

impl Lumen {
    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.text.trim().to_string();
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        if self.open.is_none() {
            self.new_chat(None, window, cx);
        }
        let Some(o) = self.open.as_ref() else { return };
        // (while it answers, the message is queued: the model reads it at its next step)
        if o.busy && self.research {
            self.toast("Deep research starts with a new message: wait for the reply (or stop it) first.", true);
            return;
        }
        if self.info.state != "ready" && self.info.state != "starting" && self.info.model.is_none() && self.st.settings.read().last_model.is_none() {
            self.toast("Load a model first (Models).", true);
            return;
        }
        let chat_id = o.chat.id.clone();
        self.composer.take();
        let attachments = std::mem::take(&mut self.attachments);
        commands::send_message(self.app.clone(), chat_id, text, self.think, self.web, self.research, Some(attachments), true);
        self.research = false;
        self.stick_bottom = true;
        self.chat_scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn finish_edit(&mut self, cx: &mut Context<Self>) {
        let (Some((mid, e)), Some(o)) = (self.editing.as_ref(), self.open.as_ref()) else { return };
        let text = e.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        if let Err(err) = commands::edit_and_resend(self.app.clone(), State(&self.st), o.chat.id.clone(), mid.clone(), text, self.think, self.web) {
            // (the box stays open: what was written must not be lost)
            self.toast(err, true);
        } else if let Some(id) = self.open.as_ref().map(|o| o.chat.id.clone()) {
            self.open_chat(&id, cx);
        }
    }

    pub fn render_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let header = self.render_chat_header(window, cx);
        let body = match &self.open {
            Some(o) if !o.messages.is_empty() || self.live.is_some() => self.render_thread(window, cx).into_any_element(),
            _ => self.render_welcome(cx).into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            // (a flex column, so the thread gets this area's real height: a 100% height inside a plain flex
            // item resolved to "auto", the thread grew to its whole content and its end hid under the composer)
            .child(div().relative().flex_1().min_h(px(0.)).overflow_hidden().flex().flex_col().child(body).when(self.away_from_end(), |d| {
                d.child(
                    div().absolute().bottom(px(10.)).left_0().right_0().flex().justify_center().child(
                        div()
                            .id("to-end")
                            .occlude()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(16.))
                            .bg(t.surface)
                            .border_1()
                            .border_color(t.line2)
                            .shadow_md()
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .text_color(t.text2)
                            .hover(move |s| s.bg(t.surface2))
                            .child("Jump to the latest  ↓")
                            .on_click(cx.listener(|me, _, _, cx| {
                                me.stick_bottom = true;
                                me.follow = 2;
                                cx.notify();
                            })),
                    ),
                )
            }))
            .when_some(self.confirm.clone(), |d, c| d.child(self.render_confirm(c, cx)))
            .child(self.render_composer(window, cx))
    }

    fn render_chat_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let Some(o) = &self.open else {
            return div().h(px(56.)).border_b_1().border_color(t.line);
        };
        // (worked out on every draw: a model loaded with another context size changes it for every chat)
        let known = crate::chat::known_budget(&self.st, &o.chat);
        let budget = known.max(1);
        let used = o.chat.ctx_used;
        let limit = o.chat.ctx_limit;
        let frac = used as f32 / budget as f32;
        let assistants = self.settings.assistants.clone();
        let current = o.chat.assistant_id.as_ref().and_then(|id| assistants.iter().find(|a| &a.id == id)).map(|a| a.name.clone()).unwrap_or("Default assistant".into());
        let project = o.chat.project_id.as_ref().and_then(|p| self.projects.iter().find(|x| &x.id == p)).cloned();
        let chat_id = o.chat.id.clone();
        let pinned = o.chat.pinned;
        let wide = window.viewport_size().width > px(1450.);
        let title: AnyElement = match &self.renaming {
            Some(r) => r.field("rename", t, window).w(px(360.)).into_any_element(),
            None => div()
                .id("chat-title")
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .cursor_pointer()
                .tooltip(widgets::tip(vec!["Click to rename".into()], t.dark))
                .child(o.chat.title.clone())
                .on_click(cx.listener(|me, _, window, cx| {
                    if let Some(o) = &me.open {
                        let mut e = widgets::Editor::with_text(cx, o.chat.title.clone(), "Chat name");
                        e.max_len = 120;
                        window.focus(&e.focus);
                        me.renaming = Some(e);
                        cx.notify();
                    }
                }))
                .into_any_element(),
        };
        let menu = self.assistant_menu.then(|| {
            let mut m = div()
                .id("assistant-menu")
                .occlude()
                // (a click inside must not reach the window's "close the menu" handler first)
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .absolute()
                .top(px(40.))
                .right_0()
                .w(px(300.))
                .max_h(px(420.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p(px(4.))
                .rounded(px(10.))
                .bg(t.surface2)
                .border_1()
                .border_color(t.line2)
                .shadow_lg();
            let mut items: Vec<(Option<String>, String, String)> = vec![(None, "Default assistant".into(), "Lumen's own instructions".into())];
            items.extend(assistants.iter().map(|a| (Some(a.id.clone()), a.name.clone(), widgets::one_line(&a.instructions, 70))));
            let chosen = o.chat.assistant_id.clone().filter(|id| assistants.iter().any(|a| &a.id == id));
            for (i, (id, name, note)) in items.into_iter().enumerate() {
                let hover = t.surface3;
                let cid = chat_id.clone();
                let on = id == chosen;
                m = m.child(
                    div()
                        .id(("assistant", i))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(7.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(t.accent_soft))
                        .hover(move |s| s.bg(hover))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(div().text_size(px(13.)).when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(name))
                                .child(div().text_size(px(11.5)).text_color(t.text3).overflow_hidden().whitespace_nowrap().text_ellipsis().child(note)),
                        )
                        .when(on, |d| d.child(icon("check", 14., t.accent)))
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.assistant_menu = false;
                            match commands::set_chat_assistant(State(&me.st), cid.clone(), id.clone()) {
                                Ok(()) => {
                                    if let Some(o) = me.open.as_mut() {
                                        o.chat.assistant_id = id.clone();
                                    }
                                }
                                Err(e) => me.toast(e, true),
                            }
                            cx.notify();
                        })),
                );
            }
            let hover = t.surface3;
            m = m.child(div().h(px(1.)).my(px(4.)).bg(t.line)).child(
                div()
                    .id("manage-assistants")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(t.text2)
                    .hover(move |s| s.bg(hover))
                    .child(icon("gear", 14., t.text3))
                    .child("Manage assistants…")
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.assistant_menu = false;
                        me.page = Page::Settings;
                        me.settings_tab = "assistants";
                        cx.notify();
                    })),
            );
            // drawn after everything else, so the thread below doesn't paint over it
            gpui::deferred(m).with_priority(1)
        });
        let meter_color = if frac > 0.85 { t.bad } else if frac > 0.65 { t.warn } else { t.accent };
        div()
            .h(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(20.))
            .border_b_1()
            .border_color(t.line)
            .child(div().flex_1().min_w(px(0.)).flex().items_center().gap(px(10.)).child(title).when_some(project, |d, p| {
                let folder = p.folder.clone();
                d.child(
                    div()
                        .id("project-chip")
                        .cursor_pointer()
                        .tooltip(widgets::tip(vec![p.folder.clone(), "Open the folder".into()], t.dark))
                        .on_click(move |_, _, _| {
                            let _ = commands::open_path(folder.clone());
                        })
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_w(px(0.))
                        .child(widgets::chip(t, format!("📁 {}", p.name), t.accent).flex_none())
                        // (the title needs the room more; the tooltip has the whole path)
                        .when(wide, |d| d.child(div().flex_none().text_size(px(11.5)).text_color(t.text3).whitespace_nowrap().child(super::projects::short_path(&p.folder, 32)))),
                )
                .child(
                    div()
                        .id("detach-project")
                        .p(px(4.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.7))
                        .tooltip(widgets::tip(vec!["Stop working in this folder".into(), "The chat keeps its messages".into()], t.dark))
                        .child(icon("x", 12., t.text3))
                        .on_click(cx.listener(|me, _, _, cx| {
                            me.set_folder(None, cx);
                        })),
                )
            }))
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .id("assistant-btn")
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(30.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.line2)
                            .text_size(px(12.5))
                            .text_color(t.text2)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.85))
                            .child(icon("user", 14., t.text3))
                            .child(div().max_w(px(160.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(current))
                            .child(icon("chevron", 12., t.text3))
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|me, _, _, cx| {
                                me.assistant_menu = !me.assistant_menu;
                                cx.notify();
                            })),
                    )
                    .children(menu),
            )
            .child(
                div()
                    .id("ctx-meter")
                    .w(px(196.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .cursor_pointer()
                    .tooltip(widgets::tip(
                        vec![
                            "Context used".into(),
                            format!("{} of {} tokens. Older messages are compressed automatically near the limit.", widgets::fmt_ctx(used), widgets::fmt_ctx(budget)),
                            format!("This chat's limit: {}. Click to change (Auto → 8k → 16k → 32k → 64k → 128k).", if limit == 0 { "Auto (the model's window)".to_string() } else { widgets::fmt_ctx(limit) }),
                            "A limit above the model's window loads the model again with that size at the next message.".into(),
                        ],
                        t.dark,
                    ))
                    .on_click(cx.listener(move |me, _, _, cx| {
                        let next = match limit {
                            0 => 8192,
                            8192 => 16384,
                            16384 => 32768,
                            32768 => 65536,
                            65536 => 131072,
                            _ => 0,
                        };
                        let Some(id) = me.open.as_ref().map(|o| o.chat.id.clone()) else { return };
                        match commands::set_chat_limit(State(&me.st), id, next) {
                            // (the meter shows the new size at once; the next message loads the model with it if needed)
                            Ok(_) => {
                                if let Some(o) = me.open.as_mut() {
                                    o.chat.ctx_limit = next;
                                }
                            }
                            Err(e) => me.toast(e, true),
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .text_size(px(11.))
                            .text_color(t.text3)
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(4.))
                                    .child("Context")
                                    // the chat's limit, always visible: Auto (the model's window) or a fixed cap
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .rounded(px(4.))
                                            .bg(if limit == 0 { t.accent_soft } else { t.surface3 })
                                            .text_color(if limit == 0 { t.accent } else { t.text2 })
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(if limit == 0 { "AUTO".to_string() } else { format!("{} MAX", widgets::fmt_ctx(limit)) }),
                                    ),
                            )
                            // (before any model was loaded the window's size isn't known yet)
                            .child(div().flex_none().child(if known == 0 { "no model yet".to_string() } else { format!("{} / {}", widgets::fmt_ctx(used), widgets::fmt_ctx(budget)) })),
                    )
                    .child(widgets::bar(t, frac, meter_color)),
            )
            .child(
                widgets::icon_button("pin", "pin", "", if pinned { Kind::Secondary } else { Kind::Ghost }, true, t)
                    .tooltip(widgets::tip(vec![if pinned { "Unpin" } else { "Pin to the top" }.into()], t.dark))
                    .on_click(cx.listener(move |me, _, _, cx| {
                        if let Some(o) = me.open.as_mut() {
                            o.chat.pinned = !pinned;
                            let _ = commands::pin_chat(State(&me.st), o.chat.id.clone(), !pinned);
                        }
                        me.refresh_lists();
                        cx.notify();
                    })),
            )
            .child(
                widgets::icon_button("compress", "compress", "", Kind::Ghost, true, t)
                    .tooltip(widgets::tip(vec!["Compress".into(), "Summarise older messages to free context".into()], t.dark))
                    .on_click(cx.listener(|me, _, _, cx| {
                        if let Some(o) = &me.open {
                            commands::compress_chat(me.app.clone(), o.chat.id.clone());
                        }
                        cx.notify();
                    })),
            )
            .child(
                widgets::icon_button("export", "download", "", Kind::Ghost, true, t)
                    .tooltip(widgets::tip(vec!["Export as Markdown".into()], t.dark))
                    .on_click(cx.listener(|me, _, _, cx| {
                        let Some(id) = me.open.as_ref().map(|o| o.chat.id.clone()) else { return };
                        let app = me.app.clone();
                        me.run(cx, async move { commands::export_chat(app, id).await }, |me, r, _| match r {
                            Ok(Some(p)) => me.toast(format!("Saved {p}"), false),
                            Ok(None) => {}
                            Err(e) => me.toast(e, true),
                        });
                    })),
            )
            .child(
                widgets::icon_button("del-chat", "trash", "", Kind::Ghost, true, t)
                    .tooltip(widgets::tip(vec!["Delete chat".into()], t.dark))
                    .on_click(cx.listener(move |me, _, _, cx| {
                        me.confirm_delete = Some(("chat".into(), chat_id.clone()));
                        cx.notify();
                    })),
            )
    }

    fn render_welcome(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let backend = self.settings.backend.clone();
        let catalog = crate::models::catalog();
        let rec = fit::recommend(&catalog, &self.info, &backend).cloned();
        let have_models = !self.local.is_empty();
        let mut col = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .px(px(32.))
            .child(gpui::img(widgets::logo()).size(px(64.)).rounded(px(14.)))
            .child(div().text_size(px(28.)).font_weight(FontWeight::BOLD).child("What can I help with?"))
            .child(div().text_size(px(13.5)).text_color(t.text3).child("Everything runs on this computer. Nothing you type leaves it. · Made by Akulav"))
            .child(div().text_size(px(12.5)).text_color(t.text2).child(fit::hardware_line(&self.info, &backend)));
        if !have_models {
            if let Some(r) = rec {
                let (repo, file) = (r.repo.to_string(), r.file.to_string());
                let downloading = self.downloads.values().any(|d| d.label == r.file);
                col = col.child(
                    widgets::card(t)
                        .w(px(520.))
                        .mt(px(10.))
                        .child(widgets::section_title(t, "sparkle", format!("Recommended for this PC: {}", r.name), format!("{:.1} GB · {}", r.size_gb, r.tag)))
                        .child(div().text_size(px(13.)).text_color(t.text2).child(r.desc_en))
                        .child(
                            div().flex().gap(px(8.)).child(
                                widgets::icon_button("dl-rec", "download", if downloading { "Downloading…" } else { "Download and load it" }, Kind::Primary, !downloading, t).on_click(cx.listener(
                                    move |me, _, _, cx| {
                                        me.start_download(repo.clone(), file.clone(), cx);
                                    },
                                )),
                            )
                            .child(widgets::button("more-models", "Other models", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                                me.page = Page::Models;
                                cx.notify();
                            }))),
                        ),
                );
            }
        } else {
            let tips = [("brain", "Think", "Reason step by step before answering"), ("globe", "Web", "Search the web and cite sources"), ("telescope", "Research", "Several rounds of searching into a report"), ("folder", "Projects", "Open a folder: the model reads and edits its files")];
            col = col.child(div().flex().flex_wrap().justify_center().gap(px(10.)).mt(px(8.)).max_w(px(720.)).children(tips.into_iter().map(|(i, title, body)| {
                widgets::card(t).w(px(165.)).gap(px(6.)).p(px(14.)).child(icon(i, 18., t.accent)).child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(div().text_size(px(12.)).text_color(t.text3).child(body))
            })));
        }
        col
    }

    /// Scrolled up by more than a little.
    fn away_from_end(&self) -> bool {
        !self.stick_bottom && self.away_by(160.) && self.open.is_some()
    }

    fn away_by(&self, pixels: f32) -> bool {
        f32::from(self.chat_scroll.max_offset().height) + f32::from(self.chat_scroll.offset().y) > pixels
    }

    /// Follows a growing reply by gliding to its end (jumping there with every line made the text hard to read).
    fn follow_end(&mut self, window: &mut Window) {
        let dt = self.follow_at.elapsed().as_secs_f32().min(0.05);
        self.follow_at = Instant::now();
        // (selecting text: the page must hold still)
        if self.sel.dragging() {
            self.stick_bottom = self.stick_bottom && !self.away_by(60.);
            return;
        }
        if !self.stick_bottom {
            return;
        }
        let max = f32::from(self.chat_scroll.max_offset().height);
        let at = -f32::from(self.chat_scroll.offset().y);
        let gap = max - at;
        if gap > f32::from(self.chat_scroll.bounds().size.height) * 1.5 {
            self.chat_scroll.scroll_to_bottom(); // (too far to glide: another chat, a long message)
        } else if gap > 0.5 {
            let step = (gap * (1.0 - (-dt * 12.0).exp())).max(0.6).min(gap);
            self.chat_scroll.set_offset(gpui::point(px(0.), px(-(at + step))));
            self.follow = 2;
        }
        if self.follow > 0 {
            self.follow -= 1;
            window.request_animation_frame();
        }
    }

    /// A message that just arrived fades in and rises a little.
    fn appear(&self, id: &str, el: AnyElement, window: &Window) -> AnyElement {
        let p = self.fresh.get(id).map(|at| ease_out(at.elapsed().as_secs_f32() / 0.25)).unwrap_or(1.0);
        if p >= 1.0 {
            return el;
        }
        window.request_animation_frame();
        div().w_full().relative().top(px((1.0 - p) * 10.)).opacity(p).child(el).into_any_element()
    }

    fn render_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_end(window);
        self.sel.begin();
        // (taken out for the time of drawing, not copied: tool results can be megabytes, and this runs every frame)
        let Some(messages) = self.open.as_mut().map(|o| std::mem::take(&mut o.messages)) else { return div().id("thread") };
        let busy = self.open.as_ref().is_some_and(|o| o.busy);
        let items = self.thread_items(&messages, busy, window, cx);
        if let Some(o) = self.open.as_mut() {
            o.messages = messages;
        }
        let scroll = self.chat_scroll.clone();
        let mark = gpui::Rgba { a: 0.32, ..self.theme.accent };
        let overlay = self.sel.overlay(self.chat_scroll.clone(), mark);
        let col_w = reading_width(window);
        div()
            .id("thread")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.chat_scroll)
            .on_scroll_wheel(cx.listener(move |me, ev: &gpui::ScrollWheelEvent, _, cx| {
                // following the reply until you scroll up; back at the bottom, it follows again
                let up = f32::from(ev.delta.pixel_delta(px(20.)).y) > 0.0;
                me.stick_bottom = !up && -scroll.offset().y >= scroll.max_offset().height - px(60.);
                cx.notify();
            }))
            // an exact width, not w_full + max_w: with max_w Taffy measured the text against the wider thread first
            // and kept that shorter height, so the end of long chats could not be scrolled into view
            .child(div().relative().w_full().flex().flex_col().items_center().py(px(20.)).px(px(24.)).child(div().w(px(col_w)).flex_none().flex().flex_col().gap(px(18.)).children(items)).child(overlay))
    }

    /// The conversation as elements. Everything between a question and its answer (thinking, tool steps) is one
    /// quiet line that opens on a click; before, each step added its own block and the page raced along.
    fn thread_items(&mut self, messages: &[Message], busy: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let last_user = messages.iter().rposition(|m| m.role == "user");
        let last_assistant = messages.iter().rposition(|m| m.role == "assistant");
        let last_event = messages.iter().rposition(|m| m.role == "event");
        let live = self.live.clone();
        let mut items: Vec<AnyElement> = Vec::new();
        let mut steps: Vec<Step> = Vec::new();
        let mut turn = "start".to_string();
        let mut n = 0;
        macro_rules! flush {
            ($live:expr) => {
                let running: Option<&Live> = $live;
                if !steps.is_empty() || running.is_some() {
                    n += 1;
                    items.push(self.render_activity(&format!("{turn}-{n}"), &std::mem::take(&mut steps), running, cx));
                }
            };
        }
        for (i, m) in messages.iter().enumerate() {
            match m.role.as_str() {
                "user" => {
                    flush!(None);
                    turn = m.id.clone();
                    n = 0;
                    let el = self.render_user(m, Some(i) == last_user && !busy, window, cx).into_any_element();
                    items.push(self.appear(&m.id, el, window));
                }
                "assistant" => {
                    if !m.reasoning.trim().is_empty() {
                        steps.push(Step::Think { id: &m.id, text: &m.reasoning, secs: m.meta["think_s"].as_u64() });
                    }
                    let last = Some(i) == last_assistant && !busy;
                    let calls = m.meta["tool_calls"].as_array().is_some_and(|a| !a.is_empty());
                    if !m.content.trim().is_empty() || (last && !calls) {
                        flush!(None);
                        items.push(self.render_assistant(m, last, calls, cx).into_any_element());
                    }
                }
                // a generated image stands on its own, full size
                "tool" if is_image_msg(m) => {
                    flush!(None);
                    let el = self.render_image(m, cx).into_any_element();
                    items.push(self.appear(&m.id, el, window));
                }
                "tool" => steps.push(Step::Tool(m)),
                "event" if m.meta["kind"] == "compress" && !steps.is_empty() => steps.push(Step::Compress(m)),
                "event" => {
                    flush!(None);
                    let retry = Some(i) == last_event && last_user.is_some_and(|u| u < i) && i + 1 == messages.len() && !busy;
                    let el = self.render_event(m, retry, cx).into_any_element();
                    items.push(self.appear(&m.id, el, window));
                }
                _ => {}
            }
        }
        let l = live.unwrap_or_default();
        if busy {
            let painting = l.tool.as_ref().is_some_and(|t| t["name"] == "generate_image");
            if !l.content.trim().is_empty() || painting {
                if !l.reasoning.trim().is_empty() {
                    steps.push(Step::Think { id: "live", text: &l.reasoning, secs: None });
                }
                flush!(None);
                items.push(self.render_live(&l).into_any_element());
                if l.tool.is_some() && !painting {
                    flush!(Some(&l));
                }
            } else {
                flush!(Some(&l));
            }
        } else {
            flush!(None);
        }
        // messages sent while it works, until the model takes them
        let queued = self.open.as_ref().map(|o| o.queued.clone()).unwrap_or_default();
        if !queued.is_empty() {
            let t = self.theme;
            items.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(6.))
                    .children(queued.into_iter().map(|q| div().max_w(px(reading_width(window) * 0.8)).px(px(16.)).py(px(10.)).rounded(px(16.)).bg(t.user_bubble).opacity(0.6).text_size(px(14.5)).line_height(px(22.)).child(q)))
                    .child(div().flex().items_center().gap(px(6.)).text_size(px(11.5)).text_color(t.text3).child(icon("clock", 12., t.text3)).child("Queued: the model reads it at its next step"))
                    .into_any_element(),
            );
        }
        items
    }

    fn render_user(&mut self, m: &Message, last: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let editing = self.editing.as_ref().filter(|(id, _)| *id == m.id).map(|(_, e)| e.render("edit-box", t, window));
        let images: Vec<String> = m.meta["images"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().or(x["name"].as_str()).map(str::to_string)).collect()).unwrap_or_default();
        let files: Vec<String> = m.meta["attached"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str().map(str::to_string)).collect()).unwrap_or_default();
        let content = m.content.clone();
        let mid = m.id.clone();
        let mid2 = m.id.clone();
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(6.))
            .group("user")
            .when(m.compressed, |d| d.opacity(0.55))
            .when(!images.is_empty() || !files.is_empty(), |d| {
                d.child(div().flex().flex_wrap().justify_end().gap(px(6.)).children(images.iter().map(|n| widgets::chip(t, format!("🖼 {}", short(n)), t.accent))).children(files.iter().map(|n| widgets::chip(t, format!("📄 {n}"), t.text2))))
            })
            .child(match editing {
                Some(ed) => div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(12.))
                    .rounded(px(14.))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.brand_a)
                    .child(ed.min_h(px(60.)).max_h(px(320.)).line_height(px(22.)))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(widgets::button("edit-cancel", "Cancel", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                                me.editing = None;
                                cx.notify();
                            })))
                            .child(widgets::button("edit-send", "Send again", Kind::Primary, true, t).on_click(cx.listener(|me, _, _, cx| me.finish_edit(cx)))),
                    )
                    .into_any_element(),
                None => div()
                    .max_w(px(reading_width(window) * 0.8))
                    .px(px(16.))
                    .py(px(10.))
                    .rounded(px(16.))
                    .bg(t.user_bubble)
                    .text_size(px(14.5))
                    .line_height(px(22.))
                    .cursor_text()
                    .child(self.sel.styled(format!("u-{}", m.id), content.clone(), Gap::Paragraph, "", Vec::new()))
                    .into_any_element(),
            })
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .invisible()
                    .group_hover("user", |s| s.visible())
                    .child(copy_action("copy-u", &m.id, "Copy", content, t))
                    .when(last, |d| {
                        d.child(small_action("edit-u", &mid, "edit", "Edit and send again", t).on_click(cx.listener(move |me, _, window, cx| {
                            let text = me.open.as_ref().and_then(|o| o.messages.iter().find(|x| x.id == mid2)).map(|x| x.content.clone()).unwrap_or_default();
                            let mut e = widgets::Editor::new(cx, "Message", true);
                            e.set(text);
                            window.focus(&e.focus);
                            me.editing = Some((mid2.clone(), e));
                            cx.notify();
                        })))
                    })
                    .child(small_action("del-u", &mid, "trash", "Delete this question and its answer", t).on_click(cx.listener({
                        let mid = mid.clone();
                        move |me, _, _, cx| {
                            let Some(cid) = me.open.as_ref().map(|o| o.chat.id.clone()) else { return };
                            match commands::delete_exchange(State(&me.st), cid.clone(), mid.clone()) {
                                Ok(_) => me.open_chat(&cid, cx),
                                Err(e) => me.toast(e, true),
                            }
                        }
                    }))),
            )
    }

    fn render_assistant(&mut self, m: &Message, last: bool, working: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let blocks = self.blocks_for(&m.id, &m.content);
        let meta = m.meta.clone();
        let mut stats: Vec<String> = Vec::new();
        if let Some(tps) = meta["tps"].as_f64().filter(|x| *x > 0.0) {
            stats.push(format!("{tps:.1} tok/s"));
        }
        if let Some(n) = meta["tokens"].as_u64().filter(|x| *x > 0) {
            stats.push(format!("{} tokens", widgets::fmt_k(n)));
        }
        if let Some(ms) = meta["elapsed_ms"].as_f64() {
            stats.push(format!("{:.1}s", ms / 1000.0));
        }
        if let Some(c) = meta["cached_tokens"].as_u64().filter(|x| *x > 0) {
            stats.push(format!("{} cached", widgets::fmt_k(c)));
        }
        let sources: Vec<(String, String)> = meta["sources"].as_array().map(|a| a.iter().map(|s| (s["title"].as_str().or(s["url"].as_str()).unwrap_or("").to_string(), s["url"].as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
        let content = m.content.clone();
        let speaking = self.speaking.as_deref() == Some(m.id.as_str());
        let id = m.id.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .group("asst")
            .when(m.compressed, |d| d.opacity(0.55))
            .child(render_blocks(&blocks, t, &m.id, &self.sel))
            .when(m.content.trim().is_empty(), |d| d.child(div().text_size(px(13.)).text_color(t.text3).child("Stopped before an answer.")))
            .when(meta["finish"] == "length" && !m.content.trim().is_empty(), |d| {
                d.child(div().w_full().text_size(px(12.5)).text_color(t.warn).child("Cut off here: the context window is full. Write \"continue\" to go on."))
            })
            .when(!sources.is_empty(), |d| {
                d.child(div().flex().flex_wrap().gap(px(6.)).children(sources.into_iter().enumerate().map(|(i, (title, url))| {
                    div()
                        .id(SharedString::from(format!("src-{}-{i}", m.id)))
                        .cursor_pointer()
                        .tooltip(widgets::tip(vec![url.clone()], t.dark))
                        .on_click(move |_, _, _| {
                            let _ = commands::open_url(url.clone());
                        })
                        .child(widgets::chip(t, format!("{}. {}", i + 1, title.chars().take(48).collect::<String>()), t.accent))
                })))
            })
            // (text said between two steps has no buttons; an earlier answer shows them under the mouse)
            .when(!working, |d| d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .when(!last && !speaking, |d| d.invisible().group_hover("asst", |s| s.visible()))
                    .child(copy_action("copy-a", &m.id, "Copy", content, t))
                    .child(small_action("speak", &m.id, if speaking { "stop" } else { "speaker" }, if speaking { "Stop reading" } else { "Read aloud" }, t).on_click(cx.listener({
                        let id = id.clone();
                        move |me, _, _, cx| {
                            if me.speaking.as_deref() == Some(id.as_str()) {
                                super::speech::stop();
                                me.speaking = None;
                            } else {
                                let text = me.open.as_ref().and_then(|o| o.messages.iter().find(|x| x.id == id)).map(|x| super::markdown::speakable(&x.content)).unwrap_or_default();
                                match super::speech::speak(&id, &text) {
                                    Ok(()) => me.speaking = Some(id.clone()),
                                    Err(e) => me.toast(e, true),
                                }
                            }
                            cx.notify();
                        }
                    })))
                    .when(last, |d| {
                        d.child(small_action("regen", &id, "refresh", "Regenerate", t).on_click(cx.listener(|me, _, _, cx| {
                            me.regenerate();
                            cx.notify();
                        })))
                    })
                    .when(!stats.is_empty(), |d| d.child(div().ml(px(8.)).text_size(px(11.5)).text_color(t.text3).child(stats.join(" · ")))),
            ))
    }

    fn toggle(&mut self, key: &str) {
        // (what was opened stays under the mouse, instead of the page gliding on to its new end)
        if !self.open.as_ref().is_some_and(|o| o.busy) {
            self.stick_bottom = false;
        }
        if !self.show_reasoning.remove(key) {
            self.show_reasoning.insert(key.to_string());
        }
    }

    /// The work between a question and its answer: one line ("Thought for 40s · read 3 files"), or while it runs
    /// what it is doing now. A click shows the steps; a click on a step shows what it was about.
    fn render_activity(&mut self, key: &str, steps: &[Step], live: Option<&Live>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let open = self.show_reasoning.contains(key);
        let failed = steps.iter().filter(|s| matches!(s, Step::Tool(m) if m.meta["ok"] == false)).count();
        let secs = self.step_at.elapsed().as_secs();
        let title = match live {
            Some(l) => {
                let what = match (&l.tool, &self.notice) {
                    (Some(tool), _) => match tool["progress"].as_str() {
                        Some(p) => format!("{} ({p})", doing(&tool["name"], &tool["arguments"])),
                        None => doing(&tool["name"], &tool["arguments"]),
                    },
                    (None, Some(n)) => n.clone(),
                    _ if !l.reasoning.is_empty() => "Thinking".to_string(),
                    _ => "Working".to_string(),
                };
                if secs >= 3 { format!("{what} · {}", took(secs)) } else { what }
            }
            None => summary(steps),
        };
        let (pulse, k) = (self.pulse(), key.to_string());
        let head_icon = if live.is_some_and(|l| l.tool.is_some()) || !steps.iter().any(|s| matches!(s, Step::Think { .. })) && live.is_none() { "terminal" } else { "brain" };
        let hover = t.surface2;
        let head = div()
            .id(SharedString::from(format!("act-{key}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(30.))
            .px(px(8.))
            .ml(px(-8.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .text_size(px(13.))
            .text_color(if live.is_some() { t.text2 } else { t.text3 })
            .child(div().flex_none().when(live.is_some(), |d| d.opacity(pulse)).child(icon(head_icon, 15., if live.is_some() { t.glow } else { t.text3 })))
            .child(div().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_ellipsis().when(live.is_some(), |d| d.opacity(0.55 + pulse * 0.45)).child(title))
            .when(live.is_some() && !steps.is_empty(), |d| d.child(div().flex_none().text_size(px(12.)).text_color(t.text3).child(format!("{} step{} so far", steps.len(), if steps.len() == 1 { "" } else { "s" }))))
            .when_some(live.filter(|l| l.tps > 0.0), |d, l| d.child(div().flex_none().text_size(px(11.5)).text_color(t.text3).child(format!("{:.0} tok/s", l.tps))))
            .when(failed > 0, |d| d.child(widgets::chip(t, format!("{failed} failed"), t.warn)))
            .child(div().flex_none().text_color(t.text3).child(if open { "▾" } else { "▸" }))
            .on_click(cx.listener(move |me, _, _, cx| {
                me.toggle(&k);
                cx.notify();
            }));
        let mut col = div().w_full().flex().flex_col().gap(px(4.)).child(div().flex().child(head));
        if open {
            let single = steps.len() == 1 && live.is_none();
            let mut body = div().w_full().flex().flex_col().gap(px(2.)).pl(px(12.)).border_l_2().border_color(t.line2);
            for s in steps {
                body = body.child(self.render_step(s, single, cx));
            }
            // the thinking as it happens, in a window of its own that doesn't push the page around
            if let Some(l) = live.filter(|l| !l.reasoning.trim().is_empty()) {
                let from = l.reasoning.ceil_char_boundary(l.reasoning.len().saturating_sub(900));
                body = body.child(div().w_full().h(px(132.)).overflow_hidden().flex().flex_col().justify_end().child(div().w_full().flex_none().text_size(px(12.5)).line_height(px(19.)).text_color(t.text3).child(l.reasoning[from..].trim().to_string())));
            }
            col = col.child(body);
        }
        col.into_any_element()
    }

    fn render_step(&mut self, step: &Step, single: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (id, ic, label, bad) = match step {
            Step::Think { id, secs, .. } => (id.to_string(), "brain", secs.map(|s| format!("Thought for {}", took(s))).unwrap_or_else(|| "Thinking".into()), false),
            Step::Tool(m) => (m.id.clone(), "terminal", tool_label(&m.meta["name"], &m.meta["arguments"]), m.meta["ok"] == false),
            Step::Compress(m) => (m.id.clone(), "compress", compress_text(&m.meta), m.meta["state"] == "error"),
        };
        let key = format!("s-{id}");
        let open = single || self.show_reasoning.contains(&key);
        let hover = t.surface2;
        let mut col = div().w_full().flex().flex_col().gap(px(4.));
        if !single || !matches!(step, Step::Think { .. }) {
            let k = key.clone();
            col = col.child(
                div()
                    .id(SharedString::from(key))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .py(px(3.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .text_size(px(12.5))
                    .text_color(t.text2)
                    .child(icon(ic, 13., if bad { t.bad } else { t.text3 }))
                    .child(div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(label))
                    .when(bad, |d| d.child(widgets::chip(t, "failed", t.bad)))
                    .on_click(cx.listener(move |me, _, _, cx| {
                        me.toggle(&k);
                        cx.notify();
                    })),
            );
        }
        if !open {
            return col.into_any_element();
        }
        match step {
            Step::Think { text, .. } => col.child(div().w_full().px(px(6.)).pb(px(6.)).text_size(px(13.)).line_height(px(20.)).text_color(t.text2).child(self.sel.text(format!("st-{id}"), text.trim().to_string()))),
            Step::Compress(m) => col.child(div().w_full().px(px(6.)).pb(px(6.)).text_size(px(12.5)).line_height(px(19.)).text_color(t.text2).child(self.sel.text(format!("st-{id}"), m.meta["summary"].as_str().or(m.meta["error"].as_str()).unwrap_or("").to_string()))),
            Step::Tool(m) => {
                // a file change shows its diff and can be undone; other tools show their result
                let d = &m.meta["display"];
                let diff = (d["kind"] == "diff").then(|| d["diff"].as_str().unwrap_or("").to_string());
                let shown = diff.unwrap_or_else(|| m.content.clone()).chars().take(4000).collect::<String>();
                col.child(div().w_full().p(px(8.)).rounded(px(8.)).bg(t.code_bg).font_family(MONO).text_size(px(12.)).text_color(t.text2).child(self.sel.text(format!("st-{id}"), shown))).when_some(d["backup"].as_str().map(str::to_string), |d, b| {
                    d.child(div().child(widgets::button(SharedString::from(format!("undo-{}", m.id)), "Undo this change", Kind::Secondary, true, t).h(px(28.)).on_click(cx.listener(move |me, _, _, cx| {
                        match commands::undo_change(State(&me.st), b.clone()) {
                            Ok(msg) => me.toast(msg, false),
                            Err(e) => me.toast(e, true),
                        }
                        cx.notify();
                    }))))
                })
            }
        }
        .into_any_element()
    }

    /// Answer the last message again. The old attempt leaves the screen at once, like it leaves the chat.
    fn regenerate(&mut self) {
        let Some(o) = &mut self.open else { return };
        if self.st.generations.lock().contains_key(&o.chat.id) {
            return;
        }
        if let Some(i) = o.messages.iter().rposition(|m| m.role == "user") {
            o.messages.truncate(i);
        }
        commands::regenerate(self.app.clone(), o.chat.id.clone(), self.think, self.web);
    }

    /// Compression, research, and errors (`retry`: the turn that failed is the last thing in the chat).
    fn render_event(&self, m: &Message, retry: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let meta = &m.meta;
        let state = meta["state"].as_str().unwrap_or("");
        let frac = meta["progress"].as_f64().unwrap_or(0.0) as f32;
        let pct = (frac * 100.0).round();
        if meta["kind"] == "error" {
            let full = meta["error"].as_str().unwrap_or("").to_string();
            let brief = crate::server::brief(&full);
            let more = brief.len() < full.trim().len();
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(14.))
                .rounded(px(12.))
                .bg(gpui::Rgba { a: 0.07, ..t.bad })
                .border_1()
                .border_color(gpui::Rgba { a: 0.35, ..t.bad })
                .child(div().flex().items_center().gap(px(8.)).text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(icon("warn", 16., t.bad)).child(if meta["unsent"] == true { "A message was not sent" } else { "The reply stopped with an error" }))
                .child(div().w_full().text_size(px(13.)).line_height(px(20.)).text_color(t.text2).child(self.sel.text(format!("err-{}", m.id), brief)))
                .when(retry || more, |d| {
                    let retry = retry && meta["unsent"] != true;
                    d.child(div().flex().gap(px(8.)).when(retry, |d| d.child(widgets::icon_button(SharedString::from(format!("retry-{}", m.id)), "refresh", "Try again", Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                        me.regenerate();
                        cx.notify();
                    }))))
                    .when(more, |d| d.child(widgets::icon_button(SharedString::from(format!("err-copy-{}", m.id)), "copy", "Copy details", Kind::Ghost, true, t).on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(full.clone()))))))
                });
        }
        if meta["kind"] == "compress" {
            let line = || div().flex_1().h(px(1.)).bg(t.line2);
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().w_full().flex().items_center().gap(px(10.)).child(line()).child(icon("compress", 13., t.text3)).child(div().flex_none().text_size(px(12.)).text_color(t.text3).child(compress_text(meta))).child(line()))
                .when(state == "running" && frac > 0.0, |d| d.child(widgets::bar(t, frac, t.accent).h(px(3.))))
                .when_some(meta["error"].as_str(), |d, e| d.child(div().w_full().text_size(px(12.)).text_color(t.bad).child(e.to_string())));
        }
        let (ic, title, note) = match meta["kind"].as_str() {
            Some("research") => (
                "telescope",
                if state == "done" { "Research done".to_string() } else if state == "cancelled" || state == "error" { "Research stopped".to_string() } else { format!("Researching… {pct}%") },
                meta["objective"].as_str().unwrap_or("").to_string(),
            ),
            _ => ("sparkle", m.content.clone(), String::new()),
        };
        let steps: Vec<String> = meta["steps"].as_array().map(|a| a.iter().rev().take(6).rev().filter_map(|s| s.as_str().or(s["text"].as_str()).map(str::to_string)).collect()).unwrap_or_default();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(12.))
            .rounded(px(12.))
            .bg(t.surface)
            .border_1()
            .border_color(t.line)
            .child(div().flex().items_center().gap(px(8.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(icon(ic, 15., t.accent)).child(title))
            .when(!note.is_empty(), |d| d.child(div().w_full().text_size(px(12.5)).text_color(t.text2).child(note)))
            .children(steps.into_iter().map(|s| div().w_full().text_size(px(12.)).text_color(t.text3).child(format!("· {s}"))))
            .when_some(meta["error"].as_str(), |d, e| d.child(div().w_full().text_size(px(12.)).text_color(t.bad).child(e.to_string())))
    }

    fn render_live(&mut self, l: &Live) -> impl IntoElement {
        let t = self.theme;
        if self.live_md.0 != l.content.len() {
            self.live_md = (l.content.len(), Arc::new(super::markdown::parse(&l.content)));
        }
        let blocks = self.live_md.1.clone();
        let pulse = self.pulse();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            // an image being made: a card with the stage and a progress bar
            .when_some(l.tool.clone().filter(|t| t["name"] == "generate_image"), |d, tool| {
                let label = tool["image_label"].as_str().unwrap_or("Preparing the image…").to_string();
                let frac = tool["image_frac"].as_f64();
                let done: Vec<String> = tool["image_done"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::to_string)).collect();
                let prompts = call_prompts(&tool["arguments"]);
                let title = if prompts.len() > 1 { format!("Generating {} images", prompts.len()) } else { "Generating an image".to_string() };
                // the prompt being painted now
                let prompt = prompts.get(done.len()).or(prompts.last()).cloned().unwrap_or_default();
                let dir = self.st.paths.attachments.clone();
                d.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .p(px(14.))
                        .rounded(px(14.))
                        .bg(t.surface)
                        .border_1()
                        .border_color(t.line)
                        .child(div().flex().items_center().gap(px(8.)).text_size(px(13.5)).font_weight(FontWeight::MEDIUM).child(icon("image", 16., t.accent)).child(title).child(div().flex_1()).when_some(frac, |d, f| d.child(div().text_size(px(12.)).text_color(t.text3).child(format!("{:.0}%", f * 100.)))))
                        .child(match frac {
                            Some(f) => widgets::bar(t, f as f32, t.accent).into_any_element(),
                            // (downloading / loading: an indeterminate pulse)
                            None => div().w_full().opacity(pulse).child(widgets::bar(t, 0.06, t.glow)).into_any_element(),
                        })
                        .child(div().text_size(px(12.5)).text_color(t.text2).child(label))
                        .when(!prompt.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(t.text3).child(prompt.chars().take(300).collect::<String>())))
                        // the pictures of the batch already finished
                        .when(!done.is_empty(), |d| {
                            d.child(div().flex().flex_wrap().gap(px(6.)).children(done.iter().map(|f| {
                                div().size(px(72.)).rounded(px(8.)).overflow_hidden().border_1().border_color(t.line).child(gpui::img(dir.join(f)).size_full().object_fit(gpui::ObjectFit::Cover))
                            })))
                        }),
                )
            })
            .when(!l.content.is_empty(), |d| d.child(render_blocks(&blocks, t, "live", &self.sel)))
            .when(l.tps > 0.0 && l.tool.is_none(), |d| d.child(div().text_size(px(11.5)).text_color(t.text3).child(format!("{:.1} tok/s · {} tokens", l.tps, l.tokens))))
    }

    fn render_confirm(&self, c: super::app::Confirm, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let what = if c.scope.starts_with("mcp:") { format!("The model wants to use {}", &c.scope[4..]) } else { "The model wants to run a command".to_string() };
        let answer = |label: &'static str, decision: &'static str, kind: Kind, id: String, cx: &mut Context<Self>| {
            widgets::button(SharedString::from(format!("confirm-{decision}")), label, kind, true, t).on_click(cx.listener(move |me, _, _, cx| {
                commands::confirm_tool(State(&me.st), id.clone(), decision.to_string());
                me.confirm = None;
                cx.notify();
            }))
        };
        div().w_full().flex().justify_center().px(px(24.)).pb(px(8.)).child(
            div()
                .w_full()
                .max_w(px(READ_WIDTH))
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(14.))
                .rounded(px(14.))
                .bg(t.surface)
                .border_1()
                .border_color(t.warn)
                .child(div().flex().items_center().gap(px(8.)).text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(icon("shield", 16., t.warn)).child(what))
                .child(div().p(px(8.)).rounded(px(8.)).bg(t.code_bg).font_family(MONO).text_size(px(12.5)).child(c.command.clone()))
                .when(!c.cwd.is_empty(), |d| d.child(div().text_size(px(11.5)).text_color(t.text3).child(format!("in {}", c.cwd))))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(answer("Allow once", "allow", Kind::Primary, c.id.clone(), cx))
                        .child(answer("Always allow in this chat", "always", Kind::Secondary, c.id.clone(), cx))
                        .child(answer("Deny", "deny", Kind::Danger, c.id.clone(), cx)),
                ),
        )
    }

    fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let busy = self.open.as_ref().is_some_and(|o| o.busy);
        let focused = self.composer.focus.is_focused(window);
        let vision = self.info.vision;
        let atts = self.attachments.clone();
        div().w_full().flex().justify_center().px(px(24.)).pb(px(18.)).pt(px(6.)).child(
            div()
                .w_full()
                .max_w(px(READ_WIDTH))
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(18.))
                .bg(t.surface)
                .border_1()
                .border_color(if focused { t.brand_a } else { t.line2 })
                .shadow_md()
                .when(!atts.is_empty(), |d| {
                    d.child(div().flex().flex_wrap().gap(px(6.)).children(atts.iter().enumerate().map(|(i, a)| {
                        let image = is_image(&a.name);
                        div()
                            .id(("att", i))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .pl(px(10.))
                            .pr(px(4.))
                            .h(px(28.))
                            .rounded(px(8.))
                            .bg(t.surface2)
                            .border_1()
                            .border_color(if image && !vision { t.warn } else { t.line })
                            .text_size(px(12.5))
                            .when(image && !vision, |d| d.tooltip(widgets::tip(vec!["The loaded model can't see images".into(), "Add vision to it on the Models page".into()], t.dark)))
                            .child(icon(if image { "image" } else { "file" }, 14., t.text3))
                            .child(short(&a.name))
                            .child(
                                div().id(("att-x", i)).p(px(3.)).rounded(px(5.)).cursor_pointer().hover(|s| s.opacity(0.7)).child(icon("x", 12., t.text3)).on_click(cx.listener(move |me, _, _, cx| {
                                    if i < me.attachments.len() {
                                        me.attachments.remove(i);
                                    }
                                    cx.notify();
                                })),
                            )
                    })))
                })
                .child(self.composer.render("composer", t, window).min_h(px(44.)).max_h(px(220.)).px(px(4.)).line_height(px(22.)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            widgets::icon_button("attach", "clip", "", Kind::Ghost, true, t)
                                .tooltip(widgets::tip(vec!["Attach files or images".into(), "Text, code, PDF, DOCX; images need a vision model".into(), "Ctrl+V pastes a picture".into()], t.dark))
                                .on_click(cx.listener(|me, _, _, cx| {
                                    me.run(cx, async { commands::pick_files().await }, |me, files, _| {
                                        for p in files.unwrap_or_default() {
                                            let name = std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone());
                                            me.attachments.push(crate::chat::Attachment { name, path: Some(p), data: None });
                                        }
                                    });
                                })),
                        )
                        .child(self.render_folder_button(cx))
                        .child(widgets::toggle_pill("t-think", "brain", "Think", self.think, t).tooltip(widgets::tip(vec!["Think before answering".into(), "Slower, better on hard questions".into()], t.dark)).on_click(cx.listener(|me, _, _, cx| {
                            me.think = !me.think;
                            cx.notify();
                        })))
                        .child(widgets::toggle_pill("t-web", "globe", "Web", self.web, t).tooltip(widgets::tip(vec!["Search the web".into(), "Uses the provider from Settings → Web".into()], t.dark)).on_click(cx.listener(|me, _, _, cx| {
                            me.web = !me.web;
                            cx.notify();
                        })))
                        .child(widgets::toggle_pill("t-research", "telescope", "Research", self.research, t).tooltip(widgets::tip(vec!["Deep research".into(), "Plans, searches and reads several rounds, then writes a cited report".into()], t.dark)).on_click(cx.listener(|me, _, _, cx| {
                            me.research = !me.research;
                            cx.notify();
                        })))
                        .child(div().flex_1())
                        .when(busy, |d| {
                            d.child(
                                widgets::icon_button("stop", "stop", "Stop", Kind::Secondary, true, t)
                                    .tooltip(widgets::tip(vec!["Stop the reply".into(), "Esc (queued messages go back to the message box)".into()], t.dark))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if let Some(o) = &me.open {
                                            commands::stop_generation(State(&me.st), o.chat.id.clone());
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                        .child({
                            // while it answers, Send queues the message: the model reads it at its next step
                            let can = !self.composer.text.trim().is_empty() || !self.attachments.is_empty();
                            widgets::icon_button("send", "send", if busy { "Queue" } else { "Send" }, if busy { Kind::Secondary } else { Kind::Primary }, can, t)
                                .when(busy, |d| d.tooltip(widgets::tip(vec!["Send while it works".into(), "The model reads it at its next step, or right after this reply".into()], t.dark)))
                                .on_click(cx.listener(|me, _, window, cx| me.send(window, cx)))
                        }),
                ),
        )
    }

    pub fn start_download(&mut self, repo: String, file: String, cx: &mut Context<Self>) {
        let app = self.app.clone();
        let label = file.rsplit('/').next().unwrap_or(&file).to_string();
        self.downloads.insert(format!("pending-{label}"), super::app::Download { label: label.clone(), done: 0, total: 0 });
        self.run(cx, async move { commands::download_model(app, repo, file).await }, move |me, r, _| {
            me.downloads.remove(&format!("pending-{label}"));
            if let Err(e) = r {
                if e != "cancelled" {
                    me.toast(e, true);
                }
            }
            me.refresh_models();
        });
    }
}

/// The reading column's width: the room next to the sidebar (272) minus the thread's padding, at most READ_WIDTH.
pub fn reading_width(window: &Window) -> f32 {
    (window.viewport_size().width / px(1.) - 272. - 48.).clamp(240., READ_WIDTH)
}

fn is_image_msg(m: &Message) -> bool {
    m.role == "tool" && m.meta["display"]["kind"] == "image"
}

/// The prompts of a `generate_image` call as the model sent them (arguments may arrive as a JSON string;
/// older calls had one `prompt`).
fn call_prompts(args: &Value) -> Vec<String> {
    let a = match args {
        Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
        v => v.clone(),
    };
    let mut v: Vec<String> = match &a["prompts"] {
        Value::Array(x) => x.iter().filter_map(|p| p.as_str().map(str::to_string)).collect(),
        Value::String(s) => vec![s.clone()],
        _ => Vec::new(),
    };
    if let Some(p) = a["prompt"].as_str() {
        v.insert(0, p.to_string());
    }
    v
}

impl Lumen {
    /// A generated image: the picture at reading width, what made it, and actions.
    fn render_image(&mut self, m: &Message, cx: &mut Context<Self>) -> AnyElement {
        let images = m.meta["display"]["images"].as_array().cloned().unwrap_or_default();
        if images.len() > 1 {
            return self.render_image_batch(m, &images, cx).into_any_element();
        }
        let t = self.theme;
        let d = m.meta["display"].clone();
        let file = d["file"].as_str().unwrap_or("").to_string();
        let path = self.st.paths.attachments.join(&file);
        let (w, h) = (d["width"].as_f64().unwrap_or(1024.), d["height"].as_f64().unwrap_or(1024.));
        let info = format!(
            "{} · {}×{} · seed {}{}",
            d["model"].as_str().unwrap_or("image"),
            w as u32,
            h as u32,
            d["seed"],
            d["elapsed_ms"].as_f64().filter(|x| *x > 0.).map(|ms| format!(" · {:.0}s", ms / 1000.)).unwrap_or_default()
        );
        let open = self.show_reasoning.contains(&m.id);
        let key = m.id.clone();
        // shown at most 640 px high, keeping its shape
        let shown_h = h.min(640.);
        let shown_w = w * shown_h / h;
        let p2 = path.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .id(SharedString::from(format!("img-{}", m.id)))
                    .w(px(shown_w as f32))
                    .h(px(shown_h as f32))
                    .rounded(px(12.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(t.line)
                    .cursor_pointer()
                    .tooltip(widgets::tip(vec!["Open full size".into()], t.dark))
                    .on_click(move |_, _, _| {
                        let _ = open::that_detached(&p2);
                    })
                    .child(gpui::img(path.clone()).size_full()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(self.image_actions(&m.id, std::slice::from_ref(images.first().unwrap_or(&d)), d["model"].as_str().unwrap_or(""), cx))
                    .child(
                        div()
                            .id(SharedString::from(format!("img-info-{}", m.id)))
                            .ml(px(8.))
                            .text_size(px(11.5))
                            .text_color(t.text3)
                            .cursor_pointer()
                            .child(format!("{info} · {}", if open { "hide prompts ▾" } else { "prompts ▸" }))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.toggle(&key);
                                cx.notify();
                            })),
                    ),
            )
            .children(images.iter().find_map(saved_dir).map(|dir| div().text_size(px(12.)).text_color(t.text3).child(format!("Saved in {}", dir.display()))))
            .children(notes_lines(&d, t))
            .when(open, |x| x.child(self.render_prompts(&m.id, std::slice::from_ref(images.first().unwrap_or(&d)))))
            .into_any_element()
    }

    /// The prompts and negative prompts used, as text to select, each with its own copy button.
    fn render_prompts(&self, id: &str, images: &[Value]) -> impl IntoElement {
        let t = self.theme;
        let many = images.len() > 1;
        let mut col = div().w_full().flex().flex_col().gap(px(10.)).p(px(12.)).rounded(px(10.)).bg(t.surface).border_1().border_color(t.line);
        for (i, im) in images.iter().enumerate() {
            let n = if many { format!(" {}", i + 1) } else { String::new() };
            // (one call has the same negative for all its pictures, unless the safety words differ: shown once)
            let same = i > 0 && images[i - 1]["negative"] == im["negative"];
            for (kind, label, text) in [("p", format!("Prompt{n}"), &im["prompt"]), ("n", format!("Negative prompt{n}"), if same { &Value::Null } else { &im["negative"] })] {
                let Some(text) = text.as_str().filter(|s| !s.is_empty()).map(str::to_string) else { continue };
                let copy = text.clone();
                col = col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div().flex().items_center().gap(px(4.)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text3).child(label).child(
                                small_action(&format!("copy-{kind}{i}"), id, "copy", if kind == "p" { "Copy this prompt" } else { "Copy this negative prompt" }, t)
                                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                            ),
                        )
                        .child(div().w_full().text_size(px(12.5)).line_height(px(19.)).text_color(t.text2).child(self.sel.text(format!("img-{kind}{i}-{id}"), text))),
                );
            }
        }
        col
    }

    /// Copy everything about the prompts, show the folder (where the copies are, else the chat's own), save the
    /// pictures or their prompts to a folder.
    fn image_actions(&self, id: &str, images: &[Value], model: &str, cx: &mut Context<Self>) -> [gpui::Stateful<gpui::Div>; 4] {
        let t = self.theme;
        let dir = images.iter().find_map(saved_dir).filter(|d| d.is_dir()).unwrap_or_else(|| self.st.paths.attachments.clone()).to_string_lossy().into_owned();
        let files: Vec<(String, String)> = images.iter().filter_map(|i| Some((i["file"].as_str()?.to_string(), i["name"].as_str().unwrap_or("image").to_string()))).collect();
        let all = images.iter().map(|i| prompt_text(i, model)).collect::<Vec<_>>().join("\n\n");
        // (called like the pictures, so they sort next to them)
        let texts: Vec<(String, String)> = images
            .iter()
            .map(|i| {
                let saved = i["saved"].as_str().and_then(|p| std::path::Path::new(p).file_stem()).map(|s| s.to_string_lossy().into_owned());
                (saved.unwrap_or_else(|| i["name"].as_str().unwrap_or("image").to_string()), prompt_text(i, model))
            })
            .collect();
        [
            copy_action("img-copy", id, if images.len() > 1 { "Copy the prompts and negative prompts" } else { "Copy the prompt and negative prompt" }, all, t),
            small_action("img-folder", id, "folder", "Show in its folder", t).on_click(move |_, _, _| {
                let _ = commands::open_path(dir.clone());
            }),
            small_action("img-save", id, "download", if images.len() > 1 { "Save the images to a folder…" } else { "Save the image to a folder…" }, t).on_click(cx.listener(move |me, _, _, cx| {
                let files = files.clone();
                me.run(cx, commands::pick_folder(), move |me, dir, _| {
                    let Some(dir) = dir else { return };
                    match commands::save_images(State(&me.st), files, dir.clone()) {
                        Ok(()) => me.toast(format!("Saved in {dir}"), false),
                        Err(e) => me.toast(e, true),
                    }
                });
            })),
            small_action("img-text", id, "file", "Save the prompts as text…", t).on_click(cx.listener(move |me, _, _, cx| {
                let texts = texts.clone();
                me.run(cx, commands::pick_folder(), move |me, dir, _| {
                    let Some(dir) = dir else { return };
                    match commands::save_prompts(texts, dir.clone()) {
                        Ok(()) => me.toast(format!("Prompts saved in {dir}"), false),
                        Err(e) => me.toast(e, true),
                    }
                });
            })),
        ]
    }

    /// Several pictures from one call: a wrapping row of tiles (each opens full size), shared actions,
    /// and the numbered prompts on demand.
    fn render_image_batch(&mut self, m: &Message, images: &[Value], cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let d = &m.meta["display"];
        let n = images.len();
        let (w, h) = (images[0]["width"].as_f64().unwrap_or(1024.), images[0]["height"].as_f64().unwrap_or(1024.));
        let secs: f64 = images.iter().filter_map(|i| i["elapsed_ms"].as_f64()).sum::<f64>() / 1000.;
        let info = format!("{} · {n} images · {}×{}{}", d["model"].as_str().unwrap_or("image"), w as u32, h as u32, if secs > 0. { format!(" · {secs:.0}s") } else { String::new() });
        let open = self.show_reasoning.contains(&m.id);
        let key = m.id.clone();
        // tiles 200 px high, keeping the pictures' shape
        let tile_h = 200.;
        let tile_w = (w * tile_h / h) as f32;
        let dir = self.st.paths.attachments.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().flex_wrap().gap(px(8.)).children(images.iter().enumerate().map(|(i, im)| {
                let path = dir.join(im["file"].as_str().unwrap_or(""));
                let p2 = path.clone();
                div()
                    .id(SharedString::from(format!("img-{}-{i}", m.id)))
                    .w(px(tile_w))
                    .h(px(tile_h as f32))
                    .rounded(px(12.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(t.line)
                    .cursor_pointer()
                    .tooltip(widgets::tip(vec![format!("Image {} · seed {} · open full size", i + 1, im["seed"])], t.dark))
                    .on_click(move |_, _, _| {
                        let _ = open::that_detached(&p2);
                    })
                    .child(gpui::img(path).size_full())
            })))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(self.image_actions(&m.id, images, d["model"].as_str().unwrap_or(""), cx))
                    .child(
                        div()
                            .id(SharedString::from(format!("img-info-{}", m.id)))
                            .ml(px(8.))
                            .text_size(px(11.5))
                            .text_color(t.text3)
                            .cursor_pointer()
                            .child(format!("{info} · {}", if open { "hide prompts ▾" } else { "prompts ▸" }))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.toggle(&key);
                                cx.notify();
                            })),
                    ),
            )
            .children(images.iter().find_map(saved_dir).map(|dir| div().text_size(px(12.)).text_color(t.text3).child(format!("Saved in {}", dir.display()))))
            .children(notes_lines(d, t))
            .when(open, |x| x.child(self.render_prompts(&m.id, images)))
    }
}

/// A picture's prompts and settings as text, in the form other image programs write and read.
fn prompt_text(im: &Value, model: &str) -> String {
    let mut s = im["prompt"].as_str().unwrap_or("").to_string();
    if let Some(n) = im["negative"].as_str().filter(|n| !n.is_empty()) {
        s.push_str(&format!("\nNegative prompt: {n}"));
    }
    s.push_str(&format!("\nSeed: {}, Size: {}x{}", im["seed"], im["width"], im["height"]));
    if !model.is_empty() {
        s.push_str(&format!(", Model: {model}"));
    }
    s
}

/// The folder a generated picture's copy was saved in.
fn saved_dir(image: &Value) -> Option<std::path::PathBuf> {
    std::path::Path::new(image["saved"].as_str()?).parent().map(|p| p.to_path_buf())
}

/// What went wrong or was left out, under the pictures.
fn notes_lines(display: &Value, t: Theme) -> Vec<gpui::Div> {
    let notes = display["notes"].as_array().into_iter().flatten().filter_map(|x| x.as_str());
    notes
        .map(|n| {
            let mut c = n.chars();
            div().text_size(px(12.)).text_color(t.text3).child(c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default())
        })
        .collect()
}

fn short(name: &str) -> String {
    let n = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if n.chars().count() > 32 {
        format!("{}…", n.chars().take(30).collect::<String>())
    } else {
        n.to_string()
    }
}

fn is_image(name: &str) -> bool {
    let n = name.to_lowercase();
    ["png", "jpg", "jpeg", "webp", "gif", "bmp"].iter().any(|e| n.ends_with(&format!(".{e}"))) || n.starts_with("data:image")
}

fn tool_label(name: &Value, args: &Value) -> String {
    let name = name.as_str().unwrap_or("tool");
    let args: Value = match args {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        v => v.clone(),
    };
    let detail = ["path", "query", "pattern", "url", "command", "expression", "symbol"].iter().find_map(|k| args[*k].as_str()).unwrap_or("");
    let nice = name.replace('_', " ");
    if detail.is_empty() {
        nice
    } else {
        format!("{nice}: {}", detail.chars().take(60).collect::<String>())
    }
}

/// "42s", "3m 05s".
fn took(s: u64) -> String {
    if s < 60 { format!("{s}s") } else { format!("{}m {:02}s", s / 60, s % 60) }
}

fn compress_text(meta: &Value) -> String {
    let k = |v: &Value| widgets::fmt_k(v.as_u64().unwrap_or(0));
    match meta["state"].as_str().unwrap_or("") {
        "done" => format!("Compressed {} messages · {} → {} tokens", meta["count"], k(&meta["before"]), k(&meta["after"])),
        "running" => format!("Making room: summarising earlier messages… {:.0}%", meta["progress"].as_f64().unwrap_or(0.0) * 100.0),
        "cancelled" => "Compressing was stopped".into(),
        _ => "Compressing didn't work".into(),
    }
}

/// What a running tool does, in words.
fn doing(name: &Value, args: &Value) -> String {
    let label = tool_label(name, args);
    let detail = label.split_once(": ").map(|(_, d)| d.to_string()).unwrap_or_default();
    let verb = match name.as_str().unwrap_or("") {
        "read_file" => "Reading",
        "grep" | "search_project" => "Searching for",
        "web_search" => "Searching the web for",
        "fetch_url" => "Opening",
        "write_file" => "Writing",
        "edit_file" => "Editing",
        "run_command" => "Running",
        "find_symbol" => "Looking up",
        _ => return format!("Using {label}"),
    };
    if detail.is_empty() { verb.split(' ').next().unwrap_or(verb).to_string() } else { format!("{verb} {detail}") }
}

/// "Thought for 1m 20s · read 3 files · searched 2 times" for the steps of a finished stretch of work.
fn summary(steps: &[Step]) -> String {
    let secs: u64 = steps.iter().filter_map(|s| if let Step::Think { secs, .. } = s { *secs } else { None }).sum();
    let mut parts = Vec::new();
    if steps.iter().any(|s| matches!(s, Step::Think { .. })) {
        parts.push(if secs > 0 { format!("Thought for {}", took(secs)) } else { "Thought about it".to_string() });
    }
    let (mut read, mut searched, mut changed, mut ran, mut pages, mut other) = (0, 0, 0, 0, 0, 0);
    for s in steps {
        if let Step::Tool(m) = s {
            match m.meta["name"].as_str().unwrap_or("") {
                "read_file" | "file_outline" => read += 1,
                "grep" | "search_project" | "find_symbol" | "web_search" => searched += 1,
                "write_file" | "edit_file" => changed += 1,
                "run_command" => ran += 1,
                "fetch_url" => pages += 1,
                _ => other += 1,
            }
        }
    }
    let many = |n: usize, one: &str, more: &str| if n == 1 { one.to_string() } else { more.replace('#', &n.to_string()) };
    for (n, one, more) in [
        (read, "read a file", "read # files"),
        (searched, "searched once", "searched # times"),
        (pages, "opened a page", "opened # pages"),
        (changed, "changed a file", "made # file changes"),
        (ran, "ran a command", "ran # commands"),
        (other, "used a tool", "used # tools"),
    ] {
        if n > 0 {
            parts.push(many(n, one, more));
        }
    }
    let s = parts.join(" · ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn small_action(prefix: &str, id: &str, name: &'static str, tip: &str, t: Theme) -> gpui::Stateful<gpui::Div> {
    let hover = t.surface3;
    div()
        .id(SharedString::from(format!("{prefix}-{id}")))
        .p(px(6.))
        .rounded(px(7.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .tooltip(widgets::tip(vec![tip.to_string()], t.dark))
        .child(icon(name, 15., t.text3))
}

/// A copy button: a check for a moment after a click.
fn copy_action(prefix: &str, id: &str, tip: &str, text: String, t: Theme) -> gpui::Stateful<gpui::Div> {
    let key = format!("{prefix}-{id}");
    small_action(prefix, id, if widgets::copied(&key) { "check" } else { "copy" }, tip, t).on_click(move |_, window, cx| widgets::copy(&key, text.clone(), window, cx))
}

/// Styled text for one line of inline markdown; links open in the browser.
fn inline_el(inl: &Inline, t: Theme, id: SharedString, size: f32, sel: &Selection, gap: Gap, marker: &str) -> AnyElement {
    let mut hl = Vec::new();
    for (r, s) in &inl.spans {
        let style = match s {
            Span::Bold => gpui::HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
            Span::Italic => gpui::HighlightStyle { font_style: Some(gpui::FontStyle::Italic), ..Default::default() },
            Span::Strike => gpui::HighlightStyle { strikethrough: Some(gpui::StrikethroughStyle { thickness: px(1.), color: Some(t.text3.into()) }), ..Default::default() },
            Span::Code => gpui::HighlightStyle { color: Some(t.glow.into()), background_color: Some(t.surface3.into()), ..Default::default() },
            Span::Math => gpui::HighlightStyle { color: Some(t.accent.into()), font_style: Some(gpui::FontStyle::Italic), ..Default::default() },
            Span::Link => gpui::HighlightStyle {
                color: Some(t.accent.into()),
                underline: Some(gpui::UnderlineStyle { thickness: px(1.), color: Some(t.accent.into()), wavy: false }),
                ..Default::default()
            },
        };
        hl.push((r.clone(), style));
    }
    let styled = sel.styled(id.clone(), inl.text.clone(), gap, marker, hl);
    // (w_full: without a definite width GPUI measures the text as one unwrapped line while laying out the
    // column, then paints it wrapped, so the thread came out shorter than its text and the end was unreachable)
    let body = div().w_full().min_w(px(0.)).cursor_text().text_size(px(size)).line_height(px(size * 1.6));
    if inl.links.is_empty() {
        return body.child(styled).into_any_element();
    }
    let urls: Vec<String> = inl.links.iter().map(|(_, u)| u.clone()).collect();
    let ranges = inl.links.iter().map(|(r, _)| r.clone()).collect();
    let sel = sel.clone();
    body.child(InteractiveText::new(id, styled).on_click(ranges, move |i, _, _| {
        if !sel.is_empty() {
            return; // (the link's text was selected, not clicked)
        }
        if let Some(u) = urls.get(i).filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
            let _ = commands::open_url(u.clone());
        }
    }))
    .into_any_element()
}

/// A reply's markdown as elements.
fn render_blocks(blocks: &[Block], t: Theme, key: &str, sel: &Selection) -> impl IntoElement {
    let mut col = div().w_full().flex().flex_col().gap(px(10.)).text_color(t.text);
    for (i, b) in blocks.iter().enumerate() {
        let id = SharedString::from(format!("md-{key}-{i}"));
        col = col.child(match b {
            Block::Heading(level, inl) => {
                let size = match level {
                    1 => 22.,
                    2 => 19.,
                    3 => 16.5,
                    _ => 15.,
                };
                div().pt(px(if *level <= 2 { 6. } else { 2. })).font_weight(FontWeight::BOLD).child(inline_el(inl, t, id, size, sel, Gap::Paragraph, "")).into_any_element()
            }
            Block::Para(inl) => inline_el(inl, t, id, 14.5, sel, Gap::Paragraph, ""),
            // (block layout with the marker placed absolutely: wrapped text in a flex row was measured as
            // one line, so every wrapped bullet made the thread too short and hid the end of the chat)
            Block::Item(indent, marker, inl) => {
                let left = 6. + *indent as f32 * 18.;
                div()
                    .relative()
                    .w_full()
                    .pl(px(left + 22.))
                    .child(div().absolute().top_0().left(px(left)).text_size(px(14.5)).line_height(px(23.)).text_color(t.text3).child(marker.clone()))
                    .child(inline_el(inl, t, id, 14.5, sel, if i > 0 && matches!(blocks[i - 1], Block::Item(..)) { Gap::Line } else { Gap::Paragraph }, &format!("{}{marker}", "  ".repeat(*indent))))
                    .into_any_element()
            }
            Block::Quote(inl) => div().pl(px(12.)).border_l_2().border_color(t.line2).text_color(t.text2).child(inline_el(inl, t, id, 14., sel, Gap::Paragraph, "")).into_any_element(),
            Block::Rule => div().h(px(1.)).bg(t.line2).my(px(4.)).into_any_element(),
            Block::Math(m) => div().flex().justify_center().py(px(6.)).px(px(12.)).rounded(px(10.)).bg(t.surface).text_size(px(16.)).text_color(t.text).italic().cursor_text().child(sel.styled(id, m.clone(), Gap::Paragraph, "", Vec::new())).into_any_element(),
            Block::Code { lang, text } => {
                let copy = text.clone();
                let copy_key = format!("copy-{key}-{i}");
                let done = widgets::copied(&copy_key);
                let label = if lang == "mermaid" { "diagram (mermaid source)".to_string() } else if lang.is_empty() { "code".into() } else { lang.clone() };
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .bg(t.code_bg)
                    .border_1()
                    .border_color(t.line)
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .px(px(12.))
                            .py(px(5.))
                            .border_b_1()
                            .border_color(t.line)
                            .text_size(px(11.5))
                            .text_color(t.text3)
                            .child(label)
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id(SharedString::from(format!("copy-{key}-{i}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.7))
                                    .child(icon(if done { "check" } else { "copy" }, 12., t.text3))
                                    .child(if done { "Copied" } else { "Copy" })
                                    .on_click(move |_, window, cx| widgets::copy(&copy_key, copy.clone(), window, cx)),
                            ),
                    )
                    // (wrapped, not scrolled sideways: inside a horizontal scroller the text was measured as one
                    // long line but painted wrapped, so the thread's height came out short)
                    .child(div().id(SharedString::from(format!("code-{key}-{i}"))).w_full().min_w(px(0.)).p(px(12.)).font_family(MONO).text_size(px(12.5)).line_height(px(19.)).text_color(t.text2).child(sel.text(id, text.clone())))
                    .into_any_element()
            }
            Block::Table(rows) => {
                let mut table = div().flex().flex_col().rounded(px(10.)).border_1().border_color(t.line).overflow_hidden();
                for (r, row) in rows.iter().enumerate() {
                    let mut line = div().flex().when(r == 0, |d| d.bg(t.surface2).font_weight(FontWeight::SEMIBOLD)).when(r > 0, |d| d.border_t_1().border_color(t.line));
                    // (a definite width per cell, so wrapped cell text is measured at its real width)
                    let share = gpui::relative(1.0 / row.len().max(1) as f32);
                    for (c, cell) in row.iter().enumerate() {
                        line = line.child(div().flex_none().w(share).min_w(px(0.)).px(px(10.)).py(px(6.)).child(inline_el(cell, t, SharedString::from(format!("md-{key}-{i}-{r}-{c}")), 13.5, sel, if c > 0 { Gap::Cell } else if r > 0 { Gap::Line } else { Gap::Paragraph }, "")));
                    }
                    table = table.child(line);
                }
                table.into_any_element()
            }
        });
    }
    col
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prompts_as_text() {
        let im = json!({"prompt": "a red fox", "negative": "blurry", "seed": 5, "width": 1024, "height": 768});
        assert_eq!(prompt_text(&im, "JANKU"), "a red fox\nNegative prompt: blurry\nSeed: 5, Size: 1024x768, Model: JANKU");
        assert_eq!(prompt_text(&json!({"prompt": "x", "seed": 1, "width": 8, "height": 8}), ""), "x\nSeed: 1, Size: 8x8");
    }

    #[test]
    fn steps_become_one_line() {
        let tool = |name: &str| Message { id: name.into(), chat_id: "c".into(), seq: 1, role: "tool".into(), content: String::new(), reasoning: String::new(), meta: json!({"name": name}), compressed: false, created: 0 };
        let (r, g) = (tool("read_file"), tool("grep"));
        let steps = [Step::Think { id: "a", text: "x", secs: Some(50) }, Step::Tool(&r), Step::Tool(&r), Step::Think { id: "b", text: "y", secs: Some(35) }, Step::Tool(&g)];
        assert_eq!(summary(&steps), "Thought for 1m 25s · read 2 files · searched once");
        assert_eq!(summary(&[Step::Tool(&g)]), "Searched once");
        assert_eq!(doing(&json!("read_file"), &json!("{\"path\":\"src/a.rs\"}")), "Reading src/a.rs");
        assert_eq!(doing(&json!("grep"), &json!("")), "Searching");
    }
}
