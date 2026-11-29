//! What the backend used from Tauri, without Tauri: an `AppHandle` that hands out the shared `AppState` and sends
//! events to the window (`Emitter::emit`, the same event names and JSON payloads the old web UI listened to), a
//! `State` wrapper, and the tokio runtime the backend's tasks run on (`async_runtime`). The GPUI window
//! (`gui/`) receives the events from the channel and calls the backend's functions (`commands.rs`) directly.

use std::any::Any;
use std::ops::Deref;
use std::sync::Arc;

use serde::Serialize;
use tokio::sync::mpsc::UnboundedSender;

/// One backend → window event: its name (`chat-event`, `metrics`, `server-status`…) and JSON payload.
#[derive(Debug, Clone)]
pub struct Event {
    pub name: String,
    pub payload: serde_json::Value,
}

struct Inner {
    state: Box<dyn Any + Send + Sync>,
    events: UnboundedSender<Event>,
}

#[derive(Clone)]
pub struct AppHandle {
    inner: Arc<Inner>,
}

pub struct PackageInfo {
    pub version: &'static str,
}

impl AppHandle {
    pub fn new<T: Send + Sync + 'static>(state: T, events: UnboundedSender<Event>) -> Self {
        Self { inner: Arc::new(Inner { state: Box::new(state), events }) }
    }

    pub fn package_info(&self) -> PackageInfo {
        PackageInfo { version: env!("CARGO_PKG_VERSION") }
    }

    /// End the program (callers have already stopped the child processes).
    pub fn exit(&self, code: i32) {
        std::process::exit(code);
    }
}

/// `app.state::<Arc<AppState>>()`
pub trait Manager {
    fn state<T: Send + Sync + 'static>(&self) -> State<'_, T>;
}

impl Manager for AppHandle {
    fn state<T: Send + Sync + 'static>(&self) -> State<'_, T> {
        State(self.inner.state.downcast_ref::<T>().expect("the app state has this type"))
    }
}

/// `app.emit("event", payload)`
pub trait Emitter {
    fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) -> Result<(), String>;
}

impl Emitter for AppHandle {
    fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) -> Result<(), String> {
        let payload = serde_json::to_value(payload).map_err(|e| e.to_string())?;
        self.inner.events.send(Event { name: event.to_string(), payload }).map_err(|_| "the window is gone".to_string())
    }
}

/// A borrowed piece of the app state (what each command in commands.rs takes).
pub struct State<'a, T>(pub &'a T);

impl<'a, T> State<'a, T> {
    pub fn inner(&self) -> &'a T {
        self.0
    }
}

impl<T> Deref for State<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}

impl<T> Clone for State<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for State<'_, T> {}

/// The tokio runtime every backend task runs on (started once, multi-threaded).
pub mod async_runtime {
    use std::future::Future;
    use std::sync::OnceLock;

    pub type JoinHandle<T> = tokio::task::JoinHandle<T>;

    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

    pub fn runtime() -> &'static tokio::runtime::Runtime {
        RT.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("lumen-rt").build().expect("tokio runtime")
        })
    }

    pub fn spawn<F>(f: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        runtime().spawn(f)
    }

    /// Run a future to completion from a thread that is not one of the runtime's.
    pub fn block_on<F: Future>(f: F) -> F::Output {
        match tokio::runtime::Handle::try_current() {
            Ok(h) => tokio::task::block_in_place(|| h.block_on(f)),
            Err(_) => runtime().block_on(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_and_events() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let app = AppHandle::new(Arc::new(41u32), tx);
        assert_eq!(**app.state::<Arc<u32>>().inner() + 1, 42);
        app.emit("metrics", serde_json::json!({"ram": 1})).unwrap();
        let e = rx.try_recv().unwrap();
        assert_eq!((e.name.as_str(), e.payload["ram"].as_i64()), ("metrics", Some(1)));
        assert_eq!(async_runtime::block_on(async { 7 }), 7);
    }
}
