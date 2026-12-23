//! Lumen on a phone (Settings → Phone & API): a small web page served by the local API (`api.rs`) with this
//! computer's own chats. The page itself is public; everything under `/lumen/` needs the API key, always, also when
//! the API is open without one on this computer. Reading and writing chats and stopping a reply is all it can do:
//! settings, files and allowing commands stay on the computer.

use serde_json::{json, Value};
use std::sync::Arc;

use crate::chat::{self, SendOpts};
use crate::db::Message;
use crate::host::{AppHandle, Manager};
use crate::state::AppState;

pub const PAGE: &str = include_str!("../assets/phone.html");
/// Scripts and styles only from the page itself, nothing from other sites.
pub const PAGE_HEADERS: &str = "Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src blob: data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-cache\r\n";

pub enum Reply {
    Json(u16, Value),
    File(&'static str, Vec<u8>),
}

fn fail(code: u16, msg: impl std::fmt::Display) -> Reply {
    Reply::Json(code, json!({"error": {"message": msg.to_string()}}))
}

/// This computer's address on the local network (the one the default route uses; nothing is sent).
pub fn lan_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

/// The link for the phone. The key sits after `#`, which browsers never send over the network; the page keeps it.
pub fn link(ip: &str, port: u16, key: &str) -> String {
    format!("https://{ip}:{port}/#key={}", urlencoding::encode(key))
}

/// HTTPS for the address `ip` of this computer, with a certificate Lumen makes itself (iPhones refuse plain http, and
/// the key and the chats are better encrypted). Phones ask once whether to trust it, so it is kept: one per address.
pub fn tls(data: &std::path::Path, ip: std::net::IpAddr) -> anyhow::Result<tokio_rustls::TlsAcceptor> {
    use std::{collections::HashMap, net::IpAddr, sync::OnceLock, time::Duration};
    use tokio_rustls::rustls::{self, pki_types::PrivateKeyDer};
    static MADE: OnceLock<parking_lot::Mutex<HashMap<IpAddr, tokio_rustls::TlsAcceptor>>> = OnceLock::new();
    let mut made = MADE.get_or_init(Default::default).lock();
    if let Some(t) = made.get(&ip) {
        return Ok(t.clone());
    }
    let dir = data.join("https");
    let name = ip.to_string().replace(':', "-");
    let (cert_file, key_file) = (dir.join(format!("{name}.cer")), dir.join(format!("{name}.key")));
    const DAY: u64 = 24 * 3600;
    // (Apple allows at most 825 days)
    let fresh = std::fs::metadata(&cert_file).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() < 780 * DAY));
    let accept = |cert: Vec<u8>, key: Vec<u8>| -> anyhow::Result<tokio_rustls::TlsAcceptor> {
        let key = PrivateKeyDer::try_from(key).map_err(|e| anyhow::anyhow!("{e}"))?;
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions()?.with_no_client_auth().with_single_cert(vec![cert.into()], key)?;
        Ok(Arc::new(config).into())
    };
    let kept = match (fresh, std::fs::read(&cert_file), std::fs::read(&key_file)) {
        (true, Ok(c), Ok(k)) => accept(c, k).ok(),
        _ => None,
    };
    let tls = match kept {
        Some(t) => t,
        None => {
            let pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
            let mut p = rcgen::CertificateParams::new(vec![ip.to_string(), "localhost".into()])?;
            p.distinguished_name.push(rcgen::DnType::CommonName, "Lumen on this computer");
            p.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
            let now = rcgen::date_time_ymd(1970, 1, 1) + std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
            p.not_before = now - Duration::from_secs(DAY);
            p.not_after = now + Duration::from_secs(820 * DAY);
            let cert = p.self_signed(&pair)?.der().to_vec();
            std::fs::create_dir_all(&dir)?;
            std::fs::write(&key_file, pair.serialize_der())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600))?;
            }
            std::fs::write(&cert_file, &cert)?;
            accept(cert, pair.serialize_der())?
        }
    };
    made.insert(ip, tls.clone());
    Ok(tls)
}

/// One request under `/lumen` (the key was already checked).
pub fn route(app: &AppHandle, method: &str, path: &str, body: &[u8]) -> Reply {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let input: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match (method, parts.as_slice()) {
        ("GET", ["state"]) => Reply::Json(200, overview(&state)),
        ("POST", ["chats"]) => match crate::commands::create_chat(crate::host::State(&state), None, None) {
            Ok(c) => Reply::Json(200, json!({"id": c["id"]})),
            Err(e) => fail(500, e),
        },
        ("GET", ["chats", id]) => match state.db.chat(id) {
            Ok(Some(c)) => {
                let messages = state.db.messages(id).unwrap_or_default();
                let busy = state.generations.lock().contains_key(*id);
                let live = state.live.lock().get(*id).cloned().filter(|_| busy);
                let queued: Vec<String> = state.queued.lock().get(*id).map(|q| q.iter().map(|m| m.text.clone()).collect()).unwrap_or_default();
                Reply::Json(200, json!({
                    "id": c.id, "title": c.title, "busy": busy, "items": view(&messages), "queued": queued,
                    "live": live.map(|l| json!({"content": l.content, "thinking": !l.reasoning.is_empty(), "tokens": l.tokens, "tool": l.tool.map(|t| t["name"].clone())})),
                    "asks": busy && !state.approvals.lock().is_empty(),
                }))
            }
            Ok(None) => fail(404, "this chat no longer exists"),
            Err(e) => fail(500, e),
        },
        ("POST", ["chats", id, "send"]) => {
            let text = input["text"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                return fail(400, "the message is empty");
            }
            if !matches!(state.db.chat(id), Ok(Some(_))) {
                return fail(404, "this chat no longer exists");
            }
            let think = input["think"].as_bool().unwrap_or(state.settings.read().thinking);
            let web = input["web"].as_bool().unwrap_or(false);
            let (app, chat_id) = (app.clone(), id.to_string());
            crate::host::async_runtime::spawn(async move {
                // (errors are shown in the chat by chat::send itself)
                let _ = chat::send(app, SendOpts { chat_id, text, think, web, research: false, attachments: vec![], keep: None }).await;
            });
            Reply::Json(200, json!({"ok": true}))
        }
        ("POST", ["chats", id, "stop"]) => {
            chat::stop(&state, id);
            Reply::Json(200, json!({"ok": true}))
        }
        ("GET", ["images", file]) => match image(&state, file) {
            Some((kind, bytes)) => Reply::File(kind, bytes),
            None => fail(404, "no such picture"),
        },
        _ => fail(404, "unknown address"),
    }
}

/// A picture from data/attachments, by its plain file name only.
fn image(state: &AppState, file: &str) -> Option<(&'static str, Vec<u8>)> {
    let (stem, ext) = file.rsplit_once('.')?;
    if stem.is_empty() || !stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let kind = match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    };
    Some((kind, std::fs::read(state.paths.attachments.join(file)).ok()?))
}

fn overview(state: &AppState) -> Value {
    let i = state.info.read().clone();
    let model = i.model.clone().or_else(|| state.settings.read().last_model.clone()).unwrap_or_default().trim_end_matches(".gguf").to_string();
    let status = if !i.image_model.is_empty() {
        format!("Making a picture with {}", i.image_model)
    } else {
        match i.state.as_str() {
            "ready" => "Ready".to_string(),
            "starting" | "runtime" => "Loading the model…".into(),
            "error" => "The engine has a problem: look at the computer".into(),
            _ if model.is_empty() => "No model yet: load one on the computer".into(),
            _ => "Loads with your next message".into(),
        }
    };
    let busy: Vec<String> = state.generations.lock().keys().cloned().collect();
    let chats: Vec<Value> = state
        .db
        .all_chats()
        .unwrap_or_default()
        .into_iter()
        .take(200)
        .map(|c| json!({"title": c.title, "busy": busy.contains(&c.id), "updated": c.updated, "pinned": c.pinned, "project": c.project_id.is_some(), "id": c.id}))
        .collect();
    json!({"model": model, "status": status, "thinking": state.settings.read().thinking, "chats": chats})
}

/// A chat for the small screen: what was said, pictures, and the steps in between as one line.
fn view(messages: &[Message]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let work = |out: &mut Vec<Value>, steps: u64, secs: u64| match out.last_mut().filter(|v| v["k"] == "work") {
        Some(w) => {
            w["steps"] = json!(w["steps"].as_u64().unwrap_or(0) + steps);
            w["secs"] = json!(w["secs"].as_u64().unwrap_or(0) + secs);
        }
        None => out.push(json!({"k": "work", "steps": steps, "secs": secs})),
    };
    for m in messages {
        let files = |v: &Value| -> Vec<Value> { v.as_array().into_iter().flatten().filter_map(|i| i["file"].as_str().map(|f| json!(f))).collect() };
        match m.role.as_str() {
            "user" => out.push(json!({"k": "user", "id": m.id, "text": m.content, "images": files(&m.meta["images"])})),
            "assistant" => {
                if !m.reasoning.trim().is_empty() {
                    work(&mut out, 0, m.meta["think_s"].as_u64().unwrap_or(0));
                }
                if !m.content.trim().is_empty() {
                    out.push(json!({"k": "text", "id": m.id, "text": m.content}));
                }
            }
            "tool" if m.meta["display"]["kind"] == "image" => out.push(json!({"k": "images", "id": m.id, "images": files(&m.meta["display"]["images"])})),
            "tool" => work(&mut out, 1, 0),
            "event" if m.meta["kind"] == "error" => out.push(json!({"k": "error", "id": m.id, "text": crate::server::brief(m.meta["error"].as_str().unwrap_or(""))})),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_for_the_phone() {
        let m = |role: &str, content: &str, reasoning: &str, meta: Value| Message { id: "i".into(), chat_id: "c".into(), seq: 1, role: role.into(), content: content.into(), reasoning: reasoning.into(), meta, compressed: false, created: 0 };
        let v = view(&[
            m("user", "Check it", "", json!({"prompt_content": "Check it\n<retrieved_context>secret"})),
            m("assistant", "", "hm", json!({"think_s": 4})),
            m("tool", "a long file", "", json!({"name": "read_file"})),
            m("assistant", "Done", "so", json!({"think_s": 2})),
            m("tool", "", "", json!({"display": {"kind": "image", "images": [{"file": "a.png"}]}})),
            m("event", "", "", json!({"kind": "error", "error": "no memory"})),
        ]);
        let kinds: Vec<&str> = v.iter().map(|x| x["k"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["user", "work", "text", "images", "error"]);
        assert_eq!((v[1]["steps"].as_u64(), v[1]["secs"].as_u64()), (Some(1), Some(6)));
        assert_eq!(v[3]["images"][0], "a.png");
        let all = json!(v).to_string();
        assert!(!all.contains("secret") && !all.contains("a long file"), "file contents stay on the computer");
    }

    #[test]
    fn pictures_only_from_their_folder() {
        let state = AppState::new().unwrap();
        for bad in ["../settings.json", "..\\..\\x.png", "C:x.png", ".png", "a/b.png", "lumen.db", "%2e%2e.png"] {
            assert!(image(&state, bad).is_none(), "{bad}");
        }
        assert_eq!(link("192.168.1.5", 8080, "a b"), "https://192.168.1.5:8080/#key=a%20b");
    }
}
