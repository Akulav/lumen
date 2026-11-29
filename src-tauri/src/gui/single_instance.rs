//! One Lumen at a time: the running copy listens on a loopback port (written to `LumenData/instance.port`); a
//! second start connects to it, which brings the running window to the front, and then ends.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

use crate::host::{AppHandle, Emitter};

const HELLO: &[u8] = b"lumen-show\n";

/// None: another Lumen is running (and was asked to show itself). Some: this one is the first; pass the
/// listener to `serve`.
pub fn acquire(root: &Path) -> Option<Option<TcpListener>> {
    let file = root.join("instance.port");
    if let Some(port) = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse::<u16>().ok()) {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        if let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(400)) {
            let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
            if s.write_all(HELLO).is_ok() {
                // (only a Lumen answers; some other program on a reused port doesn't count)
                let mut ack = [0u8; 2];
                if s.read_exact(&mut ack).is_ok() && &ack == b"ok" {
                    return None;
                }
            }
        }
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok();
    if let Some(l) = &listener {
        if let Ok(a) = l.local_addr() {
            let _ = std::fs::write(&file, a.port().to_string());
        }
    }
    Some(listener)
}

/// Answers later starts: each one becomes a `show-window` event for the window.
pub fn serve(listener: Option<TcpListener>, app: AppHandle) {
    let Some(listener) = listener else { return };
    std::thread::Builder::new()
        .name("lumen-instance".into())
        .spawn(move || {
            for mut s in listener.incoming().flatten() {
                let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
                let mut buf = [0u8; HELLO.len()];
                if s.read_exact(&mut buf).is_ok() && buf == HELLO {
                    let _ = s.write_all(b"ok");
                    let _ = app.emit("show-window", serde_json::Value::Null);
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    #[test]
    fn second_start_reaches_the_first() {
        let dir = std::env::temp_dir().join(format!("lumen-si-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = super::acquire(&dir).expect("first start runs");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        super::serve(first, crate::host::AppHandle::new((), tx));
        assert!(super::acquire(&dir).is_none(), "the second start hands over");
        let ev = rx.blocking_recv().unwrap();
        assert_eq!(ev.name, "show-window");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
