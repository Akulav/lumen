//! Markdown for replies: headings, paragraphs, lists, quotes, tables, rules, fenced code, links and inline
//! bold / italic / code / strikethrough. Math (`$…$`, `$$…$$`, `\(…\)`, `\[…\]`) is turned into readable
//! Unicode (fractions, roots, Greek, super/subscripts, operators): not KaTeX typesetting, but no raw LaTeX
//! either. Mermaid diagrams show their source with a "diagram" label.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    Bold,
    Italic,
    Code,
    Strike,
    Math,
    Link,
}

/// One line of formatted text: plain text plus styled ranges (byte ranges into `text`) and link targets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub spans: Vec<(Range<usize>, Span)>,
    pub links: Vec<(Range<usize>, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, Inline),
    Para(Inline),
    /// indent level, marker ("•" or "3."), text
    Item(usize, String, Inline),
    Quote(Inline),
    Code { lang: String, text: String },
    Math(String),
    Table(Vec<Vec<Inline>>),
    Rule,
}

pub fn parse(src: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let lines: Vec<&str> = src.lines().collect();
    let mut i = 0;
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Para(inline(&para.join("\n"))));
            para.clear();
        }
    };
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim_start();
        // fenced code
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut para, &mut out);
            // (closed by a line of at least as many of the same character and nothing else; a fence inside a list is
            // indented, and its code with it)
            let mark = &t[..1];
            let n = t.len() - t.trim_start_matches(mark).len();
            let indent = line.len() - t.len();
            let lang = t[n..].trim().to_string();
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() {
                let l = lines[i];
                let end = l.trim();
                if end.len() >= n && end.trim_start_matches(mark).is_empty() {
                    break;
                }
                let lead = l.len() - l.trim_start_matches([' ', '\t']).len();
                body.push(&l[lead.min(indent)..]);
                i += 1;
            }
            i += 1;
            out.push(Block::Code { lang, text: body.join("\n") });
            continue;
        }
        // display math
        if t.starts_with("$$") || t.starts_with("\\[") {
            flush(&mut para, &mut out);
            let close = if t.starts_with("$$") { "$$" } else { "\\]" };
            let mut body = t[2..].to_string();
            if let Some(end) = body.find(close) {
                body.truncate(end);
            } else {
                i += 1;
                while i < lines.len() {
                    let l = lines[i];
                    if let Some(end) = l.find(close) {
                        body.push('\n');
                        body.push_str(&l[..end]);
                        break;
                    }
                    body.push('\n');
                    body.push_str(l);
                    i += 1;
                }
            }
            i += 1;
            out.push(Block::Math(latex_to_unicode(body.trim())));
            continue;
        }
        if t.is_empty() {
            flush(&mut para, &mut out);
            i += 1;
            continue;
        }
        if let Some(level) = heading_level(t) {
            flush(&mut para, &mut out);
            out.push(Block::Heading(level, inline(t[level as usize..].trim().trim_end_matches('#').trim())));
            i += 1;
            continue;
        }
        if is_rule(t) {
            flush(&mut para, &mut out);
            out.push(Block::Rule);
            i += 1;
            continue;
        }
        if let Some(q) = t.strip_prefix('>') {
            flush(&mut para, &mut out);
            let mut body = vec![q.trim_start()];
            i += 1;
            while i < lines.len() {
                match lines[i].trim_start().strip_prefix('>') {
                    Some(q) => body.push(q.trim_start()),
                    None => break,
                }
                i += 1;
            }
            out.push(Block::Quote(inline(&body.join("\n"))));
            continue;
        }
        if let Some((marker, rest)) = list_item(t) {
            flush(&mut para, &mut out);
            let indent = (line.len() - t.len()) / 2;
            let mut text = rest.to_string();
            i += 1;
            // continuation lines (indented, not a new item)
            while i < lines.len() {
                let l = lines[i];
                let lt = l.trim_start();
                if lt.is_empty() || list_item(lt).is_some() || l.len() == lt.len() || lt.starts_with("```") || lt.starts_with("~~~") {
                    break;
                }
                text.push(' ');
                text.push_str(lt);
                i += 1;
            }
            out.push(Block::Item(indent.min(4), marker, inline(&text)));
            continue;
        }
        if t.starts_with('|') && i + 1 < lines.len() && is_table_sep(lines[i + 1]) {
            flush(&mut para, &mut out);
            let mut rows = vec![table_row(t)];
            i += 2;
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                rows.push(table_row(lines[i].trim()));
                i += 1;
            }
            out.push(Block::Table(rows));
            continue;
        }
        para.push(line.trim_end());
        i += 1;
    }
    flush(&mut para, &mut out);
    out
}

fn heading_level(t: &str) -> Option<u8> {
    let n = t.chars().take_while(|c| *c == '#').count();
    ((1..=6).contains(&n) && t[n..].starts_with(' ')).then_some(n as u8)
}

fn is_rule(t: &str) -> bool {
    let c: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    c.len() >= 3 && (c.chars().all(|x| x == '-') || c.chars().all(|x| x == '*') || c.chars().all(|x| x == '_'))
}

fn list_item(t: &str) -> Option<(String, &str)> {
    for b in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(b) {
            let rest = rest.strip_prefix("[ ] ").map(|r| ("☐", r)).or_else(|| rest.strip_prefix("[x] ").or(rest.strip_prefix("[X] ")).map(|r| ("☑", r)));
            return Some(match rest {
                Some((m, r)) => (m.to_string(), r),
                None => ("•".to_string(), &t[2..]),
            });
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && digits < 4 {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((format!("{}.", &t[..digits]), r));
        }
    }
    None
}

fn is_table_sep(l: &str) -> bool {
    let t = l.trim();
    t.starts_with('|') && t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn table_row(l: &str) -> Vec<Inline> {
    let t = l.trim().trim_start_matches('|').trim_end_matches('|');
    t.split('|').map(|c| inline(c.trim())).collect()
}

/// Inline formatting → plain text with styled ranges.
pub fn inline(src: &str) -> Inline {
    let mut out = Inline::default();
    let mut open: Vec<(Span, usize, &'static str)> = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        // escapes
        if rest.starts_with('\\') && rest.len() > 1 && !rest.starts_with("\\(") {
            let c = rest[1..].chars().next().unwrap();
            if "\\`*_{}[]()#+-.!|~$>".contains(c) {
                out.text.push(c);
                i += 1 + c.len_utf8();
                continue;
            }
        }
        // code span
        if rest.starts_with('`') {
            let ticks = rest.bytes().take_while(|c| *c == b'`').count();
            let fence = &rest[..ticks];
            if let Some(end) = rest[ticks..].find(fence) {
                let code = rest[ticks..ticks + end].trim();
                let s = out.text.len();
                out.text.push_str(code);
                out.spans.push((s..out.text.len(), Span::Code));
                i += ticks + end + ticks;
                continue;
            }
        }
        // inline math: $x$ (not "$5 and $6": the closing $ must not be followed by a digit) and \( \)
        if let Some((body, used)) = inline_math(rest) {
            let s = out.text.len();
            out.text.push_str(&latex_to_unicode(body));
            out.spans.push((s..out.text.len(), Span::Math));
            i += used;
            continue;
        }
        // links [text](url) and <https://…>
        if rest.starts_with('[') {
            if let Some(close) = find_matching(rest, '[', ']') {
                if rest[close + 1..].starts_with('(') {
                    if let Some(pc) = find_matching(&rest[close + 1..], '(', ')') {
                        let label = inline(&rest[1..close]);
                        let url = rest[close + 2..close + 1 + pc].split_whitespace().next().unwrap_or("").to_string();
                        let s = out.text.len();
                        append(&mut out, label);
                        out.spans.push((s..out.text.len(), Span::Link));
                        out.links.push((s..out.text.len(), url));
                        i += close + 2 + pc;
                        continue;
                    }
                }
            }
        }
        if rest.starts_with("<http") {
            if let Some(end) = rest.find('>') {
                let url = &rest[1..end];
                let s = out.text.len();
                out.text.push_str(url);
                out.spans.push((s..out.text.len(), Span::Link));
                out.links.push((s..out.text.len(), url.to_string()));
                i += end + 1;
                continue;
            }
        }
        if (rest.starts_with("https://") || rest.starts_with("http://")) && (i == 0 || !b[i - 1].is_ascii_alphanumeric()) {
            let end = bare_url_end(rest);
            let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
            let s = out.text.len();
            out.text.push_str(url);
            out.spans.push((s..out.text.len(), Span::Link));
            out.links.push((s..out.text.len(), url.to_string()));
            i += url.len();
            continue;
        }
        // emphasis
        let mut matched = false;
        for (tok, span) in [("**", Span::Bold), ("__", Span::Bold), ("~~", Span::Strike), ("*", Span::Italic), ("_", Span::Italic)] {
            if !rest.starts_with(tok) {
                continue;
            }
            if let Some(pos) = open.iter().rposition(|(_, _, t)| *t == tok) {
                let (sp, start, _) = open.remove(pos);
                if out.text.len() > start {
                    out.spans.push((start..out.text.len(), sp));
                }
                i += tok.len();
                matched = true;
                break;
            }
            // an opener needs a closer later and text right after it (not "2 * 3", not snake_case)
            let after = &rest[tok.len()..];
            let word_inner = tok.starts_with('_') && i > 0 && b[i - 1].is_ascii_alphanumeric();
            if !after.starts_with(char::is_whitespace) && !after.is_empty() && after.contains(tok) && !word_inner {
                let tok: &'static str = match tok {
                    "**" => "**",
                    "__" => "__",
                    "~~" => "~~",
                    "*" => "*",
                    _ => "_",
                };
                open.push((span, out.text.len(), tok));
                i += tok.len();
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        let c = rest.chars().next().unwrap();
        out.text.push(c);
        i += c.len_utf8();
    }
    out.spans.sort_by_key(|(r, _)| r.start);
    out
}

/// Where a link written without markup ends: a ")" belongs to it only when it closes one inside (Wikipedia's
/// "…/Rust_(programming_language)").
fn bare_url_end(s: &str) -> usize {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' | ']' | '>' | '*' | '`' | '"' => return i,
            c if c.is_whitespace() => return i,
            _ => {}
        }
    }
    s.len()
}

fn append(out: &mut Inline, other: Inline) {
    let off = out.text.len();
    out.text.push_str(&other.text);
    out.spans.extend(other.spans.into_iter().map(|(r, s)| (r.start + off..r.end + off, s)));
    out.links.extend(other.links.into_iter().map(|(r, u)| (r.start + off..r.end + off, u)));
}

fn find_matching(s: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn inline_math(rest: &str) -> Option<(&str, usize)> {
    if let Some(r) = rest.strip_prefix("\\(") {
        let end = r.find("\\)")?;
        return Some((&r[..end], end + 4));
    }
    let r = rest.strip_prefix('$')?;
    if r.starts_with('$') || r.starts_with(char::is_whitespace) {
        return None;
    }
    let end = r.find('$')?;
    let body = &r[..end];
    let after = &r[end + 1..];
    if body.ends_with(char::is_whitespace) || body.contains('\n') || after.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some((body, end + 2))
}

// ---------------------------------------------------------------------------------------------
// LaTeX → Unicode
// ---------------------------------------------------------------------------------------------

const SYMBOLS: &[(&str, &str)] = &[
    ("alpha", "α"), ("beta", "β"), ("gamma", "γ"), ("delta", "δ"), ("epsilon", "ε"), ("varepsilon", "ε"), ("zeta", "ζ"), ("eta", "η"),
    ("theta", "θ"), ("vartheta", "ϑ"), ("iota", "ι"), ("kappa", "κ"), ("lambda", "λ"), ("mu", "μ"), ("nu", "ν"), ("xi", "ξ"), ("pi", "π"),
    ("rho", "ρ"), ("sigma", "σ"), ("tau", "τ"), ("upsilon", "υ"), ("phi", "φ"), ("varphi", "φ"), ("chi", "χ"), ("psi", "ψ"), ("omega", "ω"),
    ("Gamma", "Γ"), ("Delta", "Δ"), ("Theta", "Θ"), ("Lambda", "Λ"), ("Xi", "Ξ"), ("Pi", "Π"), ("Sigma", "Σ"), ("Phi", "Φ"), ("Psi", "Ψ"),
    ("Omega", "Ω"), ("times", "×"), ("cdot", "·"), ("div", "÷"), ("pm", "±"), ("mp", "∓"), ("le", "≤"), ("leq", "≤"), ("ge", "≥"),
    ("geq", "≥"), ("neq", "≠"), ("ne", "≠"), ("approx", "≈"), ("equiv", "≡"), ("sim", "∼"), ("propto", "∝"), ("infty", "∞"), ("sum", "∑"),
    ("prod", "∏"), ("int", "∫"), ("iint", "∬"), ("oint", "∮"), ("partial", "∂"), ("nabla", "∇"), ("to", "→"), ("rightarrow", "→"),
    ("leftarrow", "←"), ("Rightarrow", "⇒"), ("Leftarrow", "⇐"), ("leftrightarrow", "↔"), ("Leftrightarrow", "⇔"), ("implies", "⇒"),
    ("iff", "⇔"), ("mapsto", "↦"), ("in", "∈"), ("notin", "∉"), ("subset", "⊂"), ("subseteq", "⊆"), ("supset", "⊃"), ("cup", "∪"),
    ("cap", "∩"), ("emptyset", "∅"), ("varnothing", "∅"), ("forall", "∀"), ("exists", "∃"), ("neg", "¬"), ("land", "∧"), ("lor", "∨"),
    ("wedge", "∧"), ("vee", "∨"), ("cdots", "⋯"), ("ldots", "…"), ("dots", "…"), ("circ", "∘"), ("degree", "°"), ("angle", "∠"),
    ("perp", "⊥"), ("parallel", "∥"), ("mathbb{R}", "ℝ"), ("mathbb{N}", "ℕ"), ("mathbb{Z}", "ℤ"), ("mathbb{Q}", "ℚ"), ("mathbb{C}", "ℂ"),
    ("hbar", "ℏ"), ("ell", "ℓ"), ("quad", "  "), ("qquad", "    "), ("left", ""), ("right", ""), ("displaystyle", ""), ("limits", ""),
    ("lim", "lim"), ("log", "log"), ("ln", "ln"), ("sin", "sin"), ("cos", "cos"), ("tan", "tan"), ("exp", "exp"), ("max", "max"),
    ("min", "min"), ("det", "det"), ("langle", "⟨"), ("rangle", "⟩"), ("lfloor", "⌊"), ("rfloor", "⌋"), ("lceil", "⌈"), ("rceil", "⌉"),
    ("{", "{"), ("}", "}"), ("%", "%"), ("$", "$"), ("&", "&"), ("_", "_"), (",", " "), (";", " "), (":", " "), ("!", ""), (" ", " "),
];

fn sup(c: char) -> Option<char> {
    let i = "0123456789+-=()niax".find(c)?;
    "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿⁱᵃˣ".chars().nth("0123456789+-=()niax"[..i].chars().count())
}

fn sub(c: char) -> Option<char> {
    let i = "0123456789+-=()aeioxnkmt".find(c)?;
    "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑᵢₒₓₙₖₘₜ".chars().nth("0123456789+-=()aeioxnkmt"[..i].chars().count())
}

/// Reads a `{group}` or a single token after a command; returns (content, bytes used).
fn group(s: &str) -> (String, usize) {
    let t = s.trim_start();
    let skipped = s.len() - t.len();
    if t.starts_with('{') {
        if let Some(end) = find_matching(t, '{', '}') {
            return (t[1..end].to_string(), skipped + end + 1);
        }
    }
    if let Some(rest) = t.strip_prefix('\\') {
        let alpha = rest.chars().take_while(|c| c.is_ascii_alphabetic()).count();
        let n = if alpha > 0 { alpha } else { rest.chars().next().map(char::len_utf8).unwrap_or(0) };
        return (t[..1 + n].to_string(), skipped + 1 + n);
    }
    match t.chars().next() {
        Some(c) => (c.to_string(), skipped + c.len_utf8()),
        None => (String::new(), skipped),
    }
}

fn script(body: &str, f: fn(char) -> Option<char>, fallback: char) -> String {
    let inner = latex_to_unicode(body);
    if inner.chars().all(|c| f(c).is_some()) && !inner.is_empty() {
        inner.chars().filter_map(f).collect()
    } else if inner.chars().count() == 1 {
        format!("{fallback}{inner}")
    } else {
        format!("{fallback}({inner})")
    }
}

fn wrap(s: String) -> String {
    if s.chars().count() <= 1 || s.chars().all(|c| c.is_alphanumeric() || c == '.') {
        s
    } else {
        format!("({s})")
    }
}

pub fn latex_to_unicode(src: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        let c = rest.chars().next().unwrap();
        match c {
            '\\' => {
                let name_len = rest[1..].chars().take_while(|c| c.is_ascii_alphabetic()).count();
                let name = if name_len == 0 { &rest[1..rest[1..].chars().next().map(|c| 1 + c.len_utf8()).unwrap_or(1)] } else { &rest[1..1 + name_len] };
                let after = &rest[1 + name.len()..];
                match name {
                    "frac" | "dfrac" | "tfrac" => {
                        let (a, n1) = group(after);
                        let (b, n2) = group(&after[n1..]);
                        out.push_str(&format!("{}/{}", wrap(latex_to_unicode(&a)), wrap(latex_to_unicode(&b))));
                        i += 1 + name.len() + n1 + n2;
                    }
                    "sqrt" => {
                        let (a, n1) = group(after);
                        out.push_str(&format!("√{}", wrap(latex_to_unicode(&a))));
                        i += 1 + name.len() + n1;
                    }
                    "text" | "mathrm" | "mathbf" | "mathit" | "operatorname" | "textbf" | "boldsymbol" | "mathcal" | "vec" | "hat" | "bar" | "overline" => {
                        let (a, n1) = group(after);
                        let inner = latex_to_unicode(&a);
                        out.push_str(&match name {
                            "vec" => format!("{inner}\u{20D7}"),
                            "hat" => format!("{inner}\u{0302}"),
                            "bar" | "overline" => format!("{inner}\u{0305}"),
                            _ => inner,
                        });
                        i += 1 + name.len() + n1;
                    }
                    "mathbb" => {
                        let (a, n1) = group(after);
                        let key = format!("mathbb{{{a}}}");
                        out.push_str(SYMBOLS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or(&a));
                        i += 1 + name.len() + n1;
                    }
                    "begin" | "end" => {
                        let (_, n1) = group(after);
                        i += 1 + name.len() + n1;
                    }
                    "\\" => {
                        out.push('\n');
                        i += 2;
                    }
                    _ => {
                        match SYMBOLS.iter().find(|(k, _)| *k == name) {
                            Some((_, v)) => out.push_str(v),
                            None => {
                                out.push('\\');
                                out.push_str(name);
                            }
                        }
                        i += 1 + name.len();
                    }
                }
            }
            '^' | '_' => {
                let (a, n1) = group(&rest[1..]);
                out.push_str(&if c == '^' { script(&a, sup, '^') } else { script(&a, sub, '_') });
                i += 1 + n1;
            }
            '{' | '}' => i += 1,
            '&' => {
                out.push(' ');
                i += 1;
            }
            _ => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// Plain text of a reply for reading aloud: no markup, no code blocks, links as their text.
pub fn speakable(src: &str) -> String {
    let mut out = String::new();
    for b in parse(src) {
        let text = match b {
            Block::Heading(_, t) | Block::Para(t) | Block::Quote(t) | Block::Item(_, _, t) => t.text,
            Block::Table(rows) => rows.into_iter().map(|r| r.into_iter().map(|c| c.text).collect::<Vec<_>>().join(", ")).collect::<Vec<_>>().join(". "),
            Block::Math(m) => m,
            Block::Code { .. } | Block::Rule => continue,
        };
        out.push_str(text.trim());
        out.push_str(if text.trim_end().ends_with(['.', '!', '?', ':']) { "\n" } else { ".\n" });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks() {
        let md = "# Title\n\nSome **bold** and *it* text\nmore.\n\n- one\n- two\n  continued\n1. first\n\n```rust\nfn main() {}\n```\n> quote\n\n---\n| a | b |\n|---|:-:|\n| 1 | 2 |\n";
        let b = parse(md);
        assert_eq!(b[0], Block::Heading(1, inline("Title")));
        match &b[1] {
            Block::Para(p) => {
                assert_eq!(p.text, "Some bold and it text\nmore.");
                assert_eq!(p.spans, vec![(5..9, Span::Bold), (14..16, Span::Italic)]);
            }
            x => panic!("{x:?}"),
        }
        assert!(matches!(&b[3], Block::Item(0, m, t) if m == "•" && t.text == "two continued"));
        assert!(matches!(&b[4], Block::Item(0, m, _) if m == "1."));
        assert_eq!(b[5], Block::Code { lang: "rust".into(), text: "fn main() {}".into() });
        assert!(matches!(&b[6], Block::Quote(t) if t.text == "quote"));
        assert_eq!(b[7], Block::Rule);
        assert!(matches!(&b[8], Block::Table(rows) if rows.len() == 2 && rows[1][1].text == "2"));
    }

    #[test]
    fn inline_bits() {
        let i = inline("see [the docs](https://x.y/z \"t\") or https://a.b/c. Use `a*b` and snake_case_name, 2 * 3 * 4");
        assert_eq!(i.text, "see the docs or https://a.b/c. Use a*b and snake_case_name, 2 * 3 * 4");
        assert_eq!(i.links, vec![(4..12, "https://x.y/z".to_string()), (16..29, "https://a.b/c".to_string())]);
        assert!(i.spans.contains(&(35..38, Span::Code)));
        assert!(!i.spans.iter().any(|(_, s)| *s == Span::Italic), "no stray italics");
        assert_eq!(inline("costs $5 and $6").text, "costs $5 and $6");
        assert_eq!(inline("~~old~~ new").spans, vec![(0..3, Span::Strike)]);
    }

    #[test]
    fn links_with_parentheses() {
        let w = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
        assert_eq!(inline(&format!("see {w}.")).links[0].1, w);
        assert_eq!(inline(&format!("(see {w})")).links[0].1, w);
        assert_eq!(inline(&format!("[Rust]({w}) rocks")).links[0].1, w);
        assert_eq!(inline("**https://a.b/c**").links[0].1, "https://a.b/c");
    }

    #[test]
    fn fences_in_lists_and_long_fences() {
        let b = parse("1. Run:\n   ```sh\n   ls\n     -l\n   ```\n2. Done\n- [X] yes");
        assert_eq!(b[1], Block::Code { lang: "sh".into(), text: "ls\n  -l".into() });
        assert!(matches!(&b[2], Block::Item(0, m, _) if m == "2."));
        assert!(matches!(&b[3], Block::Item(0, m, t) if m == "☑" && t.text == "yes"));
        let b = parse("````md\n```rust\nx\n```\n````\nafter");
        assert_eq!(b[0], Block::Code { lang: "md".into(), text: "```rust\nx\n```".into() });
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn math_reads_well() {
        assert_eq!(latex_to_unicode("x^2 + y_1 = \\frac{a+b}{2}"), "x² + y₁ = (a+b)/2");
        assert_eq!(latex_to_unicode("\\sqrt{2} \\approx 1.41, \\alpha \\le \\pi"), "√2 ≈ 1.41, α ≤ π");
        assert_eq!(latex_to_unicode("e^{i\\pi} + 1 = 0"), "e^(iπ) + 1 = 0");
        assert_eq!(latex_to_unicode("\\sum_{i=1}^{n} i"), "∑ᵢ₌₁ⁿ i");
        assert_eq!(latex_to_unicode("\\mathbb{R}^n \\to \\text{ok}"), "ℝⁿ → ok");
        let b = parse("$$\nE = mc^2\n$$\ninline $\\beta$ here");
        assert_eq!(b[0], Block::Math("E = mc²".into()));
        assert!(matches!(&b[1], Block::Para(p) if p.text == "inline β here" && p.spans == vec![(7..9, Span::Math)]));
    }

    #[test]
    fn speech_text() {
        assert_eq!(speakable("# Hi\nThis is **it**\n```\ncode\n```\n- a"), "Hi.\nThis is it.\na.\n");
    }
}
