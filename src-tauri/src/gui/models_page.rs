//! Two pages. Models: downloads, installed models, the curated catalog (with how well each runs here) and
//! Hugging Face search. Engine: llama-server's state and live numbers, the hardware and backend, how models
//! load (context size, KV cache, MoE) and the engine log.

use gpui::{div, prelude::*, px, Context, FontWeight, SharedString, Window};

use super::app::Lumen;
use super::fit::{self, Fit};
use super::widgets::{self, icon, Kind};
use crate::commands;
use crate::host::State;

impl Lumen {
    pub fn render_models(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div().id("models-page").size_full().overflow_y_scroll().flex().flex_col().items_center().track_scroll(&self.page_scroll).child(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .w(px(widgets::page_width(window, 1100.)))
                .flex_none()
                .p(px(28.))
                .child(widgets::page_header(t, "Models", "Models", "Download, load and switch the models that run on this computer."))
                .when(!self.downloads.is_empty(), |d| d.child(self.render_downloads(cx)))
                .child(self.render_installed(cx))
                .child(self.render_catalog(window, cx))
                .child(self.render_hf(window, cx)),
        )
    }

    pub fn render_engine_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let stack = widgets::page_width(window, 1100.) - 56. < widgets::GRID_MIN;
        // status | hardware & backend, loading | model settings, then the log across the page
        let mut cards = vec![self.render_engine(cx).into_any_element(), self.render_hardware(cx).into_any_element()];
        cards.extend(self.settings_cards("engine", window, cx));
        cards.push(self.render_logs(cx).into_any_element());
        div().id("engine-page").size_full().overflow_y_scroll().flex().flex_col().items_center().track_scroll(&self.page_scroll).child(
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .w(px(widgets::page_width(window, 1100.)))
                .flex_none()
                .p(px(28.))
                .child(widgets::page_header(t, "Engine", "Engine", "llama.cpp runs the models: its state, the hardware it uses and how models load."))
                .child(widgets::card_grid(cards, 2, &[(1, 1); 4], stack)),
        )
    }

    /// llama.cpp's state: the loaded model's status and live numbers.
    fn render_engine(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let i = self.info.clone();
        let (status, color) = self.engine_status();
        let m = &self.metrics;
        let gib = |b: f64| b / 1_073_741_824.0;
        let vram = m["vram"].as_f64().unwrap_or(0.0);
        let vram_total = m["vram_total"].as_f64().filter(|v| *v > 0.0).unwrap_or(i.vram_total as f64);
        let stat = |label: &str, value: String| div().flex().flex_col().gap(px(2.)).min_w(px(0.)).child(div().text_size(px(11.5)).text_color(t.text3).child(label.to_string())).child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(value));
        let loaded = i.state == "ready" || i.state == "starting";
        widgets::card(t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w(px(0.)).child(widgets::section_title(t, "server", "Engine", "llama.cpp's llama-server, managed by Lumen")))
                    .when(loaded, |d| {
                        d.child(widgets::icon_button("unload", "power", "Unload", Kind::Secondary, true, t).tooltip(widgets::tip(vec!["Unload the model".into(), "Frees the VRAM and RAM it uses".into()], t.dark)).on_click(cx.listener(|me, _, _, cx| {
                            let app = me.app.clone();
                            me.run(cx, async move { commands::unload_model(app).await }, |me, _, _| me.refresh_models());
                        })))
                    }),
            )
            // the model's name on a line of its own: next to the title a long one squeezed the title to one letter a line
            .child(
                div()
                    .id("engine-status")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .child(widgets::dot(color, 9.))
                    .child(div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(status.clone()))
                    .tooltip(widgets::tip(vec![status], t.dark)),
            )
            .when(i.state == "starting", |d| d.child(widgets::bar(t, i.progress, t.accent)))
            .when(i.state == "error" || !i.crash.is_empty(), |d| d.child(div().p(px(10.)).rounded(px(8.)).bg(t.surface2).text_size(px(12.5)).text_color(t.bad).child(if i.crash.is_empty() { i.message.clone() } else { format!("{} — {}", i.message, i.crash) })))
            .child(div().h(px(1.)).bg(t.line))
            .child(
                div()
                    .grid()
                    .grid_cols(3)
                    .gap_x(px(12.))
                    .gap_y(px(18.))
                    .child(stat("Speed now", m["tps"].as_f64().filter(|x| *x > 0.0).map(|x| format!("{x:.1} tok/s")).unwrap_or("—".into())))
                    .child(stat("Average speed", m["avg_tps"].as_f64().filter(|x| *x > 0.0).map(|x| format!("{x:.1} tok/s")).unwrap_or("—".into())))
                    .child(stat("Context", if i.n_ctx > 0 { format!("{} tokens", widgets::fmt_ctx(i.n_ctx)) } else { "—".into() }))
                    .child(stat("VRAM", if vram_total > 0.0 { format!("{:.1} / {:.1} GB", gib(vram), gib(vram_total)) } else { "—".into() }))
                    .child(stat("Engine RAM", m["ram"].as_f64().filter(|x| *x > 0.0).map(|x| format!("{:.1} GB", gib(x))).unwrap_or("—".into())))
                    .child(stat("GPU / CPU load", format!("{:.0}% / {:.0}%", m["gpu"].as_f64().unwrap_or(0.0), m["cpu"].as_f64().unwrap_or(0.0)))),
            )
    }

    /// The hardware the engine uses, the backend (which llama.cpp build) and its version.
    fn render_hardware(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let i = self.info.clone();
        let backend = self.settings.backend.clone();
        let runtime = crate::runtime::installed_version(&self.st, &backend).unwrap_or_else(|| "not installed yet".into());
        let backends: Vec<(&str, String)> = if cfg!(target_os = "macos") {
            vec![("metal", "Metal".into()), ("cpu", "CPU".into())]
        } else {
            vec![("vulkan", "Vulkan (any GPU)".into()), ("cuda", "CUDA (NVIDIA)".into()), ("rocm", "ROCm (AMD)".into()), ("cpu", "CPU only".into())]
        };
        let (seg, items) = widgets::segmented("backend", backends, &backend, t);
        let seg = seg.children(items.into_iter().map(|(value, el)| {
            el.on_click(cx.listener(move |me, _, _, cx| {
                if me.settings.backend == value {
                    return;
                }
                me.settings.backend = value.clone();
                me.save_settings(cx);
                me.toast(format!("Backend: {value}. The next model load downloads its llama.cpp build if needed."), false);
                me.info.hw_checked = false;
                cx.notify();
            }))
        }));
        let note = |text: String| div().text_size(px(12.)).text_color(t.text3).child(text);
        widgets::card(t)
            .child(widgets::section_title(t, "chip", "Hardware", fit::hardware_line(&i, &backend)))
            .when(i.gpu_count > 1, |d| d.child(note(format!("{} GPUs share the model's layers (llama.cpp --fit sizes the split to their free VRAM).", i.gpu_count))))
            .when(!i.gpu_devices.is_empty(), |d| d.child(note(format!("Devices used: {} (integrated GPUs next to a discrete card and software renderers are left out)", i.gpu_devices))))
            .when(!i.npu.is_empty(), |d| d.child(note(format!("NPU: {} — detected; llama.cpp runs models on the GPU or CPU, not on NPUs.", i.npu))))
            .child(div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.5)).text_color(t.text2).child("Backend")).child(div().flex().child(seg)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(12.))
                    .text_color(t.text3)
                    .child(format!("llama.cpp {runtime}"))
                    .when_some(self.updates.runtime.clone(), |d, r| {
                        d.child(
                            widgets::button("rt-update", if self.llama_updating { "Updating…".to_string() } else { format!("Update to {r}") }, Kind::Primary, !self.llama_updating, t)
                                .h(px(28.))
                                .on_click(cx.listener(|me, _, _, cx| me.update_llama(cx))),
                        )
                    })
                    .child(widgets::button("open-logs", "Logs folder", Kind::Ghost, true, t).h(px(28.)).on_click(cx.listener(|me, _, _, _| {
                        let _ = commands::open_path(me.st.paths.root.join("logs").to_string_lossy().into_owned());
                    }))),
            )
    }

    /// Downloads the newest llama.cpp build for the backend (Engine page and About).
    pub fn update_llama(&mut self, cx: &mut Context<Self>) {
        if self.llama_updating {
            return;
        }
        self.llama_updating = true;
        let app = self.app.clone();
        self.toast("Downloading llama.cpp… the model keeps running until it is ready.", false);
        cx.notify();
        self.run(cx, async move { commands::update_runtime(app).await }, |me, r, _| match r {
            Ok(v) => {
                me.llama_updating = false;
                me.st.updates.write().runtime = None;
                me.updates = me.st.updates.read().clone();
                me.toast(format!("llama.cpp {v} installed"), false)
            }
            Err(e) => {
                me.llama_updating = false;
                me.toast(e, true)
            }
        });
    }

    fn render_downloads(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let rows: Vec<(String, super::app::Download)> = self.downloads.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        widgets::card(t).child(widgets::section_title(t, "download", "Downloading", "Resumes where it stopped if you cancel or lose the connection")).children(rows.into_iter().map(|(id, d)| {
            let frac = if d.total > 0 { d.done as f32 / d.total as f32 } else { 0.0 };
            let cid = id.clone();
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(div().flex().justify_between().text_size(px(13.)).child(d.label.clone()).child(div().text_color(t.text3).child(if d.total > 0 { format!("{} / {} · {:.0}%", widgets::fmt_bytes(d.done), widgets::fmt_bytes(d.total), frac * 100.0) } else { "starting…".into() })))
                        .child(widgets::bar(t, frac, t.accent)),
                )
                .when(!id.starts_with("pending-"), |d| {
                    d.child(widgets::icon_button(SharedString::from(format!("cancel-{id}")), "x", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Cancel".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                        commands::cancel_download(State(&me.st), cid.clone());
                        cx.notify();
                    })))
                })
        }))
    }

    fn render_installed(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let backend = self.settings.backend.clone();
        let info = self.info.clone();
        let rows: Vec<_> = self.local.iter().map(|m| (m.file.clone(), m.size, m.active, m.vision, m.repo.clone())).collect();
        let mut card = widgets::card(t).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.)).child(div().flex_1().min_w(px(0.)).child(widgets::section_title(t, "layers", "Installed", format!("{} models in {}", rows.len(), self.st.paths.models.display()))))
                .child(widgets::button("open-models", "Open folder", Kind::Ghost, true, t).on_click(cx.listener(|me, _, _, _| {
                    let _ = commands::open_path(me.st.paths.models.to_string_lossy().into_owned());
                }))),
        );
        if rows.is_empty() {
            card = card.child(div().text_size(px(13.)).text_color(t.text3).child("No models yet. Download one from the list below."));
        }
        for (file, size, active, vision, repo) in rows {
            let f = fit::model_fit(size as f64 / 1_073_741_824.0, fit::is_moe(&file), &info, &backend);
            let loading = info.state == "starting" && info.model.as_deref() == Some(file.as_str());
            let (load_file, del_file, vis_file) = (file.clone(), file.clone(), file.clone());
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .p(px(10.))
                    .rounded(px(10.))
                    .when(active, |d| d.bg(t.accent_soft))
                    .child(icon("cube", 18., if active { t.accent } else { t.text3 }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).overflow_hidden().whitespace_nowrap().text_ellipsis().child(file.trim_end_matches(".gguf").to_string()))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(widgets::chip(t, widgets::fmt_bytes(size), t.text3))
                                    .child(fit_chip(t, f))
                                    .when(vision, |d| d.child(widgets::chip(t, "Vision", t.accent)))
                                    .when(active && info.state == "ready", |d| d.child(widgets::chip(t, format!("Active · {} ctx", widgets::fmt_ctx(info.n_ctx)), t.good)))
                                    .when(loading, |d| d.child(widgets::chip(t, "Loading…", t.warn))),
                            ),
                    )
                    .when(!vision && repo.is_some(), |d| {
                        d.child(widgets::button(SharedString::from(format!("vis-{file}")), "Add vision", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Download its image projector".into(), "The model can then read images you attach".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                            let app = me.app.clone();
                            let f = vis_file.clone();
                            me.run(cx, async move { commands::add_vision(app, f).await }, |me, r, _| {
                                match r {
                                    Ok(n) => me.toast(format!("Vision added ({n}); reload the model to use it"), false),
                                    Err(e) => me.toast(e, true),
                                }
                                me.refresh_models();
                            });
                        })))
                    })
                    .when(!active, |d| {
                        d.child(widgets::button(SharedString::from(format!("load-{file}")), "Load", Kind::Primary, !loading, t).on_click(cx.listener(move |me, _, _, cx| {
                            let app = me.app.clone();
                            let f = load_file.clone();
                            // a running reply would lose its server
                            if let Some(o) = &me.open {
                                if o.busy {
                                    me.toast("Wait for the reply to finish first.", true);
                                    return;
                                }
                            }
                            me.run(cx, async move { commands::load_model(app, f).await }, |me, r, _| {
                                if let Err(e) = r {
                                    me.toast(e, true);
                                }
                                me.refresh_models();
                            });
                        })))
                    })
                    .child(widgets::icon_button(SharedString::from(format!("del-{file}")), "trash", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Delete".into()], t.dark)).on_click(cx.listener(move |me, _, _, cx| {
                        me.confirm_delete = Some(("model".into(), del_file.clone()));
                        cx.notify();
                    }))),
            );
        }
        card
    }

    fn render_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let backend = self.settings.backend.clone();
        let catalog = crate::models::catalog();
        let rec = fit::recommend(&catalog, &self.info, &backend).map(|c| c.id);
        let installed: std::collections::HashSet<String> = self.local.iter().map(|m| m.file.clone()).collect();
        let downloading: std::collections::HashSet<String> = self.downloads.values().map(|d| d.label.clone()).collect();
        // as many equal columns as fit (cards at least 290 px), so the rows fill the card edge to edge
        let inner = widgets::page_width(window, 1100.) - 56. - 38.;
        let cols = ((inner + 12.) / (290. + 12.)).floor().max(1.) as u16;
        widgets::card(t)
            .child(widgets::section_title(t, "sparkle", "Recommended models", fit::hardware_line(&self.info, &backend)))
            .child(div().grid().grid_cols(cols).gap(px(12.)).children(catalog.iter().map(|c| {
                let f = fit::model_fit(c.size_gb as f64, c.moe, &self.info, &backend);
                let is_rec = rec == Some(c.id);
                let have = installed.contains(c.file);
                let busy = downloading.contains(c.file);
                let (repo, file) = (c.repo.to_string(), c.file.to_string());
                div()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(14.))
                    .rounded(px(12.))
                    .bg(t.surface2)
                    .border_1()
                    .border_color(if is_rec { t.accent } else { t.line })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(c.name))
                            .when(is_rec, |d| d.child(widgets::chip(t, "Best for this PC", t.accent))),
                    )
                    .child(div().flex().gap(px(6.)).flex_wrap().child(widgets::chip(t, format!("{:.1} GB", c.size_gb), t.text3)).child(widgets::chip(t, c.tag, t.text2)).child(fit_chip(t, f)).when(c.moe, |d| d.child(widgets::chip(t, "MoE", t.glow))).when(c.uncensored, |d| d.child(widgets::chip(t, "Uncensored", t.warn))))
                    .child(div().text_size(px(12.5)).text_color(t.text2).child(c.desc_en))
                    // (the buttons line up at the bottom of each row)
                    .child(div().flex_1())
                    .child(div().flex().child(if have {
                        widgets::button(SharedString::from(format!("cat-{}", c.id)), "Installed", Kind::Secondary, false, t)
                    } else {
                        widgets::icon_button(SharedString::from(format!("cat-{}", c.id)), "download", if busy { "Downloading…" } else { "Download" }, if is_rec { Kind::Primary } else { Kind::Secondary }, !busy, t)
                            .on_click(cx.listener(move |me, _, _, cx| me.start_download(repo.clone(), file.clone(), cx)))
                    }))
            })))
    }

    fn render_hf(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let mut card = widgets::card(t)
            .child(widgets::section_title(t, "search", "Hugging Face", "Any GGUF model: search, pick a repository, pick a file"))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(self.hf_query.field("hf-q", t, window)))
                    .child(widgets::button("hf-go", if self.hf_busy { "Searching…" } else { "Search" }, Kind::Secondary, !self.hf_busy, t).on_click(cx.listener(|me, _, _, cx| me.search_hf(cx)))),
            );
        if let Some((repo, files)) = self.hf_repo.clone() {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(repo.clone()))
                    .child(widgets::button("hf-back", "Back to results", Kind::Ghost, true, t).on_click(cx.listener(|me, _, _, cx| {
                        me.hf_repo = None;
                        cx.notify();
                    }))),
            );
            let backend = self.settings.backend.clone();
            for (i, f) in files.iter().enumerate() {
                let path = f["path"].as_str().unwrap_or_default().to_string();
                let size = f["size"].as_u64().unwrap_or(0);
                let fitness = fit::model_fit(size as f64 / 1_073_741_824.0, fit::is_moe(&path), &self.info, &backend);
                let (r, p) = (repo.clone(), path.clone());
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.)).child(path.clone()))
                        .child(widgets::chip(t, widgets::fmt_bytes(size), t.text3))
                        .child(fit_chip(t, fitness))
                        .child(widgets::icon_button(("hf-dl", i), "download", "", Kind::Secondary, true, t).on_click(cx.listener(move |me, _, _, cx| me.start_download(r.clone(), p.clone(), cx)))),
                );
            }
        } else {
            for (i, r) in self.hf_results.clone().into_iter().enumerate() {
                let id = r["id"].as_str().unwrap_or_default().to_string();
                let hover = t.surface3;
                card = card.child(
                    div()
                        .id(("hf-r", i))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(div().flex_1().text_size(px(13.)).child(id.clone()))
                        .child(div().text_size(px(12.)).text_color(t.text3).child(format!("↓ {}  ♥ {}", widgets::fmt_k(r["downloads"].as_u64().unwrap_or(0)), r["likes"].as_u64().unwrap_or(0))))
                        .on_click(cx.listener(move |me, _, _, cx| {
                            let st = me.st.clone();
                            let repo = id.clone();
                            me.hf_busy = true;
                            me.run(cx, async move { commands::list_repo(State(&st), repo).await }, |me, r, _| {
                                me.hf_busy = false;
                                match r {
                                    Ok(v) => me.hf_repo = Some((v["repo"].as_str().unwrap_or_default().to_string(), v["files"].as_array().cloned().unwrap_or_default())),
                                    Err(e) => me.toast(e, true),
                                }
                            });
                        })),
                );
            }
        }
        card
    }

    fn render_logs(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let open = self.show_logs;
        let lines = if open { commands::get_logs(self.s()) } else { Vec::new() };
        let tail: Vec<String> = lines.iter().rev().take(200).rev().cloned().collect();
        widgets::card(t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().child(widgets::section_title(t, "terminal", "Engine log", "What Lumen and llama-server reported (also in LumenData/logs)")))
                    .when(open, |d| {
                        let all = tail.join("\n");
                        d.child(widgets::icon_button("logs-copy", "copy", "", Kind::Ghost, true, t).tooltip(widgets::tip(vec!["Copy the log".into()], t.dark)).on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(all.clone()))))
                    })
                    .child(widgets::button("logs-toggle", if open { "Hide" } else { "Show" }, Kind::Secondary, true, t).on_click(cx.listener(|me, _, _, cx| {
                        me.show_logs = !me.show_logs;
                        cx.notify();
                    }))),
            )
            .when(open, |d| d.child(div().id("log-lines").max_h(px(320.)).overflow_y_scroll().p(px(10.)).rounded(px(8.)).bg(t.code_bg).font_family(super::theme::MONO).text_size(px(11.5)).text_color(t.text2).children(tail.into_iter().map(|l| div().child(l)))))
    }

    pub fn search_hf(&mut self, cx: &mut Context<Self>) {
        let q = self.hf_query.text.trim().to_string();
        if q.is_empty() {
            return;
        }
        let st = self.st.clone();
        self.hf_busy = true;
        self.hf_repo = None;
        // a pasted repo id or link lists its files directly
        if q.contains('/') {
            self.run(cx, async move { commands::list_repo(State(&st), q).await }, |me, r, _| {
                me.hf_busy = false;
                match r {
                    Ok(v) => me.hf_repo = Some((v["repo"].as_str().unwrap_or_default().to_string(), v["files"].as_array().cloned().unwrap_or_default())),
                    Err(e) => me.toast(e, true),
                }
            });
            return;
        }
        self.run(cx, async move { commands::search_hf(State(&st), q).await }, |me, r, _| {
            me.hf_busy = false;
            match r {
                Ok(v) => me.hf_results = v.as_array().cloned().unwrap_or_default(),
                Err(e) => me.toast(e, true),
            }
        });
    }
}

fn fit_chip(t: super::theme::Theme, f: Fit) -> gpui::Div {
    let color = match f.good() {
        Some(true) => t.good,
        Some(false) => t.bad,
        None => t.warn,
    };
    if f == Fit::Unknown {
        div()
    } else {
        widgets::chip(t, f.label(), color)
    }
}
