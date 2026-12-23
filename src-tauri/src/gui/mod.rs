//! The window: Zed's GPUI, drawn on the GPU, with the system's own title bar (full-size Windows 11 caption
//! buttons and snap layouts). It calls the backend directly (`commands.rs`, the shared `AppState`) and listens
//! to its events (`host::Event`: `chat-event`, `server-status`, `metrics`, `download-progress`…).

pub mod app;
mod chat_view;
pub mod fit;
pub mod markdown;
mod models_page;
mod projects;
mod select;
mod settings_page;
pub mod single_instance;
pub mod speech;
pub mod theme;
pub mod widgets;

use gpui::{prelude::*, px, size, App, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::host::{AppHandle, Event};

pub const MIN_WINDOW: [f32; 2] = [960.0, 620.0];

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
        let bounds = Bounds::centered(None, size(px(1320.), px(860.)), cx);
        let rx = events.borrow_mut().take().expect("the window opens once");
        let handle = handle.clone();
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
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
