//! Lumen in a browser (Settings → Phone & API): the web page in `assets/web`, served by the local API (`api.rs`), for a
//! phone or another computer. The page itself is public; everything under `/lumen/` needs the API key, always, also
//! when the API is open without one on this computer. It reads and writes chats and picks the model; settings, files
//! on this computer stay here, and file contents and thinking are never sent. A command that waits for the user's OK is
//! shown with its text and can be answered from there (`asking`, `answer`).

use serde_json::{json, Value};
use std::sync::Arc;

use crate::chat;
use crate::commands;
use crate::db::Message;
use crate::host::{AppHandle, Emitter, Manager};
use crate::state::AppState;

/// The page's own files. They hold no data, so they are served without the key.
pub fn page(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "" => ("text/html; charset=utf-8", include_bytes!("../assets/web/index.html").as_slice()),
        "/app.css" => ("text/css; charset=utf-8", include_bytes!("../assets/web/app.css")),
        "/app.js" => ("text/javascript; charset=utf-8", include_bytes!("../assets/web/app.js")),
        "/logo.png" => ("image/png", include_bytes!("../assets/logo.png")),
        _ => return None,
    })
}

/// Scripts and styles only from the page itself, nothing from other sites.
pub const PAGE_HEADERS: &str = "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob: data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-cache\r\n";

pub enum Reply {
    Json(u16, Value),
    File(&'static str, Vec<u8>),
    /// goes on until the page is closed (`api.rs` asks for the next line ten times a second)
    Stream(Next),
}

pub enum Tick {
    Nothing,
    Line(Value),
    End,
}

pub type Next = Box<dyn FnMut() -> Tick + Send>;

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

/// Whether the firewall lets other devices reach this program (None: it can't be told). Asked at most every 3 s.
pub fn reachable() -> Option<bool> {
    use std::time::{Duration, Instant};
    static LAST: parking_lot::Mutex<Option<(Instant, Option<bool>)>> = parking_lot::Mutex::new(None);
    let mut last = LAST.lock();
    match *last {
        Some((at, r)) if at.elapsed() < Duration::from_secs(3) => r,
        _ => {
            let r = crate::platform::firewall_allows();
            *last = Some((Instant::now(), r));
            r
        }
    }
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
    let st = crate::host::State(&state);
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let input: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    // something the window shows too was changed from here
    let changed = |r: Result<(), String>| match r {
        Ok(()) => {
            let _ = app.emit("chats-changed", json!({}));
            Reply::Json(200, json!({"ok": true}))
        }
        Err(e) => fail(409, e),
    };
    if let ["chats", id, ..] = parts.as_slice() {
        match state.db.chat(id) {
            Ok(Some(_)) => {}
            Ok(None) => return fail(404, "this chat no longer exists"),
            Err(e) => return fail(500, e),
        }
    }
    let think = input["think"].as_bool().unwrap_or(state.settings.read().thinking);
    let web = input["web"].as_bool().unwrap_or(false);
    match (method, parts.as_slice()) {
        ("GET", ["state"]) => Reply::Json(200, overview(&state)),
        ("POST", ["search"]) => match commands::search_chats(st, input["text"].as_str().unwrap_or("").trim().to_string()) {
            Ok(ids) => Reply::Json(200, json!({"ids": ids})),
            Err(e) => fail(500, e),
        },
        ("POST", ["model"]) => {
            let file = input["file"].as_str().unwrap_or("").to_string();
            if !crate::models::local_models(&state).iter().any(|m| m.file == file) {
                return fail(404, "this model is not on the computer");
            }
            if !state.generations.lock().is_empty() {
                return fail(409, "A reply is still running. Stop it or wait for it, then switch the model.");
            }
            let app = app.clone();
            crate::host::async_runtime::spawn(async move {
                let _ = commands::load_model(app, file).await; // (the status says how it went)
            });
            Reply::Json(200, json!({"ok": true}))
        }
        ("POST", ["chats"]) => {
            let project = input["project"].as_str().map(str::to_string);
            if project.as_ref().is_some_and(|p| !matches!(state.db.project(p), Ok(Some(_)))) {
                return fail(404, "this project no longer exists");
            }
            match commands::create_chat(st, project, None) {
                Ok(c) => {
                    let _ = app.emit("chats-changed", json!({}));
                    Reply::Json(200, json!({"id": c["id"]}))
                }
                Err(e) => fail(500, e),
            }
        }
        ("GET", ["chats", id]) => match state.db.chat(id) {
            Ok(Some(c)) => {
                let messages = state.db.messages(id).unwrap_or_default();
                let busy = state.generations.lock().contains_key(*id);
                let queued: Vec<String> = state.queued.lock().get(*id).map(|q| q.iter().map(|m| m.text.clone()).collect()).unwrap_or_default();
                let project = state.db.chat_project(&c).ok().flatten().map(|p| p.name);
                Reply::Json(200, json!({
                    "id": c.id, "title": c.title, "pinned": c.pinned, "project": project, "busy": busy, "ask": asking(&state, id), "items": view(&messages), "queued": queued,
                    "used": c.ctx_used, "room": chat::known_budget(&state, &c),
                }))
            }
            _ => fail(404, "this chat no longer exists"),
        },
        ("GET", ["chats", id, "live"]) => Reply::Stream(live(state.clone(), id.to_string())),
        ("POST", ["chats", id, "send"]) => {
            let text = input["text"].as_str().unwrap_or("").trim().to_string();
            // (only files the page itself sends along: never a path on this computer)
            let attachments: Vec<chat::Attachment> = input["files"]
                .as_array()
                .into_iter()
                .flatten()
                .take(10)
                .filter_map(|f| Some(chat::Attachment { name: f["name"].as_str()?.chars().take(200).collect(), path: None, data: Some(f["data"].as_str().filter(|d| d.starts_with("data:"))?.to_string()) }))
                .collect();
            if text.is_empty() && attachments.is_empty() {
                return fail(400, "the message is empty");
            }
            let research = input["research"].as_bool().unwrap_or(false);
            commands::send_message(app.clone(), id.to_string(), text, think, web, research, Some(attachments), false);
            Reply::Json(200, json!({"ok": true}))
        }
        ("POST", ["chats", id, "confirm"]) => answer(st, id, &input),
        ("POST", ["chats", id, "stop"]) => {
            chat::stop(&state, id);
            Reply::Json(200, json!({"ok": true}))
        }
        // write a question again (or, without a text, only its answer)
        ("POST", ["chats", id, "again"]) => {
            let msgs = state.db.messages(id).unwrap_or_default();
            let wanted = input["message"].as_str();
            let Some(m) = msgs.iter().rev().find(|m| m.role == "user" && wanted.is_none_or(|w| w == m.id)) else {
                return fail(404, "this message no longer exists");
            };
            let text = input["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(&m.content).to_string();
            let r = commands::edit_and_resend(app.clone(), st, id.to_string(), m.id.clone(), text, think, web);
            if r.is_ok() {
                let _ = app.emit("chat-cut", json!({"chat_id": id, "seq": m.seq}));
            }
            changed(r)
        }
        ("POST", ["chats", id, "rename"]) => match input["title"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => changed(commands::rename_chat(st, id.to_string(), t.chars().take(120).collect())),
            None => fail(400, "the name is empty"),
        },
        ("POST", ["chats", id, "pin"]) => changed(commands::pin_chat(st, id.to_string(), input["pinned"].as_bool().unwrap_or(true))),
        ("POST", ["chats", id, "delete"]) => changed(commands::delete_chat(st, id.to_string())),
        ("GET", ["images", file]) => match image(&state, file) {
            Some((kind, bytes)) => Reply::File(kind, bytes),
            None => fail(404, "no such picture"),
        },
        _ => fail(404, "unknown address"),
    }
}

/// The command or tool call of a chat that waits for the user's OK.
fn asking(state: &AppState, chat: &str) -> Option<Value> {
    let all = state.approvals.lock();
    let (id, a) = all.iter().find(|(_, a)| a.chat_id == chat)?;
    // (only the folder's name: paths on this computer stay here)
    let folder = a.cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    Some(json!({"id": id, "text": a.question(), "command": a.command, "folder": folder}))
}

/// Answers it: exactly the question that was shown, in its own chat, and only once.
fn answer(state: crate::host::State<Arc<AppState>>, chat: &str, input: &Value) -> Reply {
    let decision = input["decision"].as_str().unwrap_or("");
    if !matches!(decision, "allow" | "always" | "deny") {
        return fail(400, "`decision` is allow, always or deny");
    }
    let id = input["ask"].as_str().unwrap_or("");
    if state.approvals.lock().get(id).is_none_or(|a| a.chat_id != chat) {
        return fail(409, "This question is no longer waiting: it was answered or the reply was stopped.");
    }
    state.log(format!("[api] a command was answered from another device: {decision}"));
    if !commands::confirm_tool(state, id.to_string(), decision.to_string()) {
        return fail(409, "This question is no longer waiting: it was answered or the reply was stopped.");
    }
    Reply::Json(200, json!({"ok": true}))
}

/// What a page that shows a chat needs to know as it happens: that something was stored (`rev`: it asks for the chat
/// again) and the reply being written, piece by piece.
fn live(state: Arc<AppState>, id: String) -> Next {
    let key = state.settings.read().api_key.clone();
    let (mut last, mut reply, mut sent) = (Value::Null, String::new(), 0usize);
    Box::new(move || {
        {
            // (the key was changed or the access turned off: open pages end too)
            let s = state.settings.read();
            if !s.api_enabled || s.api_key != key {
                return Tick::End;
            }
        }
        let busy = state.generations.lock().contains_key(&id);
        let waiting = state.queued.lock().get(&id).map(Vec::len).unwrap_or(0);
        let mut line = json!({"rev": format!("{}-{waiting}-{busy}", state.db.changes()), "busy": busy, "asks": false});
        if let Some(ask) = asking(&state, &id).filter(|_| busy) {
            line["asks"] = json!(true);
            line["ask"] = ask;
        }
        if !matches!(state.info.read().state.as_str(), "ready" | "stopped" | "error") {
            line["loading"] = json!(true);
        }
        let mut add = None;
        if let Some(l) = state.live.lock().get(&id).filter(|_| busy) {
            line["thinking"] = json!(!l.reasoning.is_empty() && l.content.is_empty());
            if let Some(t) = &l.tool {
                line["tool"] = json!({"name": t["name"], "label": t["label"], "frac": t["frac"]});
            }
            if reply != l.temp_id || l.content.len() < sent {
                reply = l.temp_id.clone();
                sent = 0;
                line["from"] = json!(reply);
            }
            line["reply"] = json!(reply);
            if l.content.len() > sent {
                add = Some(l.content[sent..].to_string());
                sent = l.content.len();
            }
        }
        // ("from": this is the start of the reply, whatever was shown before)
        let start = line.as_object_mut().and_then(|o| o.remove("from")).is_some();
        if line == last && add.is_none() && !start {
            return Tick::Nothing;
        }
        last = line.clone();
        if start {
            line["start"] = json!(true);
        }
        if let Some(a) = add {
            line["add"] = json!(a);
        }
        Tick::Line(line)
    })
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
    let asks: Vec<String> = state.approvals.lock().values().map(|a| a.chat_id.clone()).collect();
    let chats: Vec<Value> = state
        .db
        .all_chats()
        .unwrap_or_default()
        .into_iter()
        .take(1000)
        .map(|c| json!({"title": c.title, "busy": busy.contains(&c.id), "asks": asks.contains(&c.id), "updated": c.updated, "pinned": c.pinned, "project": c.project_id, "id": c.id}))
        .collect();
    let models: Vec<Value> = crate::models::local_models(state).into_iter().map(|m| json!({"file": m.file, "size": m.size, "active": m.active && i.state == "ready", "vision": m.vision})).collect();
    let projects: Vec<Value> = state.db.projects().unwrap_or_default().into_iter().map(|p| json!({"id": p.id, "name": p.name})).collect();
    let led = if !i.image_model.is_empty() { "busy" } else { match i.state.as_str() { "ready" => "ready", "starting" | "runtime" => "busy", "error" => "error", _ => "idle" } };
    json!({
        "model": model, "status": status, "led": led, "thinking": state.settings.read().thinking, "vision": chat::can_see(state),
        "chats": chats, "models": models, "projects": projects, "version": env!("CARGO_PKG_VERSION"),
    })
}

/// A chat for the page: what was said, pictures, and the steps in between (their names only).
fn view(messages: &[Message]) -> Vec<Value> {
    fn work(out: &mut Vec<Value>, tool: Option<&Value>, secs: u64) {
        if out.last().is_none_or(|v| v["k"] != "work") {
            out.push(json!({"k": "work", "tools": [], "secs": 0}));
        }
        if let Some(w) = out.last_mut() {
            w["secs"] = json!(w["secs"].as_u64().unwrap_or(0) + secs);
            if let (Some(t), Some(list)) = (tool, w["tools"].as_array_mut()) {
                list.push(t.clone());
            }
        }
    }
    let mut out: Vec<Value> = Vec::new();
    for m in messages {
        let pick = |v: &Value, keys: &[&str]| -> Vec<Value> {
            v.as_array().into_iter().flatten().map(|i| Value::Object(keys.iter().map(|k| (k.to_string(), i[*k].clone())).collect())).collect()
        };
        match m.role.as_str() {
            "user" => out.push(json!({"k": "user", "id": m.id, "text": m.content, "images": pick(&m.meta["images"], &["file", "name"]), "files": pick(&m.meta["files"], &["name"])})),
            "assistant" => {
                if !m.reasoning.trim().is_empty() {
                    work(&mut out, None, m.meta["think_s"].as_u64().unwrap_or(0));
                }
                if !m.content.trim().is_empty() {
                    out.push(json!({"k": "text", "id": m.id, "text": m.content}));
                }
            }
            "tool" if m.meta["display"]["kind"] == "image" => {
                let d = &m.meta["display"];
                out.push(json!({"k": "images", "id": m.id, "model": d["model"], "images": pick(&d["images"], &["file", "name", "width", "height", "seed", "prompt", "negative"])}))
            }
            "tool" => work(&mut out, Some(&m.meta["name"]), 0),
            "event" => match (m.meta["kind"].as_str(), m.meta["state"].as_str()) {
                (Some("error"), _) => out.push(json!({"k": "error", "id": m.id, "unsent": m.meta["unsent"] == true, "text": crate::server::brief(m.meta["error"].as_str().unwrap_or(""))})),
                (Some("compress"), Some("running")) => out.push(json!({"k": "note", "text": "Summarizing earlier messages to make room…"})),
                (Some("compress"), Some("done")) => out.push(json!({"k": "note", "text": "Earlier messages were summarized to make room"})),
                (Some("research"), state) => {
                    let step = m.meta["steps"].as_array().and_then(|s| s.last()).map(|s| s["text"].clone());
                    out.push(json!({"k": "research", "state": state, "progress": m.meta["progress"], "step": step, "sources": m.meta["sources"].as_array().map(Vec::len)}))
                }
                _ => {}
            },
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
        assert_eq!((&v[1]["tools"], v[1]["secs"].as_u64()), (&json!(["read_file"]), Some(6)));
        assert_eq!(v[3]["images"][0]["file"], "a.png");
        let all = json!(v).to_string();
        assert!(!all.contains("secret") && !all.contains("a long file"), "file contents stay on the computer");
    }

    #[test]
    fn a_question_is_answered_once_and_in_its_own_chat() {
        let state = Arc::new(AppState::new().unwrap());
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let ask = crate::state::Approval { chat_id: "c1".into(), scope: "run".into(), command: "npm test".into(), cwd: "C:\\Users\\me\\shop".into(), answer: tx };
        state.approvals.lock().insert("q1".into(), ask);
        assert!(asking(&state, "c2").is_none());
        assert_eq!(asking(&state, "c1").unwrap(), json!({"id": "q1", "text": "The model wants to run a command", "command": "npm test", "folder": "shop"}));
        let code = |chat: &str, body: Value| match answer(crate::host::State(&state), chat, &body) {
            Reply::Json(c, _) => c,
            _ => 0,
        };
        assert_eq!(code("c2", json!({"ask": "q1", "decision": "allow"})), 409);
        assert_eq!(code("c1", json!({"ask": "q1", "decision": "yes"})), 400);
        assert_eq!(code("c1", json!({"decision": "allow"})), 409);
        assert!(rx.try_recv().is_err(), "nothing ran so far");
        assert_eq!(code("c1", json!({"ask": "q1", "decision": "allow"})), 200);
        assert_eq!(rx.try_recv().unwrap(), "allow");
        assert_eq!(code("c1", json!({"ask": "q1", "decision": "allow"})), 409);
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
