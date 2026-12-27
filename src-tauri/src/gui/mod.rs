//! The window: Zed's GPUI, drawn on the GPU, with the system's own title bar (full-size Windows 11 caption
//! buttons and snap layouts). It calls the backend directly (`commands.rs`, the shared `AppState`) and listens
//! to its events (`host::Event`: `chat-event`, `server-status`, `metrics`, `download-progress`…).

pub mod app;
mod chat_view;
pub mod fit;
mod input;
pub mod markdown;
mod models_page;
mod projects;
mod select;
mod settings_page;
pub mod single_instance;
pub mod speech;
pub mod theme;
pub mod widgets;

use gpui::{point, prelude::*, px, size, App, Application, Bounds, DisplayId, TitlebarOptions, Window, WindowBounds, WindowOptions};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::host::{AppHandle, Event};

pub const MIN_WINDOW: [f32; 2] = [960.0, 620.0];

/// Where the window was, in `data/window.json`.
#[derive(serde::Serialize, serde::Deserialize)]
struct Place {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    maximized: bool,
}

fn save_place(dir: &std::path::Path, window: &Window) {
    let (b, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(b) => (b, false),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
    };
    let p = Place { x: b.origin.x.into(), y: b.origin.y.into(), w: b.size.width.into(), h: b.size.height.into(), maximized };
    if let Ok(t) = serde_json::to_string(&p) {
        let _ = std::fs::write(dir.join("window.json"), t);
    }
}

/// The window opens where it was left, if a screen is still there; else in the middle, never bigger than the screen.
fn opening_place(handle: &AppHandle, cx: &App) -> (Option<DisplayId>, WindowBounds) {
    use crate::host::Manager;
    let st = handle.state::<std::sync::Arc<crate::state::AppState>>();
    let saved: Option<Place> = std::fs::read_to_string(st.paths.data.join("window.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
    if let Some(p) = saved.filter(|p| p.w >= 300. && p.h >= 300.) {
        let b = Bounds::new(point(px(p.x), px(p.y)), size(px(p.w), px(p.h)));
        if let Some(d) = cx.displays().into_iter().find(|d| d.bounds().contains(&b.center())) {
            return (Some(d.id()), if p.maximized { WindowBounds::Maximized(b) } else { WindowBounds::Windowed(b) });
        }
    }
    let mut want = size(px(1320.), px(860.));
    if let Some(d) = cx.primary_display() {
        // (room for the taskbar and the title bar)
        want.width = want.width.min(d.bounds().size.width - px(40.)).max(px(MIN_WINDOW[0]));
        want.height = want.height.min(d.bounds().size.height - px(100.)).max(px(MIN_WINDOW[1]));
    }
    (None, WindowBounds::Windowed(Bounds::centered(None, want, cx)))
}

/// Opens the window and runs until it is closed.
pub fn run(handle: AppHandle, events: UnboundedReceiver<Event>) {
    let events = std::cell::RefCell::new(Some(events));
    Application::new().with_assets(widgets::Assets).run(move |cx: &mut App| {
        // Windows has Segoe UI Variable; elsewhere Inter is bundled so the layout looks the same
        #[cfg(not(windows))]
        {
            use std::borrow::Cow;
            let _ = cx.text_system().add_fonts(vec![
                Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Regular.otf").as_slice()),
                Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-SemiBold.otf").as_slice()),
                Cow::Borrowed(include_bytes!("../../assets/fonts/Inter-Bold.otf").as_slice()),
            ]);
        }
        let (display_id, bounds) = opening_place(&handle, cx);
        let rx = events.borrow_mut().take().expect("the window opens once");
        let handle = handle.clone();
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                display_id,
                titlebar: Some(TitlebarOptions { title: Some("Lumen".into()), ..Default::default() }),
                window_min_size: Some(size(px(MIN_WINDOW[0]), px(MIN_WINDOW[1]))),
                app_id: Some("com.akulav.lumen".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| app::Lumen::new(handle, rx, window, cx)),
        );
        if opened.is_err() {
            eprintln!("could not open the window");
            cx.quit();
            return;
        }
        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.activate(true);
    });
}
