//! Local OpenAI-compatible API (Settings → Local API, off by default): other programs on this PC – editor
//! plugins, scripts, apps that speak the OpenAI protocol – use the model Lumen has loaded through
//! `http://127.0.0.1:<port>/v1`. A small HTTP/1.1 proxy in front of llama-server: it adds llama-server's
//! private key, loads the last model when none is loaded, and streams the answer back as it comes.
//! Only this PC can reach it unless "network access" is on, which requires a key.
//!
//! Routes: `GET /v1/models`, `POST /v1/chat/completions`, `/v1/completions`, `/v1/embeddings` (also
//! without `/v1`), `GET /health`. `GET /` is Lumen for a phone's browser, with its data under `/lumen/`
//! (phone.rs; always needs the key). No CORS headers: other web pages can't read its answers.

use anyhow::Result;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use crate::host::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use futures_util::future::BoxFuture;
use tokio::net::TcpListener;

use crate::state::AppState;

const MAX_HEADERS: usize = 64 * 1024;
const MAX_BODY: usize = 64 << 20;

/// (Re)starts the server from the settings; stops it when it is off. The window reads the result with
/// `api_status`.
pub fn restart(app: &AppHandle) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    if let Some(h) = state.api.lock().take() {
        h.abort();
    }
    let (on, port, key, lan) = {
        let s = state.settings.read();
        (s.api_enabled, s.api_port, s.api_key.trim().to_string(), s.api_lan)
    };
    if !on {
        *state.api_status.write() = String::new();
        return;
    }
    if lan && key.is_empty() {
        *state.api_status.write() = "error: network access needs a key".into();
        return;
    }
    let app = app.clone();
    let task = crate::host::async_runtime::spawn(async move {
        let state = app.state::<Arc<AppState>>().inner().clone();
        let addr = if lan { format!("0.0.0.0:{port}") } else { format!("127.0.0.1:{port}") };
        // (the server this one replaces may hold the port a moment longer)
        let mut bound = TcpListener::bind(&addr).await;
        for _ in 0..10 {
            if bound.is_ok() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            bound = TcpListener::bind(&addr).await;
        }
        let listener = match bound {
            Ok(l) => l,
            Err(e) => {
                state.log(format!("[api] can't listen on {addr}: {e}"));
                *state.api_status.write() = format!("error: port {port} can't be used, another program probably has it. Choose another port below.");
                return;
            }
        };
        state.log(format!("[api] OpenAI-compatible API on http://{addr}/v1"));
        *state.api_status.write() = format!("http://127.0.0.1:{port}/v1");
        let backend = Arc::new(Lumen(app.clone()));
        loop {
            let Ok((mut sock, peer)) = listener.accept().await else {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await; // (don't spin when out of sockets)
                continue;
            };
            let (state, backend, key, app) = (state.clone(), backend.clone(), key.clone(), app.clone());
            tokio::spawn(async move {
                // http and https on the same port: a TLS connection starts with byte 22
                let mut first = [0u8; 1];
                let wait = std::time::Duration::from_secs(20);
                if !matches!(tokio::time::timeout(wait, sock.peek(&mut first)).await, Ok(Ok(1))) {
                    return;
                }
                let peer_ip = peer.ip();
                let seen = |ok: bool| {
                    if !peer_ip.is_loopback() {
                        *state.api_seen.write() = Some((peer_ip.to_string(), crate::state::now_ms(), ok));
                        let _ = app.emit("api-seen", json!({}));
                    }
                };
                let done = if first[0] == 22 {
                    let tls = sock.local_addr().map_err(anyhow::Error::from).and_then(|a| crate::phone::tls(&state.paths.data, a.ip()));
                    match tls {
                        // (a phone that refuses the certificate hangs up here, that is no error of ours)
                        Ok(tls) => match tokio::time::timeout(wait, tls.accept(sock)).await {
                            Ok(Ok(mut sock)) => {
                                seen(true);
                                let done = handle(&mut sock, &key, &state.local, &*backend).await;
                                let _ = sock.shutdown().await;
                                done
                            }
                            Ok(Err(e)) => {
                                seen(false);
                                return state.log(format!("[api] {peer}: no encrypted connection ({e})"));
                            }
                            Err(_) => return,
                        },
                        Err(e) => Err(e),
                    }
                } else {
                    seen(true);
                    handle(&mut sock, &key, &state.local, &*backend).await
                };
                match done {
                    // what programs asked for: without it nobody can tell why an app doesn't connect
                    Ok(Some((what, code))) => {
                        state.log(format!("[api] {} {what} -> {code}", peer.ip()));
                        *state.api_last.write() = Some((peer.ip().to_string(), what, code, crate::state::now_ms()));
                        let _ = app.emit("api-seen", json!({}));
                    }
                    Ok(None) => {}
                    Err(e) => state.log(format!("[api] {peer}: {e}")),
                }
            });
        }
    });
    *state.api.lock() = Some(task);
}

/// Requests of other programs that use the chat model right now.
static IN_USE: AtomicUsize = AtomicUsize::new(0);

/// Whether another program is using the chat model (it is not unloaded for being idle then).
pub fn in_use() -> bool {
    IN_USE.load(Ordering::SeqCst) > 0
}

struct InUse;
impl InUse {
    fn new() -> Self {
        IN_USE.fetch_add(1, Ordering::SeqCst);
        InUse
    }
}
impl Drop for InUse {
    fn drop(&mut self) {
        IN_USE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The model server a request goes to, held while the request runs.
struct Lease {
    base: String,
    _in_use: Option<InUse>,
}

/// An HTTP status and what to say.
type Refused = (u16, String);

/// What the HTTP part needs from Lumen (the tests bring their own).
trait Backend: Send + Sync {
    fn models(&self) -> Vec<Value>;
    fn touch(&self);
    fn phone(&self, method: &str, path: &str, body: &[u8]) -> crate::phone::Reply;
    /// The server for `path` with the model called `model` (or any, when that is none of the installed ones).
    fn upstream<'a>(&'a self, path: &'a str, model: &'a str) -> BoxFuture<'a, Result<Lease, Refused>>;
    fn images<'a>(&'a self, request: &'a Value, cancel: &'a AtomicBool) -> BoxFuture<'a, Result<Value, Refused>>;
}

struct Lumen(AppHandle);

impl Lumen {
    fn state(&self) -> Arc<AppState> {
        self.0.state::<Arc<AppState>>().inner().clone()
    }
}

impl Backend for Lumen {
    fn models(&self) -> Vec<Value> {
        let state = self.state();
        let first = state.info.read().model.clone().or_else(|| state.settings.read().last_model.clone());
        let mut list = crate::models::local_models(&state);
        // (the one in use first: many apps take the first of the list)
        list.sort_by_key(|m| Some(&m.file) != first.as_ref());
        list.into_iter().map(|m| json!({"id": m.file, "object": "model", "owned_by": "lumen", "created": m.modified / 1000})).collect()
    }

    fn touch(&self) {
        self.state().touch()
    }

    fn phone(&self, method: &str, path: &str, body: &[u8]) -> crate::phone::Reply {
        crate::phone::route(&self.0, method, path, body)
    }

    fn upstream<'a>(&'a self, path: &'a str, model: &'a str) -> BoxFuture<'a, Result<Lease, Refused>> {
        Box::pin(async move {
            if path == "/embeddings" {
                let port = crate::server::ensure_embed(&self.0).await.map_err(|e| (503, crate::server::brief(&e.to_string())))?;
                return Ok(Lease { base: format!("http://127.0.0.1:{port}"), _in_use: None });
            }
            ensure_model(&self.0, model).await
        })
    }

    fn images<'a>(&'a self, request: &'a Value, cancel: &'a AtomicBool) -> BoxFuture<'a, Result<Value, Refused>> {
        Box::pin(paint(&self.0, request, cancel))
    }
}

/// The installed model an app means: its file name, with or without `.gguf`, a folder in front, or other capitals.
fn find_model<'a>(files: &'a [String], name: &str) -> Option<&'a String> {
    let plain = |s: &str| s.rsplit('/').next().unwrap_or(s).trim().to_lowercase().trim_end_matches(".gguf").to_string();
    let wanted = plain(name);
    files.iter().find(|f| !wanted.is_empty() && plain(f) == wanted)
}

/// The running chat model for one request. Loads the model the app named, or the last one when nothing is loaded and the
/// name is none of the installed models (apps often send one of OpenAI's). One request at a time decides.
async fn ensure_model(app: &AppHandle, name: &str) -> Result<Lease, Refused> {
    static DECIDE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = DECIDE.lock().await;
    let state = app.state::<Arc<AppState>>().inner().clone();
    // a load is running, or the chat model stepped aside for a picture: wait for it
    let waiting = || {
        let i = state.info.read();
        matches!(i.state.as_str(), "starting" | "runtime") || (!i.image_model.is_empty() && i.state != "ready")
    };
    let since = std::time::Instant::now();
    while waiting() {
        if since.elapsed().as_secs() > 900 {
            return Err((503, "the model took too long to load".into()));
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    let files: Vec<String> = crate::models::local_models(&state).into_iter().map(|m| m.file).collect();
    let wanted = find_model(&files, name).cloned();
    let loaded = state.llm_url().and_then(|_| state.info.read().model.clone());
    let load = match (&loaded, wanted) {
        (Some(l), Some(w)) if *l != w => {
            if in_use() || !state.generations.lock().is_empty() {
                return Err((409, format!("{l} is answering right now. Try again when it is done, or use that model.")));
            }
            Some(w)
        }
        (Some(_), _) => None,
        (None, Some(w)) => Some(w),
        (None, None) => {
            let last = state.settings.read().last_model.clone().filter(|m| files.contains(m)).or_else(|| files.first().cloned());
            Some(last.ok_or((503, "No model is installed in Lumen. Download one on its Models page.".to_string()))?)
        }
    };
    if let Some(m) = load {
        state.log(format!("[api] loading {m} for a request"));
        crate::server::start_llm(app, &m).await.map_err(|e| (503, crate::server::brief(&e.to_string())))?;
    }
    let base = state.llm_url().ok_or((503, "the model is not running".to_string()))?;
    Ok(Lease { base, _in_use: Some(InUse::new()) })
}

/// Lumen's picture formats for OpenAI's `size` ("1024x1536", "auto").
fn orientation(size: &str) -> &'static str {
    let Some((w, h)) = size.split_once('x').and_then(|(w, h)| Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))) else { return "square" };
    match w / h.max(1.) {
        r if r > 1.6 => "wide",
        r if r > 1.1 => "landscape",
        r if r < 0.625 => "tall",
        r if r < 0.9 => "portrait",
        _ => "square",
    }
}

/// `POST /v1/images/generations` with the image model and quality from Settings.
async fn paint(app: &AppHandle, request: &Value, cancel: &AtomicBool) -> Result<Value, Refused> {
    use base64::Engine;
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let state = app.state::<Arc<AppState>>().inner().clone();
    let prompt = request["prompt"].as_str().unwrap_or("").trim().to_string();
    if prompt.is_empty() {
        return Err((400, "`prompt` is missing".into()));
    }
    crate::imagegen::check_prompt(&prompt).map_err(|e| (400, e))?;
    // (a picture may need the memory of the chat model: never in the middle of somebody's reply)
    let one = ONE.try_lock();
    if one.is_err() || in_use() || !state.generations.lock().is_empty() || !state.info.read().image_model.is_empty() {
        return Err((409, "Lumen is busy with a reply or another picture. Try again when it is done.".into()));
    }
    let n = request["n"].as_u64().unwrap_or(1).clamp(1, crate::imagegen::MAX_BATCH as u64) as usize;
    let req = crate::imagegen::Request {
        prompts: vec![prompt; n],
        negative: request["negative_prompt"].as_str().unwrap_or("").to_string(),
        orientation: orientation(request["size"].as_str().unwrap_or("")).to_string(),
        seed: request["seed"].as_i64().unwrap_or(-1),
        save_dir: None,
    };
    let made = crate::imagegen::generate(app, "api", "api", req, cancel).await.map_err(|e| (503, crate::server::brief(&e.to_string())))?;
    let as_url = request["response_format"] == "url";
    let mut data = Vec::new();
    for im in made.images {
        let file = state.paths.attachments.join(&im.file);
        let bytes = std::fs::read(&file).map_err(|e| (500, e.to_string()))?;
        let _ = std::fs::remove_file(&file); // (it belongs to the program that asked, no chat shows it)
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        let mut v = json!({"revised_prompt": im.prompt, "seed": im.seed});
        if as_url {
            v["url"] = json!(format!("data:image/png;base64,{b64}"));
        } else {
            v["b64_json"] = json!(b64);
        }
        data.push(v);
    }
    Ok(json!({"created": crate::state::now_ms() / 1000, "model": made.model, "data": data}))
}

/// A plain or an encrypted connection.
trait Socket: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Socket for T {}

struct Request {
    method: String,
    path: String,
    /// every key it brought (`Authorization`, `x-api-key`, `api-key`)
    keys: Vec<String>,
    host: String,
    /// sent by a page in a browser (it has an `Origin`)
    browser: bool,
    json: bool,
    /// empty when the key is wrong
    body: Vec<u8>,
}

/// Compares every byte, so the time it takes says nothing about how much of a guess was right.
fn same_key(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

impl Request {
    fn has_key(&self, key: &str) -> bool {
        key.is_empty() || self.keys.iter().any(|k| same_key(k, key))
    }

    /// Without a key any website open in a browser on this computer could use the API: under a name of its own that
    /// leads to 127.0.0.1 (DNS rebinding), or with a form-like POST, which browsers send without asking first.
    fn is_from_a_website(&self) -> bool {
        let url = format!("http://{}/", self.host);
        let ip = reqwest::Url::parse(&url).ok().and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok())).unwrap_or(false);
        let foreign = !self.host.is_empty() && !ip && !crate::tools::is_local_address(&url);
        foreign || (self.browser && self.method == "POST" && !self.json)
    }
}

/// Reads one request (headers + Content-Length body). Errors carry the HTTP status to answer with.
/// The body is only kept when the request has the `key`: nobody else gets to fill the memory.
async fn read_request<S: Socket>(sock: &mut S, key: &str) -> Result<Request, (u16, String)> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEADERS {
            return Err((431, "headers too large".into()));
        }
        let n = sock.read(&mut chunk).await.map_err(|e| (400, e.to_string()))?;
        if n == 0 {
            return Err((400, "connection closed".into()));
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split_whitespace();
    let (method, target) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("/").to_string());
    let mut len = 0usize;
    let (mut keys, mut chunked, mut expects) = (Vec::new(), false, false);
    let (mut host, mut browser, mut json) = (String::new(), false, false);
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.trim().parse().map_err(|_| (400, "bad Content-Length".to_string()))?,
            "authorization" => {
                let v = v.trim();
                let bearer = v.get(..7).is_some_and(|b| b.eq_ignore_ascii_case("bearer "));
                keys.push(if bearer { v[7..].trim() } else { v }.to_string());
            }
            "host" => host = v.trim().to_string(),
            "origin" => browser = true,
            "content-type" => json = v.trim().to_ascii_lowercase().starts_with("application/json"),
            "x-api-key" | "api-key" => keys.push(v.trim().to_string()),
            "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
            "expect" => expects = v.to_ascii_lowercase().contains("100-continue"),
            _ => {}
        }
    }
    if len > MAX_BODY {
        return Err((413, "request too large".into()));
    }
    let path = target.split('?').next().unwrap_or("/").trim_end_matches('/').to_string();
    let mut req = Request { method, path, keys, host, browser, json, body: Vec::new() };
    if !req.has_key(key) {
        // read a small body to its end and forget it: closing on unread data could swallow the answer
        if !expects && (len > 0 || chunked) {
            let mut got = buf.len() - head_end - 4;
            let mut end = buf.ends_with(b"0\r\n\r\n");
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
                while got < (1 << 20) && if chunked { !end } else { got < len } {
                    match sock.read(&mut chunk).await {
                        Ok(n) if n > 0 => {
                            got += n;
                            end = chunk[..n].ends_with(b"0\r\n\r\n");
                        }
                        _ => break,
                    }
                }
            })
            .await;
        }
        return Ok(req);
    }
    if expects {
        let _ = sock.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await;
        let _ = sock.flush().await;
    }
    let mut body = buf[head_end + 4..].to_vec();
    let done = |b: &[u8]| if chunked { unchunk(b) } else { Ok((b.len() >= len).then(|| b[..len].to_vec())) };
    // (a chunked body is looked at again only when it may have ended)
    let mut whole = done(&body)?;
    while whole.is_none() {
        let n = sock.read(&mut chunk).await.map_err(|e| (400, e.to_string()))?;
        if n == 0 {
            return Err((400, "body cut short".into()));
        }
        body.extend_from_slice(&chunk[..n]);
        if body.len() > MAX_BODY + MAX_HEADERS {
            return Err((413, "request too large".into()));
        }
        if !chunked || body.ends_with(b"\r\n\r\n") {
            whole = done(&body)?;
        }
    }
    req.body = whole.unwrap_or_default();
    Ok(req)
}

/// The content of a chunked body; None while its end hasn't arrived.
fn unchunk(mut b: &[u8]) -> Result<Option<Vec<u8>>, (u16, String)> {
    let bad = || (400, "bad chunked body".to_string());
    let mut out = Vec::new();
    loop {
        let Some(eol) = b.windows(2).position(|w| w == b"\r\n") else { return Ok(None) };
        let size = std::str::from_utf8(&b[..eol]).ok().and_then(|l| usize::from_str_radix(l.split(';').next()?.trim(), 16).ok()).filter(|s| *s <= MAX_BODY).ok_or_else(bad)?;
        b = &b[eol + 2..];
        if size == 0 {
            // (the end: an empty line, after optional trailers)
            return Ok((b.starts_with(b"\r\n") || b.ends_with(b"\r\n\r\n")).then_some(out));
        }
        if b.len() < size + 2 {
            return Ok(None);
        }
        out.extend_from_slice(&b[..size]);
        b = &b[size + 2..];
    }
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

async fn reply_bytes<S: Socket>(sock: &mut S, ctype: &str, headers: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n", body.len());
    sock.write_all(head.as_bytes()).await?;
    sock.write_all(body).await?;
    sock.flush().await
}

async fn reply_json<S: Socket>(sock: &mut S, code: u16, v: &Value) -> std::io::Result<()> {
    let body = v.to_string();
    let head = format!("HTTP/1.1 {code} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reason(code), body.len());
    sock.write_all(head.as_bytes()).await?;
    sock.write_all(body.as_bytes()).await?;
    sock.flush().await
}

fn error_body(msg: &str, kind: &str) -> Value {
    json!({"error": {"message": msg, "type": kind}})
}

/// A reply that goes on while there is news: one JSON object per line, an empty line now and then. Ends when `next`
/// says so or the other side hangs up.
async fn stream<S: Socket>(sock: &mut S, mut next: crate::phone::Next) -> std::io::Result<()> {
    use crate::phone::Tick;
    sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n").await?;
    let mut quiet = 0;
    let mut hung_up = [0u8; 64];
    loop {
        let line = match next() {
            Tick::Line(v) => format!("{v}\n"),
            Tick::Nothing if quiet >= 100 => "\n".to_string(),
            Tick::Nothing => String::new(),
            Tick::End => break,
        };
        quiet += 1;
        if !line.is_empty() {
            quiet = 0;
            sock.write_all(format!("{:x}\r\n{line}\r\n", line.len()).as_bytes()).await?;
            sock.flush().await?;
        }
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
            _ = sock.read(&mut hung_up) => return Ok(()),
        }
    }
    sock.write_all(b"0\r\n\r\n").await?;
    sock.flush().await
}

/// The path without what people and apps put in front of it: `/v1` once, twice (an address ending in /v1 in an app that
/// adds its own) or not at all.
fn api_path(path: &str) -> String {
    let mut p = path.replace("//", "/");
    while let Some(rest) = p.strip_prefix("/v1").filter(|r| r.is_empty() || r.starts_with('/')) {
        p = rest.to_string();
    }
    p
}

async fn send_chunk<S: Socket>(sock: &mut S, b: &[u8]) -> std::io::Result<()> {
    sock.write_all(format!("{:x}\r\n", b.len()).as_bytes()).await?;
    sock.write_all(b).await?;
    sock.write_all(b"\r\n").await?;
    sock.flush().await
}

/// Resolves when the other side hangs up.
async fn hung_up<S: Socket>(sock: &mut S) {
    let mut b = [0u8; 256];
    while matches!(sock.read(&mut b).await, Ok(n) if n > 0) {}
}

/// One connection, one request (answered with `Connection: close`). Returns what a program asked for and the status it
/// got; None for the web page.
async fn handle<S: Socket>(sock: &mut S, key: &str, client: &reqwest::Client, backend: &impl Backend) -> Result<Option<(String, u16)>> {
    let req = match tokio::time::timeout(std::time::Duration::from_secs(60), read_request(sock, key)).await {
        Ok(Ok(r)) => r,
        Ok(Err((code, msg))) => {
            reply_json(sock, code, &error_body(&msg, "invalid_request_error")).await?;
            return Ok(Some((format!("a bad request ({msg})"), code)));
        }
        Err(_) => return Ok(None),
    };
    // the web page: only the page, without any data, so it needs no key
    if req.method == "GET" {
        if let Some((ctype, body)) = crate::phone::page(&req.path) {
            reply_bytes(sock, ctype, crate::phone::PAGE_HEADERS, body).await?;
            return Ok(None);
        }
    }
    let what = format!("{} {}", req.method, req.path.chars().filter(|c| !c.is_control()).take(120).collect::<String>());
    if !req.has_key(key) {
        let msg = if req.keys.is_empty() { "the API key is missing (Authorization: Bearer <key>)" } else { "wrong API key: use the one in Lumen, Settings, Phone & API" };
        reply_json(sock, 401, &error_body(msg, "authentication_error")).await?;
        return Ok(Some((what, 401)));
    }
    if key.is_empty() && req.is_from_a_website() {
        reply_json(sock, 403, &error_body("this looks like a request from a website: set an API key in Lumen (Settings, Phone & API) and send it along", "authentication_error")).await?;
        return Ok(Some((what, 403)));
    }
    if let Some(path) = req.path.strip_prefix("/lumen/") {
        if key.is_empty() {
            reply_json(sock, 403, &error_body("set an API key in Lumen first", "authentication_error")).await?;
            return Ok(None);
        }
        match backend.phone(&req.method, path, &req.body) {
            crate::phone::Reply::Json(code, v) => reply_json(sock, code, &v).await?,
            crate::phone::Reply::Stream(next) => stream(sock, next).await?,
            crate::phone::Reply::File(ctype, b) => reply_bytes(sock, ctype, "Cache-Control: private, max-age=86400\r\nX-Content-Type-Options: nosniff\r\n", &b).await?,
        }
        return Ok(None);
    }
    let path = api_path(&req.path);
    let code = match (req.method.as_str(), path.as_str()) {
        ("GET" | "HEAD", "" | "/health" | "/models") if req.method == "HEAD" => {
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
            sock.flush().await?;
            200
        }
        ("GET", "" | "/health") => {
            reply_json(sock, 200, &json!({"status": "ok", "server": "Lumen"})).await?;
            200
        }
        ("GET", "/models") => {
            reply_json(sock, 200, &json!({"object": "list", "data": backend.models()})).await?;
            200
        }
        ("GET", p) if p.starts_with("/models/") => {
            let name = urlencoding::decode(&p[8..]).map(|n| n.into_owned()).unwrap_or_default();
            let list = backend.models();
            let files: Vec<String> = list.iter().filter_map(|m| m["id"].as_str().map(str::to_string)).collect();
            let found = find_model(&files, &name).and_then(|f| list.iter().find(|m| m["id"] == f.as_str()));
            let (code, v) = match found {
                Some(m) => (200, m.clone()),
                None => (404, error_body(&format!("the model {name} is not installed in Lumen"), "invalid_request_error")),
            };
            reply_json(sock, code, &v).await?;
            code
        }
        ("POST", "/chat/completions" | "/completions" | "/embeddings" | "/responses" | "/messages" | "/messages/count_tokens" | "/images/generations") => match serde_json::from_slice::<Value>(&req.body) {
            Ok(v) if v.is_object() && path == "/images/generations" => pictures(sock, &v, backend).await?,
            Ok(v) if v.is_object() => forward(sock, &path, &v, req.body, client, backend).await?,
            _ => {
                reply_json(sock, 400, &error_body("the body must be a JSON object", "invalid_request_error")).await?;
                400
            }
        },
        (_, "/chat/completions" | "/completions" | "/embeddings" | "/responses" | "/messages" | "/messages/count_tokens" | "/images/generations" | "/models") => {
            reply_json(sock, 405, &error_body("method not allowed", "invalid_request_error")).await?;
            405
        }
        _ => {
            reply_json(sock, 404, &error_body(&format!("unknown endpoint {}", req.path), "invalid_request_error")).await?;
            404
        }
    };
    Ok(Some((what, code)))
}

async fn pictures<S: Socket>(sock: &mut S, request: &Value, backend: &impl Backend) -> Result<u16> {
    let cancel = AtomicBool::new(false);
    let made = {
        let work = backend.images(request, &cancel);
        tokio::pin!(work);
        tokio::select! {
            r = &mut work => r,
            // (nobody waits for it any more: stop, but let it put the chat model back)
            _ = hung_up(sock) => {
                cancel.store(true, Ordering::Relaxed);
                let _ = work.await;
                return Ok(499);
            }
        }
    };
    let (code, v) = match made {
        Ok(v) => (200, v),
        Err((code, msg)) => (code, error_body(&msg, if code < 500 { "invalid_request_error" } else { "server_error" })),
    };
    reply_json(sock, code, &v).await?;
    Ok(code)
}

/// Passes a request to the model server and its answer back as it arrives. A streamed request that waits for the model to
/// load gets a comment line every few seconds: phones give up on a silent connection after a minute.
async fn forward<S: Socket>(sock: &mut S, path: &str, request: &Value, body: Vec<u8>, client: &reqwest::Client, backend: &impl Backend) -> Result<u16> {
    let streamed = request["stream"] == true;
    let model = request["model"].as_str().unwrap_or("");
    let work = async {
        let lease = backend.upstream(path, model).await?;
        backend.touch();
        let r = client.post(format!("{}/v1{path}", lease.base)).header("Content-Type", "application/json").body(body).send().await;
        r.map(|r| (r, lease)).map_err(|e| (503, format!("the model server did not answer: {e}")))
    };
    tokio::pin!(work);
    let mut begun = false;
    let answer = loop {
        tokio::select! {
            r = &mut work => break r,
            _ = hung_up(sock) => return Ok(499),
            _ = tokio::time::sleep(WAIT) => {}
        }
        backend.touch();
        if streamed {
            if !begun {
                begun = true;
                sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n").await?;
            }
            send_chunk(sock, b": loading the model\n\n").await?;
        }
    };
    let (mut resp, _lease) = match answer {
        Ok(a) => a,
        Err((code, msg)) => {
            let v = error_body(&msg, if code < 500 { "invalid_request_error" } else { "server_error" });
            if begun {
                send_chunk(sock, format!("data: {v}\n\n").as_bytes()).await?;
                sock.write_all(b"0\r\n\r\n").await?;
                sock.flush().await?;
            } else {
                reply_json(sock, code, &v).await?;
            }
            return Ok(code);
        }
    };
    let code = resp.status().as_u16();
    if begun && code != 200 {
        // (the status is already sent: the error goes into the stream)
        let v: Value = serde_json::from_slice(&resp.bytes().await?).unwrap_or_else(|_| error_body("the model server refused the request", "server_error"));
        send_chunk(sock, format!("data: {v}\n\n").as_bytes()).await?;
    } else {
        if !begun {
            let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("application/json").to_string();
            let head = format!("HTTP/1.1 {code} {}\r\nContent-Type: {ctype}\r\nTransfer-Encoding: chunked\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n", reason(code));
            sock.write_all(head.as_bytes()).await?;
            sock.flush().await?;
        }
        loop {
            // (a client that hangs up drops the request to llama-server, which then stops writing)
            let chunk = tokio::select! {
                c = resp.chunk() => c?,
                _ = hung_up(sock) => return Ok(499),
            };
            let Some(chunk) = chunk else { break };
            if !chunk.is_empty() {
                send_chunk(sock, &chunk).await?;
                backend.touch();
            }
        }
    }
    sock.write_all(b"0\r\n\r\n").await?;
    sock.flush().await?;
    backend.touch();
    Ok(code)
}

/// How long a streamed request stays silent while its model loads.
const WAIT: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 1 } else { 5 });

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake llama-server: checks it got llama-server's key, answers with a two-event SSE stream.
    async fn fake_upstream() -> String {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                tokio::spawn(async move {
                    let req = read_request(&mut s, "").await.unwrap();
                    assert_eq!(req.keys, ["inner"], "the proxy sends llama-server's key, not the client's");
                    let body: Value = serde_json::from_slice(&req.body).unwrap();
                    if body["messages"][0]["content"] != "hi" {
                        let msg = "{\"error\":{\"message\":\"too long\"}}";
                        return s.write_all(format!("HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{msg}", msg.len()).as_bytes()).await.unwrap();
                    }
                    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\ndata: [DONE]\n\n";
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", sse.len());
                    s.write_all(head.as_bytes()).await.unwrap();
                    s.write_all(sse.as_bytes()).await.unwrap();
                });
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    struct Fake(String);
    impl Backend for Fake {
        fn models(&self) -> Vec<Value> {
            vec![json!({"id": "m.gguf"})]
        }
        fn touch(&self) {}
        fn phone(&self, m: &str, p: &str, _: &[u8]) -> crate::phone::Reply {
            crate::phone::Reply::Json(200, json!([m, p]))
        }
        fn upstream<'a>(&'a self, _: &'a str, model: &'a str) -> BoxFuture<'a, Result<Lease, Refused>> {
            Box::pin(async move {
                match model {
                    "none" => return Err((503, "No model is installed in Lumen.".into())),
                    "slow" | "slow-none" => tokio::time::sleep(std::time::Duration::from_millis(2300)).await,
                    _ => {}
                }
                if model == "slow-none" {
                    return Err((503, "gone".into()));
                }
                Ok(Lease { base: self.0.clone(), _in_use: None })
            })
        }
        fn images<'a>(&'a self, r: &'a Value, _: &'a AtomicBool) -> BoxFuture<'a, Result<Value, Refused>> {
            Box::pin(async move { Ok(json!({"data": [{"b64_json": r["prompt"]}]})) })
        }
    }

    #[test]
    fn names_paths_and_sizes() {
        let files = ["Qwen3-8B-Q4.gguf".to_string(), "b.gguf".to_string()];
        for n in ["Qwen3-8B-Q4.gguf", "qwen3-8b-q4", "lumen/Qwen3-8B-Q4"] {
            assert_eq!(find_model(&files, n), Some(&files[0]), "{n}");
        }
        assert_eq!((find_model(&files, "gpt-4o"), find_model(&files, "")), (None, None));
        for p in ["/v1/models", "/models", "/v1/v1/models", "//v1/models"] {
            assert_eq!(api_path(p), "/models", "{p}");
        }
        assert_eq!((api_path("/v1").as_str(), api_path("/v1x").as_str()), ("", "/v1x"));
        assert_eq!(["1024x1024", "1536x1024", "1024x1792", "832x1216", "auto"].map(orientation), ["square", "landscape", "tall", "portrait", "square"]);
        assert_eq!(unchunk(b"3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n").unwrap().unwrap(), b"abcde");
        assert!(unchunk(b"3\r\nab").unwrap().is_none() && unchunk(b"zz\r\n").is_err());
    }

    fn ask(raw: &str, key: &str) -> Request {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (mut a, mut b) = tokio::io::duplex(1 << 16);
            a.write_all(raw.as_bytes()).await.unwrap();
            read_request(&mut b, key).await.map_err(|e| e.1).unwrap()
        })
    }

    #[test]
    fn a_body_without_the_key_is_not_kept() {
        let raw = |k: &str| format!("POST /v1/x HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer {k}\r\nContent-Length: 5\r\n\r\nhello");
        assert_eq!(ask(&raw("secret"), "secret").body, b"hello");
        let r = ask(&raw("secreT"), "secret");
        assert!(r.body.is_empty() && !r.has_key("secret"));
        assert!(!same_key("secret", "secre") && same_key("secret", "secret"));
    }

    #[test]
    fn websites_cant_use_an_api_without_a_key() {
        let web = |head: &str| ask(&format!("POST /v1/chat/completions HTTP/1.1\r\n{head}\r\nContent-Length: 2\r\n\r\n{{}}"), "").is_from_a_website();
        assert!(web("Host: evil.example.com:1235\r\nContent-Type: application/json"), "a name that leads here");
        assert!(web("Host: 127.0.0.1:1235\r\nOrigin: https://evil.example.com\r\nContent-Type: text/plain"), "a POST browsers don't ask about");
        assert!(web("Host: 127.0.0.1:1235\r\nOrigin: null"));
        for h in ["127.0.0.1:1235", "localhost:1235", "[::1]:1235", "host.docker.internal:1235", "mypc:1235"] {
            assert!(!web(&format!("Host: {h}\r\nContent-Type: application/json")), "{h}");
        }
        assert!(!web("Host: localhost\r\nContent-Type: text/plain"), "a program, not a browser");
        assert!(!web("Host: localhost\r\nOrigin: http://localhost:3000\r\nContent-Type: application/json; charset=utf-8"));
    }

    /// The whole path with a real HTTP client: key check, model list, a streamed chat completion
    /// relayed piece by piece, unknown routes, and the error when no model can be loaded.
    #[test]
    fn proxies_openai_requests() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let upstream_url = fake_upstream().await;
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            let inner = {
                let mut h = reqwest::header::HeaderMap::new();
                h.insert(reqwest::header::AUTHORIZATION, "Bearer inner".parse().unwrap());
                reqwest::Client::builder().default_headers(h).no_proxy().build().unwrap()
            };
            tokio::spawn(async move {
                let fake = Arc::new(Fake(upstream_url));
                loop {
                    let (mut s, _) = l.accept().await.unwrap();
                    let (inner, fake) = (inner.clone(), fake.clone());
                    tokio::spawn(async move { handle(&mut s, "secret", &inner, &*fake).await });
                }
            });
            let base = format!("http://127.0.0.1:{port}/v1");
            let c = reqwest::Client::builder().no_proxy().build().unwrap();
            // 1: no key
            let r = c.get(format!("{base}/models")).send().await.unwrap();
            assert_eq!(r.status(), 401);
            // 2: models
            let r = c.get(format!("{base}/models")).bearer_auth("secret").send().await.unwrap();
            assert_eq!(r.json::<Value>().await.unwrap()["data"][0]["id"], "m.gguf");
            // 3: streamed chat completion
            let r = c
                .post(format!("{base}/chat/completions"))
                .bearer_auth("secret")
                .json(&json!({"model": "x", "stream": true, "messages": [{"role": "user", "content": "hi"}]}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            assert!(r.headers()["content-type"].to_str().unwrap().starts_with("text/event-stream"));
            let text = r.text().await.unwrap();
            assert!(text.contains("\"Hel\"") && text.contains("\"lo\"") && text.contains("[DONE]"), "{text}");
            // 4: unknown route, 5: wrong method
            assert_eq!(c.get(format!("{base}/nope")).bearer_auth("secret").send().await.unwrap().status(), 404);
            assert_eq!(c.get(format!("{base}/chat/completions")).bearer_auth("secret").send().await.unwrap().status(), 405);
            // 6: no model
            let r = c.post(format!("{base}/chat/completions")).bearer_auth("secret").json(&json!({"model": "none", "messages": []})).send().await.unwrap();
            assert_eq!(r.status(), 503);
            assert!(r.json::<Value>().await.unwrap()["error"]["message"].as_str().unwrap().contains("No model"));
            // other ways apps send the key and the address
            assert_eq!(c.get(format!("{base}/v1/models")).header("x-api-key", "secret").send().await.unwrap().status(), 200);
            assert_eq!(c.get(format!("{base}/models")).header("Authorization", "bearer  secret").send().await.unwrap().status(), 200);
            assert_eq!(c.get(format!("{base}/models")).header("Authorization", "Bearer nope").send().await.unwrap().status(), 401);
            assert_eq!(c.get(format!("{base}/models/m")).bearer_auth("secret").send().await.unwrap().json::<Value>().await.unwrap()["id"], "m.gguf");
            assert_eq!(c.get(format!("{base}/models/x")).bearer_auth("secret").send().await.unwrap().status(), 404);
            assert_eq!(c.head(format!("{base}/models")).bearer_auth("secret").send().await.unwrap().status(), 200);
            let parts = futures_util::stream::iter(["{\"prompt\":", "\"a fox\"}"].map(Ok::<_, std::io::Error>));
            let r = c.post(format!("{base}/images/generations")).bearer_auth("secret").body(reqwest::Body::wrap_stream(parts)).send().await.unwrap();
            assert_eq!(r.json::<Value>().await.unwrap()["data"][0]["b64_json"], "a fox", "a chunked body");
            // a model that takes its time: signs of life, then the answer, or the error inside the stream
            let slow = |model: &str, text: &str| c.post(format!("{base}/chat/completions")).bearer_auth("secret").json(&json!({"model": model, "stream": true, "messages": [{"role": "user", "content": text}]})).send();
            let t = slow("slow", "hi").await.unwrap().text().await.unwrap();
            assert!(t.starts_with(": loading") && t.contains("[DONE]"), "{t}");
            let t = slow("slow-none", "hi").await.unwrap().text().await.unwrap();
            assert!(t.contains("data: {\"error\"") && t.contains("gone"), "{t}");
            let t = slow("slow", "long").await.unwrap().text().await.unwrap();
            assert!(t.contains("too long"), "{t}");
            assert_eq!(slow("x", "long").await.unwrap().status(), 400);
            // the phone page is open, its data is not
            let root = format!("http://127.0.0.1:{port}");
            let r = c.get(&root).send().await.unwrap();
            assert_eq!(r.status(), 200);
            assert!(r.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'none'"));
            assert!(!r.text().await.unwrap().contains("secret"));
            assert_eq!(c.get(format!("{root}/lumen/state")).send().await.unwrap().status(), 401);
            let r = c.post(format!("{root}/lumen/chats/x/send")).bearer_auth("secret").json(&json!({"text": "hi"})).send().await.unwrap();
            assert_eq!(r.json::<Value>().await.unwrap(), json!(["POST", "chats/x/send"]));
        });
    }
}
