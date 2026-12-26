//! The project map: what is in a project's folder, what each file is for, its main definitions and how much the rest
//! uses them, small enough for the system prompt. The model starts from it instead of listing folders and opening files
//! to find its way. Everything but the short descriptions comes from the files themselves (no model, well under a second
//! for most projects) and only changed files are read again. The descriptions (`describe`) are written by the chat model
//! while it has nothing else to do, for the files that don't say themselves what they are.

use anyhow::Result;
use regex::Regex;
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use crate::codetools::{def_regex, ext_of};
use crate::db::Project;
use crate::host::{AppHandle, Emitter, Manager};
use crate::state::AppState;

/// Files read for their content; a bigger project still lists the others by name.
const MAX_SCANNED: usize = 4000;
/// Files that get a description from the model, the most used first.
const MAX_NOTES: usize = 200;
/// A chat whose context is bigger than this is not pushed out of the model's memory for descriptions: reading it again
/// would take the time they are meant to save.
const SMALL_CHAT: u32 = 12_000;

/// What one file says about itself.
pub struct Scan {
    mtime: i64,
    size: u64,
    lines: usize,
    /// its own first comment, heading or description
    what: String,
    /// names it defines, with their lines
    defs: Vec<(String, usize)>,
    /// the identifiers in it, hashed (`mentions`)
    words: HashSet<u64>,
}

pub type Scans = HashMap<String, Arc<Scan>>;

pub struct ProjectMap {
    pub files: BTreeMap<String, Arc<Scan>>,
    /// file → the files that use something it defines
    users: HashMap<String, Vec<String>>,
    /// file → its definitions (name, line, in how many other files), most used first
    defs: HashMap<String, Vec<(String, usize, usize)>>,
}

fn hash(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Languages that can call each other: a name in Rust says nothing about the same word in JavaScript.
fn family(ext: &str) -> &str {
    match ext {
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "mts" | "cts" | "vue" | "svelte" | "html" | "htm" => "js",
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "m" | "mm" => "c",
        "java" | "kt" | "kts" | "scala" => "java",
        "py" | "pyi" => "py",
        e => e,
    }
}

/// The identifiers a file mentions. A plain word (`copy`, `page`) only counts where it is called or a path starts with
/// it, not after a dot: otherwise every variable and comment with that word would look like a use.
fn mentions(ext: &str, text: &str) -> HashSet<u64> {
    let fam = family(ext);
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut out = HashSet::new();
    let mut rest = text;
    let mut before = ' ';
    while let Some(start) = rest.find(ident) {
        before = rest[..start].chars().next_back().unwrap_or(before);
        rest = &rest[start..];
        let end = rest.find(|c| !ident(c)).unwrap_or(rest.len());
        let (w, after) = rest.split_at(end);
        let plain = w.chars().all(|c| c.is_lowercase());
        if w.len() >= 4 && (!plain || before != '.' && (after.starts_with('(') || after.starts_with("::"))) {
            out.insert(hash(&format!("{fam} {w}")));
        }
        rest = after;
        before = ' ';
    }
    out
}

/// Files without prose or definitions worth reading.
fn is_data(ext: &str) -> bool {
    matches!(ext, "json" | "csv" | "tsv" | "lock" | "log" | "srt" | "vtt" | "svg" | "xml" | "pdf" | "docx" | "env" | "gitignore" | "editorconfig" | "ipynb")
}

fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max).collect();
    format!("{}…", cut.rsplit_once(' ').map(|(a, _)| a).unwrap_or(&cut))
}

/// The first sentence(s) of a text, up to about 140 characters.
fn first_sentence(s: &str) -> String {
    let s = s.replace("**", "").split_whitespace().collect::<Vec<_>>().join(" ");
    let end = s.match_indices(". ").map(|(i, _)| i).find(|i| *i > 25);
    clip(end.map(|i| &s[..i]).unwrap_or(&s), 140).trim_end_matches(['.', ':']).to_string()
}

/// What a file says it is: the comment at its top, a Markdown heading with its first paragraph, a manifest's description.
fn own_words(rel: &str, ext: &str, text: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let quoted = |key: &str| {
        let re = Regex::new(&format!(r#"(?m)^\s*"?{key}"?\s*[:=]\s*"([^"]+)""#)).ok()?;
        Some(re.captures(text)?[1].to_string())
    };
    if matches!(name, "package.json" | "Cargo.toml" | "pyproject.toml" | "composer.json") {
        return clip(&quoted("description").unwrap_or_default(), 140);
    }
    if matches!(ext, "md" | "markdown" | "mdx" | "rst" | "txt") {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['<', '!', '[', '|', '-', '=', '`']));
        let Some(first) = lines.next() else { return String::new() };
        let head = first.trim_start_matches('#').trim();
        return match lines.find(|l| !l.starts_with('#')) {
            Some(p) if first.starts_with('#') => clip(&format!("{head}: {}", first_sentence(p)), 140),
            _ => first_sentence(head),
        };
    }
    if matches!(ext, "html" | "htm") {
        let title = text.split_once("<title>").and_then(|(_, r)| r.split_once("</title>")).map(|(t, _)| t).unwrap_or("");
        return clip(title, 140);
    }
    // the first comment block, before any code
    let mut said: Vec<String> = Vec::new();
    let mut block: Option<&str> = None;
    for line in text.trim_start_matches('\u{feff}').lines().take(60) {
        let l = line.trim();
        if let Some(end) = block {
            let done = l.contains(end);
            said.push(l.split(end).next().unwrap_or("").trim_start_matches('*').trim().to_string());
            if done {
                break;
            }
            continue;
        }
        if l.is_empty() || l.starts_with("#!") {
            if said.iter().any(|s| !s.is_empty()) {
                break;
            }
            continue;
        }
        let open = [("/*", "*/"), ("<#", "#>"), ("<!--", "-->"), ("\"\"\"", "\"\"\""), ("'''", "'''")].into_iter().find(|(o, _)| l.starts_with(o));
        if let Some((o, end)) = open {
            let rest = l[o.len()..].trim_start_matches(['*', '!']).trim();
            said.push(rest.split(end).next().unwrap_or("").trim().to_string());
            if rest.contains(end) {
                break;
            }
            block = Some(end);
            continue;
        }
        let hash_comment = matches!(ext, "py" | "pyi" | "rb" | "sh" | "bash" | "zsh" | "ps1" | "psm1" | "yml" | "yaml" | "toml" | "r" | "pl" | "jl" | "tf" | "cmake" | "make" | "mk" | "ex" | "exs" | "nix" | "nim") || ext.is_empty();
        let rest = if ext == "rs" {
            // (a `///` or `//` there belongs to the first item)
            l.strip_prefix("//!")
        } else if hash_comment {
            l.strip_prefix('#')
        } else if matches!(ext, "sql" | "lua" | "hs" | "elm") {
            l.strip_prefix("--")
        } else if matches!(ext, "bat" | "cmd") {
            l.strip_prefix("::").or_else(|| l.strip_prefix("rem ")).or_else(|| l.strip_prefix("REM "))
        } else {
            l.strip_prefix("//")
        };
        match rest {
            Some(r) => said.push(r.trim_start_matches(['/', '#']).trim().to_string()),
            None if l.starts_with("@echo") || l.starts_with("'use ") || l.starts_with("\"use ") || l.starts_with("<?php") || (ext == "rs" && l.starts_with("#![")) => {}
            None => break,
        }
    }
    let said = said.join(" ");
    let low = said.to_lowercase();
    if ["copyright", "license", "eslint", "generated by", "spdx", "-*-", "@ts-"].iter().any(|w| low.contains(w)) || said.chars().filter(|c| c.is_alphabetic()).count() < 8 {
        return String::new();
    }
    first_sentence(&said)
}

/// The names a file defines (tests at the end of a Rust file left out).
fn definitions(ext: &str, text: &str) -> Vec<(String, usize)> {
    static NAME: OnceLock<Regex> = OnceLock::new();
    static CALL: OnceLock<Regex> = OnceLock::new();
    let name = NAME.get_or_init(|| {
        Regex::new(r"\b(?:fn|func|fun|function\*?|def|class|struct|enum|union|trait|interface|type|namespace|module|record|object|extension|const|static|macro_rules!|var|let|sub|proc|filter|#define)\s+(?:mut\s+)?(?:\([^)]*\)\s*)?(?:self\.)?([A-Za-z_$][\w$]*(?:-\w+)*)").expect("name regex")
    });
    let call = CALL.get_or_init(|| Regex::new(r"([A-Za-z_$][\w$]*)\s*\(").expect("call regex"));
    if matches!(ext, "md" | "markdown" | "mdx" | "rst" | "txt" | "css" | "scss" | "less" | "html" | "htm" | "toml" | "yml" | "yaml" | "ini" | "conf") {
        return Vec::new();
    }
    let re = def_regex(ext);
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        if ext == "rs" && l.starts_with("mod tests") {
            break;
        }
        if l.len() > 400 || !re.is_match(l) || l.trim_start().starts_with("impl") || ext == "rs" && l.trim_start().trim_start_matches("pub ").starts_with("mod ") {
            continue;
        }
        let Some(n) = name.captures(l).or_else(|| call.captures(l)).map(|c| c[1].to_string()) else { continue };
        if n.len() > 1 && !matches!(n.as_str(), "if" | "for" | "while" | "switch" | "catch" | "return" | "constructor") {
            out.push((n, i + 1));
        }
        if out.len() >= 600 {
            break;
        }
    }
    out
}

fn scan(folder: &Path, rel: &str, mtime: i64, size: u64) -> Scan {
    let full = folder.join(rel);
    let ext = ext_of(&full);
    let mut s = Scan { mtime, size, lines: 0, what: String::new(), defs: Vec::new(), words: HashSet::new() };
    if matches!(ext.as_str(), "pdf" | "docx") {
        return s;
    }
    let Some(text) = crate::codetools::read_text(&full) else { return s };
    s.lines = text.lines().count();
    s.what = own_words(rel, &ext, &text);
    if !is_data(&ext) {
        s.defs = definitions(&ext, &text);
        if crate::extract::is_code(&full) {
            s.words = mentions(&ext, &text);
        }
    }
    s
}

/// Reads the folder: files that didn't change since `old` keep what is known about them.
pub fn build(folder: &Path, old: &Scans) -> ProjectMap {
    let mut files = BTreeMap::new();
    let mut read = 0;
    for (rel, mtime, size) in crate::rag::walk(folder) {
        let s = match old.get(&rel) {
            Some(s) if s.mtime == mtime && s.size == size => s.clone(),
            _ if read < MAX_SCANNED => {
                read += 1;
                Arc::new(scan(folder, &rel, mtime, size))
            }
            _ => Arc::new(Scan { mtime: -1, size, lines: 0, what: String::new(), defs: Vec::new(), words: HashSet::new() }),
        };
        files.insert(rel, s);
    }
    // a name defined in one file only tells who uses that file; one defined in several (`new`, `main`) tells nothing
    let key = |rel: &str, n: &str| hash(&format!("{} {n}", family(&ext_of(Path::new(rel)))));
    let mut homes: HashMap<u64, Option<&str>> = HashMap::new();
    for (rel, s) in &files {
        for (n, _) in s.defs.iter().filter(|(n, _)| n.len() >= 4) {
            homes.entry(key(rel, n)).and_modify(|h| if *h != Some(rel.as_str()) { *h = None }).or_insert(Some(rel));
        }
    }
    let mut by_word: HashMap<u64, Vec<&str>> = HashMap::new();
    for (rel, s) in &files {
        for w in s.words.iter().filter(|w| homes.get(w).is_some_and(|h| h.is_some())) {
            by_word.entry(*w).or_default().push(rel);
        }
    }
    let (mut users, mut defs) = (HashMap::new(), HashMap::new());
    for (rel, s) in &files {
        let mut who: HashSet<&str> = HashSet::new();
        let mut seen = HashSet::new();
        let mut list: Vec<(String, usize, usize)> = Vec::new();
        for (n, line) in s.defs.iter().filter(|(n, _)| seen.insert(n.as_str())) {
            let mut uses = 0;
            if homes.get(&key(rel, n)).is_some_and(|h| h.is_some()) {
                for f in by_word.get(&key(rel, n)).into_iter().flatten().filter(|f| **f != rel) {
                    uses += 1;
                    who.insert(f);
                }
            }
            list.push((n.clone(), *line, uses));
        }
        list.sort_by_key(|d| std::cmp::Reverse(d.2));
        let mut who: Vec<String> = who.into_iter().map(str::to_string).collect();
        who.sort();
        users.insert(rel.clone(), who);
        defs.insert(rel.clone(), list);
    }
    ProjectMap { files, users, defs }
}

impl ProjectMap {
    fn weight(&self, rel: &str) -> f32 {
        let Some(s) = self.files.get(rel) else { return 0. };
        let low = rel.to_lowercase();
        let name = low.rsplit('/').next().unwrap_or(&low);
        let mut w = 1. + self.users.get(rel).map(Vec::len).unwrap_or(0) as f32 * 2. + s.lines.min(1500) as f32 / 300.;
        let depth = rel.matches('/').count();
        if depth == 0 && (name.starts_with("readme") || matches!(name, "package.json" | "cargo.toml" | "pyproject.toml" | "makefile" | "dockerfile")) {
            w += 8.;
        }
        if name.starts_with("main.") || name.starts_with("index.") || name.starts_with("app.") {
            w += 4.;
        }
        let aside = ["test", "spec", "fixture", "example", "vendor", "generated", "third_party", ".min."].iter().any(|p| low.contains(p)) || is_data(&ext_of(Path::new(rel)));
        w * if aside { 0.25 } else { 1. } / (1. + depth as f32 * 0.05)
    }

    /// The files, the most useful to know first.
    fn ranked(&self) -> Vec<&str> {
        let mut v: Vec<(&str, f32)> = self.files.keys().map(|f| (f.as_str(), self.weight(f))).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
        v.into_iter().map(|(f, _)| f).collect()
    }

    /// What `rel` is for: its own words, or the model's description.
    pub fn about<'a>(&'a self, rel: &str, notes: &'a HashMap<String, String>) -> &'a str {
        match self.files.get(rel).map(|s| s.what.as_str()) {
            Some(w) if w.len() >= 25 => w,
            own => notes.get(rel).map(String::as_str).filter(|n| !n.is_empty()).or(own).unwrap_or(""),
        }
    }

    /// The map as text, at most about `max` characters: every folder, the most used files with what they are for and
    /// their main definitions, the others by name or only counted.
    pub fn render(&self, notes: &HashMap<String, String>, max: usize) -> String {
        if self.files.is_empty() {
            return "(no text files)".into();
        }
        let split = |f: &str| f.rsplit_once('/').map(|(d, n)| (d.to_string(), n.to_string())).unwrap_or((String::new(), f.to_string()));
        let ranked = self.ranked();
        let mut used = 0;
        // the folders, those with the most useful files first
        let mut dirs: Vec<String> = Vec::new();
        for f in &ranked {
            let d = split(f).0;
            if !dirs.contains(&d) {
                if used + d.len() > max * 3 / 10 {
                    continue;
                }
                used += d.len() + 20;
                dirs.push(d);
            }
        }
        let main_defs = |f: &str| -> String {
            let mut top: Vec<&(String, usize, usize)> = self.defs.get(f).into_iter().flatten().take(7).collect();
            top.sort_by_key(|d| d.1);
            top.iter().map(|(n, l, _)| format!("{n}:{l}")).collect::<Vec<_>>().join(" ")
        };
        let mut level: HashMap<&str, u8> = HashMap::new();
        for (l, share) in [(1u8, 55), (2, 85), (3, 100)] {
            for f in &ranked {
                let (d, n) = split(f);
                if level.get(f).copied().unwrap_or(0) != l - 1 && l != 3 || !level.contains_key(f) && l > 1 || !dirs.contains(&d) {
                    continue;
                }
                let cost = match l {
                    1 => n.len() + 12,
                    2 => self.about(f, notes).len(),
                    _ => main_defs(f).len(),
                };
                if cost > 0 && used + cost + 4 <= max * share / 100 {
                    used += cost + 4;
                    // (3 = 2 bits: with or without a description)
                    *level.entry(f).or_insert(0) |= if l == 3 { 4 } else { l };
                }
            }
        }
        let mut out = String::new();
        let mut hidden = (0, 0);
        let mut all: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for f in self.files.keys() {
            all.entry(split(f).0).or_default().push(f);
        }
        for (d, files) in all {
            if !dirs.contains(&d) {
                hidden = (hidden.0 + 1, hidden.1 + files.len());
                continue;
            }
            let shown = files.iter().filter(|f| level.contains_key(**f)).count();
            let indent = if d.is_empty() { "" } else { "  " };
            if !d.is_empty() {
                out.push_str(&format!("{d}/{}\n", if shown == 0 { format!(" ({} files)", files.len()) } else { String::new() }));
            }
            for f in &files {
                let Some(l) = level.get(f) else { continue };
                let s = &self.files[*f];
                let users = self.users.get(*f).map(Vec::len).unwrap_or(0);
                let mut facts = Vec::new();
                if s.lines > 0 {
                    facts.push(s.lines.to_string());
                }
                if users > 0 {
                    facts.push(format!("used by {users}"));
                }
                out.push_str(&format!("{indent}{}", split(f).1));
                if !facts.is_empty() {
                    out.push_str(&format!(" ({})", facts.join(", ")));
                }
                if l & 2 != 0 {
                    out.push_str(&format!(" {}", self.about(f, notes)));
                }
                if l & 4 != 0 {
                    out.push_str(&format!(" [{}]", main_defs(f)));
                }
                out.push('\n');
            }
            if shown > 0 && shown < files.len() {
                out.push_str(&format!("{indent}+{} more files\n", files.len() - shown));
            }
        }
        if hidden.0 > 0 {
            out.push_str(&format!("+{} more folders with {} files\n", hidden.0, hidden.1));
        }
        out.trim_end().to_string()
    }

    /// Who uses a file and what it uses, for `file_outline`.
    pub fn links(&self, rel: &str) -> String {
        let list = |mut v: Vec<&str>| {
            let more = v.len().saturating_sub(12);
            v.truncate(12);
            format!("{}{}", v.join(", "), if more > 0 { format!(" +{more} more") } else { String::new() })
        };
        let by: Vec<&str> = self.users.get(rel).into_iter().flatten().map(String::as_str).collect();
        let mut uses: Vec<&str> = self.users.iter().filter(|(_, u)| u.iter().any(|x| x == rel)).map(|(f, _)| f.as_str()).collect();
        uses.sort();
        let mut out = String::new();
        if !by.is_empty() {
            out.push_str(&format!("Used by: {}\n", list(by)));
        }
        if !uses.is_empty() {
            out.push_str(&format!("Uses: {}\n", list(uses)));
        }
        out
    }

    /// Where the names in a question are defined: (file, line).
    pub fn defined(&self, question: &str) -> Vec<(&str, usize)> {
        let words: HashSet<&str> = question.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).filter(|w| w.len() >= 4).collect();
        let mut v: Vec<(&str, usize, usize)> = Vec::new();
        for (f, defs) in &self.defs {
            v.extend(defs.iter().filter(|d| words.contains(d.0.as_str())).map(|d| (f.as_str(), d.1, d.2)));
        }
        v.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(b.0)));
        v.truncate(8);
        v.into_iter().map(|(f, l, _)| (f, l)).collect()
    }
}

// ------------------------------------------------------------------ kept per project and per chat

/// The project's map, brought up to date with the folder.
pub async fn current(state: &Arc<AppState>, p: &Project) -> Result<Arc<ProjectMap>> {
    let old: Scans = state.maps.lock().get(&p.id).map(|m| m.files.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    let folder = p.folder.clone();
    let m = Arc::new(tokio::task::spawn_blocking(move || build(Path::new(&folder), &old)).await?);
    state.maps.lock().insert(p.id.clone(), m.clone());
    Ok(m)
}

pub fn notes(state: &AppState, pid: &str) -> HashMap<String, String> {
    let c = state.db.0.lock();
    let Ok(mut st) = c.prepare("SELECT path, text FROM notes WHERE project_id=?1") else { return HashMap::new() };
    let rows = st.query_map([pid], |r| Ok((r.get(0)?, r.get(1)?)));
    rows.map(|r| r.flatten().collect()).unwrap_or_default()
}

/// How much of the context the map may take: a twentieth, 700 to 4000 tokens.
pub fn room(budget: u32) -> usize {
    (budget as usize / 20).clamp(700, 4000) * 3
}

/// Fixes the map a chat works with. It stays the same while the model that read it is loaded: a changed system prompt
/// makes the model read the whole conversation again (minutes for a long one). `again`: the prompt changes anyway.
pub async fn prepare(state: &Arc<AppState>, chat_id: &str, p: &Project, budget: u32, again: bool) {
    let key = format!("{}|{}", p.id, state.llm_url().unwrap_or_default());
    if !again && state.chat_maps.lock().get(chat_id).is_some_and(|(k, _)| *k == key) {
        return;
    }
    *state.map_wanted.lock() = Some(p.id.clone());
    match current(state, p).await {
        Ok(m) => {
            let text = m.render(&notes(state, &p.id), room(budget));
            state.chat_maps.lock().insert(chat_id.to_string(), (key, text));
        }
        Err(e) => state.log(format!("[map] {}: {e}", p.name)),
    }
}

/// The map in a chat's system prompt (None before its first message to this project).
pub fn for_chat(state: &AppState, chat_id: &str, pid: &str) -> Option<String> {
    state.chat_maps.lock().get(chat_id).filter(|(k, _)| k.split('|').next() == Some(pid)).map(|(_, t)| t.clone())
}

// ------------------------------------------------------------------ descriptions by the model

/// Files that need a description, the most useful first: they don't say themselves what they are, and have none yet (or
/// changed a lot since).
fn undescribed(state: &AppState, pid: &str, m: &ProjectMap) -> Vec<String> {
    let known: HashMap<String, i64> = {
        let c = state.db.0.lock();
        let Ok(mut st) = c.prepare("SELECT path, size FROM notes WHERE project_id=?1") else { return Vec::new() };
        let rows = st.query_map([pid], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.map(|r| r.flatten().collect()).unwrap_or_default()
    };
    let same = |a: i64, b: i64| (a - b).abs() * 4 <= a.max(b);
    m.ranked()
        .into_iter()
        .filter(|f| {
            let s = &m.files[*f];
            let ext = ext_of(Path::new(f));
            s.what.len() < 25 && s.size > 40 && (!is_data(&ext) || matches!(ext.as_str(), "pdf" | "docx"))
        })
        .take(MAX_NOTES)
        .filter(|f| known.get(*f).is_none_or(|k| !same(*k, m.files[*f].size as i64)))
        .map(str::to_string)
        .collect()
}

/// Called every second: describes a few files when the model is loaded and nobody needs it.
pub fn idle(app: &AppHandle, state: &Arc<AppState>) {
    let quiet = |s: &AppState| s.generations.lock().is_empty() && !crate::api::in_use();
    if state.map_busy.load(Ordering::Relaxed) || !state.settings.read().describe_files || state.info.read().state != "ready" || !quiet(state) {
        return;
    }
    if crate::state::now_ms() - state.last_activity.load(Ordering::Relaxed) < 6000 {
        return;
    }
    let Some(pid) = state.map_wanted.lock().clone() else { return };
    // (the chat used last is what the model has in memory)
    let last = state.db.all_chats().ok().and_then(|c| c.into_iter().max_by_key(|c| c.updated)).map(|c| c.ctx_used).unwrap_or(0);
    if last > SMALL_CHAT || state.map_busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let (app, state) = (app.clone(), state.clone());
    crate::host::async_runtime::spawn(async move {
        let cancel = AtomicBool::new(false);
        let r = {
            let work = describe(&state, &pid, &cancel);
            tokio::pin!(work);
            loop {
                tokio::select! {
                    r = &mut work => break r,
                    // somebody wants the model: step aside at once
                    _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => if !quiet(&state) || !state.settings.read().describe_files {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
        };
        match r {
            Ok(0) if !cancel.load(Ordering::Relaxed) => *state.map_wanted.lock() = None, // (all done)
            Ok(_) => {}
            Err(e) => {
                state.log(format!("[map] describing files failed: {e}"));
                *state.map_wanted.lock() = None;
            }
        }
        state.map_busy.store(false, Ordering::SeqCst);
        let _ = app.emit("map-progress", json!({"project_id": pid}));
    });
}

/// One request to the model for the next few files. Returns how many it was about.
pub async fn describe(state: &Arc<AppState>, pid: &str, cancel: &AtomicBool) -> Result<usize> {
    let Some(p) = state.db.project(pid)? else { return Ok(0) };
    let m = current(state, &p).await?;
    let todo = undescribed(state, pid, &m);
    if todo.is_empty() {
        return Ok(0);
    }
    let max = (state.info.read().n_ctx.max(4096) as usize * 3 / 2).min(20_000);
    let (mut input, mut batch) = (String::new(), Vec::new());
    for f in todo.into_iter().take(8) {
        let full = Path::new(&p.folder).join(&f);
        let text = tokio::task::spawn_blocking(move || crate::extract::extract(&full)).await?.unwrap_or_default();
        let names = m.defs.get(&f).into_iter().flatten().take(20).map(|d| d.0.as_str()).collect::<Vec<_>>().join(", ");
        let head: String = text.chars().take(1500).collect();
        let part = format!("=== {f} ===\n{}{head}\n\n", if names.is_empty() { String::new() } else { format!("defines: {names}\n") });
        if !batch.is_empty() && input.len() + part.len() > max {
            break;
        }
        input.push_str(&part);
        batch.push(f);
    }
    let body = json!({
        "messages": [{"role": "system", "content": crate::prompts::DESCRIBE}, {"role": "user", "content": input}],
        "max_tokens": 80 * batch.len() + 100,
        "temperature": 0.2,
        "chat_template_kwargs": {"enable_thinking": false},
        "response_format": {"type": "json_schema", "json_schema": {"name": "files", "schema": {
            "type": "object", "required": ["files"],
            "properties": {"files": {"type": "array", "minItems": batch.len(), "maxItems": batch.len(), "items": {
                "type": "object", "required": ["path", "what"],
                "properties": {"path": {"type": "string", "enum": batch}, "what": {"type": "string", "maxLength": 160}}
            }}}
        }}},
    });
    let r = crate::llm::stream_chat(state, body, cancel, |_| {}).await?;
    if r.cancelled || cancel.load(Ordering::Relaxed) {
        return Ok(0);
    }
    let v: Value = serde_json::from_str(r.content.trim()).unwrap_or(Value::Null);
    let said: HashMap<&str, &str> = v["files"].as_array().into_iter().flatten().filter_map(|f| Some((f["path"].as_str()?, f["what"].as_str()?))).collect();
    let c = state.db.0.lock();
    for f in &batch {
        // (one it left out is stored empty: not asked again until the file changes)
        let mut what = clip(said.get(f.as_str()).copied().unwrap_or(""), 150);
        // a very small model may only repeat itself: no description is better than that
        let words: Vec<&str> = what.split(' ').collect();
        if words.iter().collect::<HashSet<_>>().len() * 2 < words.len() {
            what.clear();
        }
        c.execute("INSERT OR REPLACE INTO notes(project_id,path,size,text) VALUES(?1,?2,?3,?4)", params![pid, f, m.files[f].size as i64, what.trim_end_matches('.')])?;
    }
    Ok(batch.len())
}

/// What the window shows for a project: the map as a chat gets it, and how far the descriptions are.
pub async fn show(app: AppHandle, pid: String) -> Result<Value, String> {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let p = state.db.project(&pid).map_err(|e| e.to_string())?.ok_or("project not found")?;
    let m = current(&state, &p).await.map_err(|e| e.to_string())?;
    let n = state.info.read().n_ctx;
    let known = notes(&state, &pid);
    let text = m.render(&known, room(if n > 0 { n } else { 65_536 }));
    let (done, todo) = (known.values().filter(|n| !n.is_empty()).count(), undescribed(&state, &pid, &m).len());
    if todo > 0 {
        *state.map_wanted.lock() = Some(pid);
    }
    Ok(json!({"text": text, "described": done, "todo": todo, "tokens": crate::llm::estimate_tokens(&text)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lumen-map-{}", crate::state::new_id()));
        for (f, t) in files {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        d
    }

    #[test]
    fn files_say_what_they_are() {
        for (rel, text, want) in [
            ("a.rs", "//! Reads the mail. And sorts it into folders.\n//! More.\nuse x;", "Reads the mail. And sorts it into folders"),
            ("a.rs", "/// about one item\nfn x() {}", ""),
            ("a.py", "#!/usr/bin/env python\n\"\"\"Talks to the printer.\"\"\"\nimport os", "Talks to the printer"),
            ("a.js", "/**\n * Draws the chart\n * on the page\n */\nconst a = 1;", "Draws the chart on the page"),
            ("a.js", "// Copyright 2020 Somebody\nconst a = 1;", ""),
            ("a.ps1", "# Builds the setup\nparam()", "Builds the setup"),
            ("README.md", "# Lumen\n\n![x](y)\nChat with models on your PC.\n", "Lumen: Chat with models on your PC"),
            ("package.json", "{\n  \"name\": \"x\",\n  \"description\": \"A small tool\"\n}", "A small tool"),
        ] {
            assert_eq!(own_words(rel, &ext_of(Path::new(rel)), text), want, "{rel}: {text}");
        }
    }

    #[test]
    fn the_map_knows_who_uses_what_and_keeps_to_its_size() {
        let d = project(&[
            ("src/mail.rs", "//! Reads and sorts the mail of the user.\npub fn read_mail() {}\nfn new() {}\npub struct Mailbox;\n#[cfg(test)]\nmod tests {\n fn hidden_test() {}\n}"),
            ("src/main.rs", "fn main() { read_mail(); let m = Mailbox; }\nfn new() {}"),
            ("web/app.js", "export function drawChart() {}\nclass Panel {}"),
            ("web/page.js", "drawChart();"),
            ("docs/a.md", "# Notes\nHow it works."),
        ]);
        let m = build(&d, &HashMap::new());
        assert_eq!(m.users["src/mail.rs"], ["src/main.rs"]);
        assert!(m.users["src/main.rs"].is_empty(), "`new` is in both files");
        assert_eq!(m.links("web/page.js"), "Uses: web/app.js\n");
        assert_eq!(m.defined("what does read_mail do?"), [("src/mail.rs", 2)]);
        let t = m.render(&HashMap::from([("web/app.js".into(), "Charts for the page".into())]), 5000);
        assert!(t.contains("  mail.rs (8, used by 1) Reads and sorts the mail of the user [read_mail:2 new:3 Mailbox:4]"), "{t}");
        assert!(t.contains("app.js (2, used by 1) Charts for the page [drawChart:1 Panel:2]") && !t.contains("hidden_test"), "{t}");
        // only what changed is read again
        let old: Scans = m.files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        std::fs::write(d.join("web/page.js"), "nothing here any more").unwrap();
        let m2 = build(&d, &old);
        assert!(Arc::ptr_eq(&m.files["src/mail.rs"], &m2.files["src/mail.rs"]) && m2.users["web/app.js"].is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_big_project_still_fits() {
        let many: Vec<(String, String)> = (0..600).map(|i| (format!("src/part{}/file{i}.py", i % 40), format!("def handle_thing_{i}():\n    pass\n"))).collect();
        let d = project(&many.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
        let m = build(&d, &HashMap::new());
        for max in [2100, 6000, 12000] {
            let t = m.render(&HashMap::new(), max);
            assert!(t.len() <= max + max / 5 && t.len() > max * 2 / 5 && t.contains("more"), "{max}: {}\n{t}", t.len());
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    /// `LUMEN_TEST_DIR`=a project: prints its map and how long it took. `cargo test live_map -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_map() {
        let d = std::env::var("LUMEN_TEST_DIR").unwrap();
        let t = std::time::Instant::now();
        let m = build(Path::new(&d), &HashMap::new());
        let first = t.elapsed();
        let old: Scans = m.files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let t = std::time::Instant::now();
        let m = build(Path::new(&d), &old);
        let text = m.render(&HashMap::new(), room(65_536));
        println!("{text}\n--- {} files, first {first:?}, again {:?}, ~{} tokens", m.files.len(), t.elapsed(), crate::llm::estimate_tokens(&text));
    }
}
