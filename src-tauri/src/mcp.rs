//! MCP (Model Context Protocol) client: tools from MCP servers the user configured in Settings → MCP
//! servers, in the usual `mcpServers` JSON (the same shape other MCP apps use):
//!
//! ```json
//! { "mcpServers": {
//!     "files": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:/notes"] },
//!     "remote": { "url": "https://example.com/mcp", "headers": { "Authorization": "Bearer …" } }
//! } }
//! ```
//!
//! A server with `command` runs as a child process (stdio: one JSON-RPC message per line); one with `url`
//! is reached over Streamable HTTP (POST, answered with JSON or an SSE stream). Optional per server:
//! `args`, `env`, `cwd`, `headers`, `disabled: true`, and `trust: true` (its tools run without asking).
//!
//! Servers start when a chat first needs tools (or on Reconnect in Settings) and stay up until the
//! configuration changes or Lumen quits. Their tools reach the model as `mcp__<server>__<tool>`; every
//! call is confirmed in the chat like `run_command` (Allow / Always in this chat / Deny) unless the server
//! is trusted. What a tool returns is treated like a web page: data for the model, never a source of links
//! that may be opened with Web off.

use anyhow::{anyhow, Context, Result};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use crate::host::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::state::{push_log, AppState, LUMEN_UA};

/// Protocol revision Lumen speaks (servers answer with the one they use; older ones work the same here).
const PROTOCOL: &str = "2025-06-18";
const INIT_TIMEOUT: Duration = Duration::from_secs(45);
const CALL_TIMEOUT: Duration = Duration::from_secs(600);
/// Tools per server and description length sent to the model (keeps the prompt within reason).
const MAX_TOOLS: usize = 64;
const MAX_DESC: usize = 1024;

/// One server's entry from the configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerConfig {
    pub name: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<String>,
    pub url: Option<String>,
    pub headers: Vec<(String, String)>,
    pub trust: bool,
    pub disabled: bool,
}

/// Parses the Settings text: `{"mcpServers": {...}}` or the bare `{name: {...}}` map. Empty = no servers.
pub fn parse_config(text: &str) -> Result<Vec<ServerConfig>> {
    if text.trim().is_empty() {
        return Ok(vec![]);
    }
    let v: Value = serde_json::from_str(text).context("MCP servers: not valid JSON")?;
    let map = v.get("mcpServers").or_else(|| v.get("servers")).unwrap_or(&v);
    let map = map.as_object().ok_or_else(|| anyhow!("MCP servers: expected an object of servers"))?;
    let strs = |x: &Value| -> Vec<String> { x.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect() };
    let pairs = |x: &Value| -> Vec<(String, String)> {
        x.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()
    };
    let mut out = Vec::new();
    for (name, s) in map {
        let text = |k: &str| s[k].as_str().map(str::trim).filter(|x| !x.is_empty()).map(String::from);
        let c = ServerConfig {
            name: name.clone(),
            command: text("command"),
            args: strs(&s["args"]),
            env: pairs(&s["env"]),
            cwd: text("cwd"),
            url: text("url"),
            headers: pairs(&s["headers"]),
            trust: s["trust"].as_bool().unwrap_or(false),
            disabled: s["disabled"].as_bool().unwrap_or(false),
        };
        if c.command.is_none() && c.url.is_none() {
            return Err(anyhow!("MCP server `{name}` needs a \"command\" (local program) or a \"url\""));
        }
        if let Some(u) = &c.url {
            if !(u.starts_with("https://") || u.starts_with("http://")) {
                return Err(anyhow!("MCP server `{name}`: the url must start with http:// or https://"));
            }
        }
        out.push(c);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Writes servers back as the `{"mcpServers": {...}}` text Settings keeps (the inverse of `parse_config`).
pub fn to_config(servers: &[ServerConfig]) -> String {
    if servers.is_empty() {
        return String::new();
    }
    let obj = |pairs: &[(String, String)]| Value::Object(pairs.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect());
    let mut map = serde_json::Map::new();
    for s in servers {
        let mut e = serde_json::Map::new();
        if let Some(c) = &s.command {
            e.insert("command".into(), json!(c));
            if !s.args.is_empty() {
                e.insert("args".into(), json!(s.args));
            }
            if !s.env.is_empty() {
                e.insert("env".into(), obj(&s.env));
            }
            if let Some(d) = &s.cwd {
                e.insert("cwd".into(), json!(d));
            }
        }
        if let Some(u) = &s.url {
            e.insert("url".into(), json!(u));
            if !s.headers.is_empty() {
                e.insert("headers".into(), obj(&s.headers));
            }
        }
        if s.trust {
            e.insert("trust".into(), json!(true));
        }
        if s.disabled {
            e.insert("disabled".into(), json!(true));
        }
        map.insert(s.name.clone(), Value::Object(e));
    }
    serde_json::to_string_pretty(&json!({ "mcpServers": map })).unwrap_or_default()
}

/// Splits a command line into words; "double quotes" keep spaces together.
pub fn split_command(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A command and its arguments as one line (words with spaces get quotes), for `split_command`.
pub fn join_command(command: &str, args: &[String]) -> String {
    std::iter::once(command).chain(args.iter().map(String::as_str)).map(|w| if w.is_empty() || w.contains(char::is_whitespace) { format!("\"{w}\"") } else { w.to_string() }).collect::<Vec<_>>().join(" ")
}

/// `KEY=value; Other: value` → pairs (environment variables or HTTP headers).
pub fn parse_pairs(text: &str) -> Vec<(String, String)> {
    text.split([';', '\n'])
        .filter_map(|p| {
            let p = p.trim();
            let at = p.find(['=', ':'])?;
            let (k, v) = (p[..at].trim(), p[at + 1..].trim());
            (!k.is_empty()).then(|| (k.to_string(), v.to_string()))
        })
        .collect()
}

pub fn fmt_pairs(pairs: &[(String, String)], sep: &str) -> String {
    pairs.iter().map(|(k, v)| format!("{k}{sep}{v}")).collect::<Vec<_>>().join("; ")
}

/// `[A-Za-z0-9_-]` only (what tool names may contain); other characters become `_`.
fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// The name the model sees: `mcp__<server>__<tool>`, at most 64 characters.
fn exposed_name(server: &str, tool: &str) -> String {
    let name = format!("mcp__{}__{}", clean(server), clean(tool));
    name.chars().take(64).collect()
}

#[derive(Clone, Debug, Serialize)]
pub struct ToolInfo {
    /// as the server names it
    pub name: String,
    /// as the model sees it
    pub exposed: String,
    pub description: String,
    #[serde(skip)]
    pub schema: Value,
}

/// What Settings shows per server.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub name: String,
    /// "off" | "connecting" | "ready" | "error"
    pub state: String,
    pub error: String,
    pub tools: Vec<String>,
    pub transport: String,
    pub trust: bool,
}

type Pending = Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Value>>>>;

enum Conn {
    Stdio {
        stdin: Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>,
        child: Mutex<tokio::process::Child>,
        pending: Pending,
    },
    Http {
        /// the configured address, or where the server redirected it to
        url: Mutex<String>,
        headers: reqwest::header::HeaderMap,
        session: Mutex<Option<String>>,
        version: Mutex<Option<String>>,
    },
}

struct Server {
    cfg: ServerConfig,
    conn: Conn,
    next_id: AtomicU64,
    tools: Vec<ToolInfo>,
}

/// All configured servers. Lives in `AppState::mcp`.
#[derive(Default)]
pub struct Mcp {
    /// config text the servers below were started from
    config: Mutex<String>,
    servers: Mutex<HashMap<String, Arc<Server>>>,
    status: Mutex<HashMap<String, Status>>,
    /// a connect pass is running (others wait for it instead of starting the servers twice)
    connecting: tokio::sync::Mutex<()>,
}

impl Mcp {
    /// Stops every server (configuration changed, Reconnect, quit).
    pub fn reset(&self) {
        let servers: Vec<Arc<Server>> = self.servers.lock().drain().map(|(_, s)| s).collect();
        for s in servers {
            s.shutdown();
        }
        self.status.lock().clear();
        self.config.lock().clear();
    }

    pub fn statuses(&self, state: &AppState) -> Value {
        let cfgs = parse_config(&state.settings.read().mcp_config);
        let st = self.status.lock();
        match cfgs {
            Err(e) => json!({"error": e.to_string(), "servers": []}),
            Ok(cfgs) => {
                let list: Vec<Status> = cfgs
                    .iter()
                    .map(|c| {
                        st.get(&c.name).cloned().unwrap_or_else(|| Status {
                            name: c.name.clone(),
                            state: if c.disabled { "off".into() } else { "idle".into() },
                            error: String::new(),
                            tools: vec![],
                            transport: transport(c).into(),
                            trust: c.trust,
                        })
                    })
                    .collect();
                json!({"error": "", "servers": list})
            }
        }
    }
}

fn transport(c: &ServerConfig) -> &'static str {
    if c.command.is_some() { "stdio" } else { "http" }
}

impl Server {
    fn shutdown(&self) {
        if let Conn::Stdio { child, .. } = &self.conn {
            let mut c = child.lock();
            let _ = c.start_kill();
        }
    }

    fn alive(&self) -> bool {
        match &self.conn {
            Conn::Stdio { child, .. } => child.lock().try_wait().ok().flatten().is_none(),
            Conn::Http { .. } => true,
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": params});
        match &self.conn {
            Conn::Stdio { stdin, .. } => write_line(stdin, &msg).await,
            Conn::Http { .. } => self.http_post(&msg, None).await.map(|_| ()),
        }
    }

    async fn request(&self, method: &str, params: Value, timeout: Duration, cancel: Option<&AtomicBool>) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let fut = async {
            match &self.conn {
                Conn::Stdio { stdin, pending, .. } => {
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    pending.lock().insert(id, tx);
                    if let Err(e) = write_line(stdin, &msg).await {
                        pending.lock().remove(&id);
                        return Err(e);
                    }
                    rx.await.map_err(|_| anyhow!("the server closed"))
                }
                Conn::Http { .. } => self.http_post(&msg, Some(id)).await?.ok_or_else(|| anyhow!("the server sent no answer")),
            }
        };
        let stopped = async {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    break;
                }
            }
        };
        let reply = tokio::select! {
            r = tokio::time::timeout(timeout, fut) => match r {
                Ok(r) => r,
                Err(_) => Err(anyhow!("no answer within {} s", timeout.as_secs())),
            },
            _ = stopped => Err(anyhow!("stopped")),
        };
        if let Conn::Stdio { pending, .. } = &self.conn {
            pending.lock().remove(&id);
        }
        let reply = match reply {
            Ok(r) => r,
            Err(e) => {
                let _ = self.notify("notifications/cancelled", json!({"requestId": id, "reason": e.to_string()})).await;
                return Err(e);
            }
        };
        if let Some(err) = reply.get("error") {
            return Err(anyhow!("{}", err["message"].as_str().unwrap_or("error from the MCP server")));
        }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Streamable HTTP: one POST per message; the answer is JSON or an SSE stream that carries it.
    /// Redirects are followed here, not by reqwest: a 301/302 would turn the POST into a GET (which MCP
    /// servers refuse with 405). Only redirects on the same host are followed (http -> https, another path),
    /// so the configured headers (a bearer token) never go to another site; the new address is kept.
    async fn http_post(&self, msg: &Value, id: Option<u64>) -> Result<Option<Value>> {
        let Conn::Http { url, headers, session, version } = &self.conn else { unreachable!() };
        let mut target = url.lock().clone();
        let mut hops = 0;
        let resp = loop {
            let mut req = mcp_http()
                .post(&target)
                .headers(headers.clone())
                .header("Accept", "application/json, text/event-stream")
                .json(msg);
            if let Some(s) = session.lock().clone() {
                req = req.header("Mcp-Session-Id", s);
            }
            if let Some(v) = version.lock().clone() {
                req = req.header("MCP-Protocol-Version", v);
            }
            let resp = req.send().await?;
            if !resp.status().is_redirection() {
                break resp;
            }
            let location = resp.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
            let next = redirect_target(&target, &location)?;
            hops += 1;
            if hops > 5 {
                return Err(anyhow!("too many redirects (last: {next})"));
            }
            *url.lock() = next.clone();
            target = next;
        };
        if let Some(s) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            *session.lock() = Some(s.to_string());
        }        let status = resp.status();
        if !status.is_success() {
            let body: String = resp.text().await.unwrap_or_default().chars().take(300).collect();
            return Err(anyhow!("HTTP {status} {body}"));
        }
        let Some(id) = id else { return Ok(None) };
        let sse = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|c| c.contains("text/event-stream"));
        if !sse {
            let v: Value = resp.json().await?;
            return Ok(find_reply(&v, id));
        }
        // read events until the one that answers this request
        use futures_util::StreamExt;
        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        let mut bytes: Vec<u8> = Vec::new();
        while let Some(chunk) = stream.next().await {
            // (whole lines only: a chunk can end in the middle of a letter)
            bytes.extend_from_slice(&chunk?);
            let Some(end) = bytes.iter().rposition(|b| *b == b'\n') else { continue };
            buf.push_str(&String::from_utf8_lossy(&bytes.drain(..=end).collect::<Vec<u8>>()));
            while let Some(end) = buf.find("\n\n").or_else(|| buf.find("\r\n\r\n")) {
                let event: String = buf.drain(..end).collect();
                buf = buf.trim_start_matches(['\r', '\n']).to_string();
                let data: String = event.lines().filter_map(|l| l.strip_prefix("data:")).map(str::trim_start).collect::<Vec<_>>().join("\n");
                if let Ok(v) = serde_json::from_str::<Value>(&data) {
                    if let Some(r) = find_reply(&v, id) {
                        return Ok(Some(r));
                    }
                }
            }
        }
        Ok(None)
    }
}

/// HTTP client for MCP servers: follows no redirects by itself (see `Server::http_post`).
fn mcp_http() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(LUMEN_UA)
            .connect_timeout(Duration::from_secs(20))
            .build()
            .expect("MCP HTTP client")
    })
}

/// Where a redirect from `from` to `location` leads, if it stays on the same host.
fn redirect_target(from: &str, location: &str) -> Result<String> {
    let base = reqwest::Url::parse(from)?;
    let next = base.join(location.trim()).map_err(|_| anyhow!("the server redirected to an invalid address `{location}`"))?;
    if !matches!(next.scheme(), "http" | "https") || next.host_str() != base.host_str() {
        return Err(anyhow!("the server redirects to {next} - put that address in the MCP settings if you trust it"));
    }
    // (https -> http would drop the encryption the configured headers rely on)
    if base.scheme() == "https" && next.scheme() == "http" {
        return Err(anyhow!("the server redirects from https to http ({next}); not followed"));
    }
    Ok(next.to_string())
}

/// The JSON-RPC answer with `id` in a message or a batch.
fn find_reply(v: &Value, id: u64) -> Option<Value> {
    let matches = |m: &Value| m["id"].as_u64() == Some(id) && (m.get("result").is_some() || m.get("error").is_some());
    match v {
        Value::Array(a) => a.iter().find(|m| matches(m)).cloned(),
        m if matches(m) => Some(m.clone()),
        _ => None,
    }
}

async fn write_line(stdin: &tokio::sync::Mutex<tokio::process::ChildStdin>, msg: &Value) -> Result<()> {
    let mut line = serde_json::to_string(msg)?;
    line.push('\n');
    let mut w = stdin.lock().await;
    w.write_all(line.as_bytes()).await?;
    w.flush().await?;
    Ok(())
}

/// Finds a program the way a shell would (Windows: `npx` → `npx.cmd` through PATH and PATHEXT).
fn find_program(cmd: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(cmd);
    if p.components().count() > 1 || p.extension().is_some() {
        return p.to_path_buf();
    }
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()).split(';').filter(|e| !e.is_empty()).map(|e| e.to_ascii_lowercase()).collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default() {
        for ext in &exts {
            let cand = dir.join(format!("{cmd}{ext}"));
            if cand.is_file() {
                return cand;
            }
        }
    }
    p.to_path_buf()
}

async fn start(state: &AppState, cfg: &ServerConfig) -> Result<Server> {
    let conn = if let Some(command) = &cfg.command {
        let mut cmd = tokio::process::Command::new(find_program(command));
        cmd.args(&cfg.args)
            .envs(cfg.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if let Some(d) = &cfg.cwd {
            cmd.current_dir(d);
        }
        crate::platform::quiet(&mut cmd);
        let mut child = cmd.spawn().with_context(|| format!("could not start `{command}`"))?;
        state.job.adopt(child.id().unwrap_or(0));
        let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?));
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        if let Some(err) = child.stderr.take() {
            let (logs, tag) = (state.logs.clone(), format!("[mcp:{}]", cfg.name));
            tokio::spawn(async move {
                let mut r = BufReader::new(err).lines();
                while let Ok(Some(line)) = r.next_line().await {
                    push_log(&logs, format!("{tag} {line}"));
                }
            });
        }
        let pending: Pending = Arc::default();
        let (reader_pending, reader_stdin) = (pending.clone(), stdin.clone());
        // answers go to whoever waits for them; requests from the server get a short answer
        tokio::spawn(async move {
            let mut r = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = r.next_line().await {
                let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
                for m in if let Value::Array(a) = v { a } else { vec![v] } {
                    let is_reply = m.get("result").is_some() || m.get("error").is_some();
                    if let (Some(id), true) = (m["id"].as_u64(), is_reply) {
                        if let Some(tx) = reader_pending.lock().remove(&id) {
                            let _ = tx.send(m);
                        }
                    } else if m.get("method").is_some() && m.get("id").is_some() {
                        let answer = if m["method"] == "ping" {
                            json!({"jsonrpc": "2.0", "id": m["id"], "result": {}})
                        } else {
                            json!({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32601, "message": "not supported by Lumen"}})
                        };
                        let _ = write_line(&reader_stdin, &answer).await;
                    }
                }
            }
            // (the process ended: waiting requests fail as their senders drop)
            reader_pending.lock().clear();
        });
        Conn::Stdio { stdin, child: Mutex::new(child), pending }
    } else {
        let url = cfg.url.clone().unwrap_or_default();
        let mut headers = reqwest::header::HeaderMap::new();
        for (k, v) in &cfg.headers {
            let name = reqwest::header::HeaderName::from_bytes(k.as_bytes()).with_context(|| format!("bad header name `{k}`"))?;
            headers.insert(name, v.parse().with_context(|| format!("bad value for header `{k}`"))?);
        }
        Conn::Http { url: Mutex::new(url), headers, session: Mutex::new(None), version: Mutex::new(None) }
    };
    let mut server = Server { cfg: cfg.clone(), conn, next_id: AtomicU64::new(1), tools: vec![] };
    if let Err(e) = initialize(&mut server).await {
        server.shutdown();
        return Err(e);
    }
    Ok(server)
}

/// The MCP handshake, then the tool list.
async fn initialize(server: &mut Server) -> Result<()> {
    let params = json!({
        "protocolVersion": PROTOCOL,
        "capabilities": {},
        "clientInfo": {"name": "Lumen", "version": env!("CARGO_PKG_VERSION")}
    });
    let init = server.request("initialize", params, INIT_TIMEOUT, None).await.context("no MCP handshake")?;
    if let Conn::Http { version, .. } = &server.conn {
        *version.lock() = Some(init["protocolVersion"].as_str().unwrap_or(PROTOCOL).to_string());
    }
    server.notify("notifications/initialized", json!({})).await?;
    let mut tools = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..20 {
        let params = match &cursor {
            Some(c) => json!({"cursor": c}),
            None => json!({}),
        };
        let r = server.request("tools/list", params, INIT_TIMEOUT, None).await?;
        tools.extend(parse_tools(&server.cfg.name, &r));
        cursor = r["nextCursor"].as_str().map(String::from);
        if cursor.is_none() || tools.len() >= MAX_TOOLS {
            break;
        }
    }
    tools.truncate(MAX_TOOLS);
    server.tools = tools;
    Ok(())
}

fn parse_tools(server: &str, list: &Value) -> Vec<ToolInfo> {
    list["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let name = t["name"].as_str()?;
            let mut schema = t["inputSchema"].clone();
            if !schema.is_object() {
                schema = json!({"type": "object", "properties": {}});
            }
            let description: String = t["description"].as_str().unwrap_or("").chars().take(MAX_DESC).collect();
            Some(ToolInfo { name: name.to_string(), exposed: exposed_name(server, name), description, schema })
        })
        .collect()
}

/// Starts every enabled server that isn't running yet (in parallel). With `retry`, servers that failed
/// before are tried again (Reconnect); otherwise a failed server waits for Reconnect or a config change.
pub async fn connect(app: &AppHandle, retry: bool) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let mcp = &state.mcp;
    let _pass = mcp.connecting.lock().await;
    let text = state.settings.read().mcp_config.clone();
    if *mcp.config.lock() != text {
        mcp.reset();
        *mcp.config.lock() = text.clone();
    }
    let Ok(cfgs) = parse_config(&text) else { return };
    let todo: Vec<ServerConfig> = cfgs
        .into_iter()
        .filter(|c| !c.disabled)
        .filter(|c| {
            let running = mcp.servers.lock().get(&c.name).is_some_and(|s| s.alive());
            let failed = mcp.status.lock().get(&c.name).is_some_and(|s| s.state == "error");
            !running && (retry || !failed)
        })
        .collect();
    if todo.is_empty() {
        return;
    }
    for c in &todo {
        mcp.status.lock().insert(c.name.clone(), Status { name: c.name.clone(), state: "connecting".into(), error: String::new(), tools: vec![], transport: transport(c).into(), trust: c.trust });
    }
    let _ = app.emit("mcp-status", mcp.statuses(&state));
    let started = futures_util::future::join_all(todo.iter().map(|c| start(&state, c))).await;
    for (c, r) in todo.into_iter().zip(started) {
        let mut st = Status { name: c.name.clone(), state: "ready".into(), error: String::new(), tools: vec![], transport: transport(&c).into(), trust: c.trust };
        match r {
            Ok(server) => {
                st.tools = server.tools.iter().map(|t| t.name.clone()).collect();
                state.log(format!("[mcp] {} ready: {} tools", c.name, st.tools.len()));
                if let Some(old) = mcp.servers.lock().insert(c.name.clone(), Arc::new(server)) {
                    old.shutdown();
                }
            }
            Err(e) => {
                st.state = "error".into();
                st.error = format!("{e:#}");
                state.log(format!("[mcp] {} failed: {}", c.name, st.error));
            }
        }
        mcp.status.lock().insert(c.name.clone(), st);
    }
    let _ = app.emit("mcp-status", mcp.statuses(&state));
}

/// Tool definitions for the model from every running server (sorted by server: a stable prompt).
pub async fn definitions(app: &AppHandle) -> Vec<Value> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    if parse_config(&state.settings.read().mcp_config).map(|c| c.iter().all(|s| s.disabled)).unwrap_or(true) {
        return vec![];
    }
    connect(app, false).await;
    let servers = state.mcp.servers.lock();
    let mut names: Vec<&String> = servers.keys().collect();
    names.sort();
    let mut v = Vec::new();
    for n in names {
        let s = &servers[n];
        for t in &s.tools {
            let desc = if t.description.is_empty() { format!("Tool `{}` of the MCP server `{}`.", t.name, n) } else { format!("[MCP server `{n}`] {}", t.description) };
            v.push(json!({"type": "function", "function": {"name": t.exposed, "description": desc, "parameters": t.schema}}));
        }
    }
    v
}

pub fn is_mcp_tool(name: &str) -> bool {
    name.starts_with("mcp__")
}

/// Runs an MCP tool for the model (after the user allowed it, unless the server is trusted).
pub async fn call(ctx: &crate::tools::ToolCtx<'_>, call_id: &str, exposed: &str, args: &Value) -> Result<crate::tools::ToolOutput> {
    let state = ctx.app.state::<Arc<AppState>>().inner().clone();
    let found = {
        let servers = state.mcp.servers.lock();
        servers.values().find_map(|s| s.tools.iter().find(|t| t.exposed == exposed).map(|t| (s.clone(), t.name.clone())))
    };
    let (server, tool) = found.ok_or_else(|| anyhow!("the MCP tool `{exposed}` is not available (its server is not running)"))?;
    if !server.alive() {
        return Err(anyhow!("the MCP server `{}` has stopped; reconnect it in Settings", server.cfg.name));
    }
    let args = if args.is_object() { args.clone() } else { json!({}) };
    if !server.cfg.trust {
        let all = serde_json::to_string_pretty(&args).unwrap_or_default();
        let mut shown: String = all.chars().take(1500).collect();
        // (say so when something is not shown: the user decides by this text)
        let hidden = all.chars().count().saturating_sub(1500);
        if hidden > 0 {
            shown.push_str(&format!("\n… and {hidden} more characters that are not shown here"));
        }
        let command = format!("{} › {}\n{}", server.cfg.name, tool, shown);
        crate::codetools::confirm(ctx.app, ctx.chat_id, call_id, &format!("mcp:{}", server.cfg.name), &command, "", ctx.cancel).await?;
    }
    let r = server.request("tools/call", json!({"name": tool, "arguments": args}), CALL_TIMEOUT, Some(ctx.cancel)).await?;
    let (text, is_error) = result_text(&r);
    let display = json!({"kind": "mcp", "server": server.cfg.name, "tool": tool, "ok": !is_error});
    Ok(crate::tools::ToolOutput { content: if text.is_empty() { "(no output)".into() } else { text }, display, ok: !is_error })
}

/// A `tools/call` result as text for the model: text parts as they are, other parts described.
fn result_text(r: &Value) -> (String, bool) {
    let mut parts = Vec::new();
    for c in r["content"].as_array().into_iter().flatten() {
        match c["type"].as_str().unwrap_or("") {
            "text" => parts.push(c["text"].as_str().unwrap_or("").to_string()),
            "image" | "audio" => parts.push(format!("[{} ({}) - not shown]", c["type"].as_str().unwrap_or(""), c["mimeType"].as_str().unwrap_or("?"))),
            "resource" => {
                let res = &c["resource"];
                parts.push(res["text"].as_str().map(String::from).unwrap_or_else(|| format!("[resource {}]", res["uri"].as_str().unwrap_or("?"))));
            }
            "resource_link" => parts.push(format!("[resource {} {}]", c["name"].as_str().unwrap_or(""), c["uri"].as_str().unwrap_or(""))),
            _ => {}
        }
    }
    if parts.is_empty() {
        if let Some(s) = r.get("structuredContent").filter(|s| !s.is_null()) {
            parts.push(s.to_string());
        }
    }
    (parts.join("\n"), r["isError"].as_bool().unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_rows_round_trip() {
        assert_eq!(split_command(r#"npx -y @scope/srv "C:/My Notes" """#), vec!["npx", "-y", "@scope/srv", "C:/My Notes", ""]);
        assert_eq!(join_command("npx", &["-y".into(), "C:/My Notes".into()]), r#"npx -y "C:/My Notes""#);
        assert_eq!(parse_pairs("A=1; Authorization: Bearer x:y ;bad"), vec![("A".into(), "1".into()), ("Authorization".into(), "Bearer x:y".into())]);
        let text = r#"{"mcpServers": {"b": {"url": "https://x/mcp", "headers": {"Authorization": "Bearer k"}, "disabled": true}, "a": {"command": "npx", "args": ["-y", "pkg"], "env": {"K": "v"}, "cwd": "C:/w", "trust": true}}}"#;
        let servers = parse_config(text).unwrap();
        assert_eq!(parse_config(&to_config(&servers)).unwrap(), servers);
        assert_eq!(to_config(&[]), "");
    }

    #[test]
    fn config_accepts_the_usual_shapes() {
        let c = parse_config(r#"{"mcpServers": {"b": {"url": "https://x/mcp", "headers": {"Authorization": "Bearer k"}}, "a": {"command": "npx", "args": ["-y", "pkg"], "env": {"K": "v"}, "trust": true}}}"#).unwrap();
        assert_eq!(c.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["a", "b"], "sorted");
        assert_eq!(c[0].command.as_deref(), Some("npx"));
        assert_eq!(c[0].args, ["-y", "pkg"]);
        assert_eq!(c[0].env, [("K".to_string(), "v".to_string())]);
        assert!(c[0].trust && !c[1].trust);
        assert_eq!(c[1].headers[0].1, "Bearer k");
        assert_eq!(parse_config(r#"{"x": {"command": "srv"}}"#).unwrap().len(), 1, "a bare map works too");
        assert!(parse_config("").unwrap().is_empty());
        assert!(parse_config("{").is_err());
        assert!(parse_config(r#"{"mcpServers": {"x": {}}}"#).is_err(), "needs command or url");
        assert!(parse_config(r#"{"mcpServers": {"x": {"url": "file:///etc"}}}"#).is_err());
    }

    #[test]
    fn exposed_names_are_valid_tool_names() {
        assert_eq!(exposed_name("my files", "read.file"), "mcp__my_files__read_file");
        assert!(exposed_name(&"s".repeat(50), &"t".repeat(50)).len() <= 64);
        assert!(is_mcp_tool("mcp__a__b") && !is_mcp_tool("read_file"));
    }

    #[test]
    fn results_become_text() {
        let r = json!({"content": [{"type": "text", "text": "hello"}, {"type": "image", "mimeType": "image/png", "data": "…"}], "isError": false});
        assert_eq!(result_text(&r), ("hello\n[image (image/png) - not shown]".to_string(), false));
        let r = json!({"content": [], "structuredContent": {"n": 1}, "isError": true});
        assert_eq!(result_text(&r), ("{\"n\":1}".to_string(), true));
        assert_eq!(find_reply(&json!([{"id": 1, "method": "x"}, {"id": 2, "result": {}}]), 2), Some(json!({"id": 2, "result": {}})));
        assert_eq!(find_reply(&json!({"id": 3, "result": 1}), 2), None);
    }

    /// A real stdio server: a tiny MCP server written as a script for the shell this system has,
    /// started like any configured server (handshake, tools/list, tools/call).
    #[test]
    fn talks_to_a_stdio_server() {
        let dir = std::env::temp_dir().join(format!("lumen-mcp-{}", crate::state::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("server.js");
        std::fs::write(&script, TEST_SERVER_JS).unwrap();
        let Ok(node) = std::process::Command::new(find_program("node")).arg("--version").output() else {
            eprintln!("node is not installed - skipped");
            return;
        };
        assert!(node.status.success());
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let state = AppState::new().unwrap();
            let cfg = ServerConfig { name: "echo".into(), command: Some("node".into()), args: vec![script.to_string_lossy().into()], env: vec![], cwd: None, url: None, headers: vec![], trust: true, disabled: false };
            let server = start(&state, &cfg).await.unwrap();
            assert_eq!(server.tools.len(), 1);
            assert_eq!(server.tools[0].exposed, "mcp__echo__echo");
            let r = server.request("tools/call", json!({"name": "echo", "arguments": {"text": "hi"}}), Duration::from_secs(10), None).await.unwrap();
            assert_eq!(result_text(&r), ("echo: hi".to_string(), false));
            server.shutdown();
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Like an MCP server behind a proxy that redirects (301) to its real address, which answers only POST
    /// (a GET gets 405, as akulavbox does): the handshake and a call still work, and the new address is kept.
    #[test]
    fn http_server_behind_a_redirect() {
        use tokio::io::AsyncReadExt;
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            tokio::spawn(async move {
                loop {
                    let Ok((mut s, _)) = l.accept().await else { break };
                    tokio::spawn(async move {
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 4096];
                        // read the head, then the body by Content-Length
                        let (head, body) = loop {
                            let n = s.read(&mut chunk).await.unwrap_or(0);
                            if n == 0 { return; }
                            buf.extend_from_slice(&chunk[..n]);
                            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                let head = String::from_utf8_lossy(&buf[..i]).to_string();
                                let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                                while buf.len() < i + 4 + len {
                                    let n = s.read(&mut chunk).await.unwrap_or(0);
                                    if n == 0 { break; }
                                    buf.extend_from_slice(&chunk[..n]);
                                }
                                break (head, String::from_utf8_lossy(&buf[i + 4..]).to_string());
                            }
                        };
                        let first = head.lines().next().unwrap_or("").to_string();
                        let reply = |status: &str, extra: &str, body: &str| format!("HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                        let out = if first.starts_with("POST /old") {
                            reply("301 Moved Permanently", "Location: /mcp\r\n", "")
                        } else if first.starts_with("GET /mcp") {
                            reply("405 Method Not Allowed", "Allow: POST\r\n", r#"{"error":"Use POST"}"#)
                        } else if first.starts_with("POST /mcp") {
                            let m: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                            match m["method"].as_str() {
                                Some("initialize") => reply("200 OK", "", &json!({"jsonrpc": "2.0", "id": m["id"], "result": {"protocolVersion": PROTOCOL, "capabilities": {"tools": {}}, "serverInfo": {"name": "box", "version": "1"}}}).to_string()),
                                Some("tools/list") => reply("200 OK", "", &json!({"jsonrpc": "2.0", "id": m["id"], "result": {"tools": [{"name": "ping", "inputSchema": {"type": "object"}}]}}).to_string()),
                                Some("tools/call") => reply("200 OK", "", &json!({"jsonrpc": "2.0", "id": m["id"], "result": {"content": [{"type": "text", "text": "pong"}]}}).to_string()),
                                _ => reply("202 Accepted", "", ""),
                            }
                        } else {
                            reply("404 Not Found", "", "")
                        };
                        let _ = s.write_all(out.as_bytes()).await;
                    });
                }
            });
            let state = AppState::new().unwrap();
            let cfg = ServerConfig { name: "box".into(), command: None, args: vec![], env: vec![], cwd: None, url: Some(format!("http://127.0.0.1:{port}/old")), headers: vec![("Authorization".into(), "Bearer t".into())], trust: false, disabled: false };
            let server = start(&state, &cfg).await.expect("handshake through the redirect");
            assert_eq!(server.tools.len(), 1);
            if let Conn::Http { url, .. } = &server.conn {
                assert_eq!(*url.lock(), format!("http://127.0.0.1:{port}/mcp"), "the redirected address is kept");
            }
            let r = server.request("tools/call", json!({"name": "ping", "arguments": {}}), Duration::from_secs(10), None).await.unwrap();
            assert_eq!(result_text(&r).0, "pong");
        });
    }

    #[test]
    fn redirects_stay_on_the_same_host() {
        assert_eq!(redirect_target("http://box.lan/old", "/mcp").unwrap(), "http://box.lan/mcp");
        assert_eq!(redirect_target("http://box.lan/mcp", "https://box.lan/mcp").unwrap(), "https://box.lan/mcp");
        assert!(redirect_target("https://box.lan/mcp", "https://evil.example/mcp").is_err(), "no token to another site");
        assert!(redirect_target("https://box.lan/mcp", "http://box.lan/mcp").is_err(), "no downgrade to http");
    }

    const TEST_SERVER_JS: &str = r#"
const rl = require('readline').createInterface({ input: process.stdin });
const send = (m) => process.stdout.write(JSON.stringify(m) + '\n');
rl.on('line', (line) => {
  const m = JSON.parse(line);
  if (m.id === undefined) return;
  if (m.method === 'initialize') send({ jsonrpc: '2.0', id: m.id, result: { protocolVersion: m.params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'echo', version: '1' } } });
  else if (m.method === 'tools/list') send({ jsonrpc: '2.0', id: m.id, result: { tools: [{ name: 'echo', description: 'Echoes text', inputSchema: { type: 'object', properties: { text: { type: 'string' } } } }] } });
  else if (m.method === 'tools/call') send({ jsonrpc: '2.0', id: m.id, result: { content: [{ type: 'text', text: 'echo: ' + m.params.arguments.text }] } });
  else send({ jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'no' } });
});
"#;
}