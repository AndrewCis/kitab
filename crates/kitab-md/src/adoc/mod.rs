// SPDX-License-Identifier: AGPL-3.0-or-later

//! AsciiDoc into Kitab's block tree (the same one Markdown makes), so the
//! reader, print, search, outline and thumbnails all work unchanged. No HTML
//! is made and nothing runs (AGENTS.md rule 11).
//!
//! Read: the document header (title, author and revision lines, attribute
//! entries), sections (`==` and `#`, with Asciidoctor's ids, `:sectnums:`),
//! paragraphs (literal, hard breaks, admonitions), delimited blocks
//! (listing, literal, fenced, example, sidebar, quote, verse, open,
//! passthrough, comment), tables (PSV, CSV, DSV, `cols`, header rows),
//! lists (bullets, numbers, checklists, description lists, callouts, nesting,
//! `+` continuation), block titles and attribute lines, images, `ifdef` /
//! `ifndef` / `ifeval`, attribute references and the inline syntax in
//! [`inline`].
//!
//! Not read: `include::` (shown as a link to the file, never fetched),
//! rowspans, footers and table cells holding blocks (their text shows),
//! custom substitutions, and AsciiMath (shown as code: Kitab draws TeX).

mod inline;
mod table;
#[cfg(test)]
mod tests;

use crate::model::*;
use crate::slugify;
use std::collections::HashMap;

/// Blocks nested deeper than this show as their source text (a hostile file
/// can nest thousands of example blocks; the tree and the UI stay shallow).
const MAX_DEPTH: usize = 32;

/// Characters the inline parser keeps for itself: passthrough placeholders
/// and unresolved cross references. Removed from the source first.
pub(super) const PH_OPEN: char = '\u{E000}';
pub(super) const PH_CLOSE: char = '\u{E001}';
pub(super) const XREF: char = '\u{E002}';

#[derive(Clone, Copy, Debug)]
pub(super) struct Line<'a> {
    /// 0-based line in the source, for the editor.
    pub no: usize,
    pub text: &'a str,
}

pub fn parse(source: &str) -> MdDoc {
    let text = normalise(source);
    let lines = preprocess(&text);
    let mut cx = Ctx::default();
    let mut sink = Sink::top();
    let i = cx.header(&lines, &mut sink);
    cx.run(&lines[i..], 0, &mut sink);
    let last = lines.last().map_or(0, |l| l.no);
    for f in std::mem::take(&mut cx.footnotes) {
        sink.push(f, last, Align::None);
    }
    let mut doc = MdDoc {
        blocks: sink.blocks,
        block_lines: sink.lines,
        aligns: sink.aligns,
        outline: std::mem::take(&mut cx.outline),
        anchors: std::mem::take(&mut cx.anchors),
        title: cx.doctitle.take(),
        author: cx.authors.take(),
    };
    cx.resolve_xrefs(&mut doc.blocks);
    if doc.title.is_none() {
        doc.title = doc
            .outline
            .iter()
            .find(|h| h.level == 1)
            .map(|h| h.text.clone());
    }
    doc
}

/// BOM, CRLF and lone CR, and the characters the parser keeps for itself.
fn normalise(source: &str) -> String {
    source
        .strip_prefix('\u{feff}')
        .unwrap_or(source)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !matches!(*c, PH_OPEN | PH_CLOSE | XREF))
        .collect()
}

// ------------------------------------------------------------ preprocessor

/// The lines that remain once `ifdef`, `ifndef` and `ifeval` are decided,
/// with trailing whitespace trimmed. Each keeps its source line number.
fn preprocess(text: &str) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let mut attrs: HashMap<String, String> = default_attrs();
    // One entry per open conditional: whether its lines are kept.
    let mut stack: Vec<bool> = Vec::new();
    for (no, raw) in text.split('\n').enumerate() {
        let line = raw.trim_end();
        let active = stack.iter().all(|k| *k);
        if let Some(rest) = line.strip_prefix('\\')
            && directive(rest).is_some()
        {
            if active {
                out.push(Line { no, text: rest });
            }
            continue;
        }
        if let Some(d) = directive(line) {
            match d {
                Directive::Endif => {
                    stack.pop();
                }
                Directive::If {
                    negate,
                    names,
                    all,
                    content,
                } => {
                    let defined = |n: &str| attrs.contains_key(&n.to_ascii_lowercase());
                    let hit = if all {
                        names.iter().all(|n| defined(n))
                    } else {
                        names.iter().any(|n| defined(n))
                    };
                    let keep = active && (hit != negate);
                    match content {
                        Some(c) => {
                            if keep {
                                out.push(Line { no, text: c });
                            }
                        }
                        None => stack.push(keep),
                    }
                }
                Directive::Eval(expr) => stack.push(active && eval(expr, &attrs)),
            }
            continue;
        }
        if !active {
            continue;
        }
        if let Some(entry) = attr_entry(line) {
            match entry {
                (name, Some(value)) => {
                    attrs.insert(name, value.to_string());
                }
                (name, None) => {
                    attrs.remove(&name);
                }
            }
        }
        out.push(Line { no, text: line });
    }
    out
}

enum Directive<'a> {
    If {
        negate: bool,
        names: Vec<&'a str>,
        all: bool,
        content: Option<&'a str>,
    },
    Eval(&'a str),
    Endif,
}

fn directive(line: &str) -> Option<Directive<'_>> {
    let (kind, rest) = line.split_once("::")?;
    if !matches!(kind, "ifdef" | "ifndef" | "ifeval" | "endif") {
        return None;
    }
    let open = rest.find('[')?;
    let target = &rest[..open];
    let inner = rest[open + 1..].strip_suffix(']')?;
    if target.contains(char::is_whitespace) {
        return None;
    }
    Some(match kind {
        "endif" => Directive::Endif,
        "ifeval" => Directive::Eval(inner),
        _ => {
            let all = target.contains('+');
            let names = target
                .split([',', '+'])
                .filter(|n| !n.is_empty())
                .collect::<Vec<_>>();
            if names.is_empty() {
                return None;
            }
            Directive::If {
                negate: kind == "ifndef",
                names,
                all,
                content: (!inner.is_empty()).then_some(inner),
            }
        }
    })
}

/// `ifeval::[{x} == "y"]`, with `==`, `!=`, `<`, `<=`, `>`, `>=` between
/// numbers or strings. Anything it can't read counts as true, so content is
/// shown rather than lost.
fn eval(expr: &str, attrs: &HashMap<String, String>) -> bool {
    let expr = inline::substitute_attrs(expr, attrs);
    let ops = ["==", "!=", "<=", ">=", "<", ">"];
    let Some((at, op)) = ops
        .iter()
        .filter_map(|op| expr.find(op).map(|i| (i, *op)))
        .min_by_key(|(i, op)| (*i, std::cmp::Reverse(op.len())))
    else {
        return true;
    };
    let value = |s: &str| {
        let s = s.trim();
        s.strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| s.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(s)
            .to_string()
    };
    let (a, b) = (value(&expr[..at]), value(&expr[at + op.len()..]));
    let ord = match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => x.partial_cmp(&y),
        _ => Some(a.cmp(&b)),
    };
    let Some(ord) = ord else { return true };
    use std::cmp::Ordering::*;
    match op {
        "==" => ord == Equal,
        "!=" => ord != Equal,
        "<" => ord == Less,
        "<=" => ord != Greater,
        ">" => ord == Greater,
        _ => ord != Less,
    }
}

/// `:name: value` sets an attribute (`Some`); `:name!:` or `:!name:` unsets
/// it (`None`). Names are lower case.
fn attr_entry(line: &str) -> Option<(String, Option<&str>)> {
    let rest = line.strip_prefix(':')?;
    let end = rest.find(':')?;
    let name = &rest[..end];
    let value = &rest[end + 1..];
    if !value.is_empty() && !value.starts_with([' ', '\t']) {
        return None;
    }
    let bare = name.trim_start_matches('!').trim_end_matches('!');
    let mut chars = bare.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    if !first_ok || !chars.all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    let key = bare.to_ascii_lowercase();
    if name.starts_with('!') || name.ends_with('!') {
        Some((key, None))
    } else {
        Some((key, Some(value.trim())))
    }
}

/// Attributes Asciidoctor sets before the document starts.
fn default_attrs() -> HashMap<String, String> {
    [
        ("asciidoctor", ""),
        ("backend", "html5"),
        ("idprefix", "_"),
        ("idseparator", "_"),
        ("sectids", ""),
        ("stem", "asciimath"),
        ("kitab", ""),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

// ------------------------------------------------------------ block attributes

/// What `[…]`, `[[id]]` and `.Title` lines say about the next block.
#[derive(Debug, Default, Clone)]
pub(super) struct Attrs {
    pub style: Option<String>,
    pub positional: Vec<String>,
    pub named: HashMap<String, String>,
    pub id: Option<String>,
    pub roles: Vec<String>,
    pub options: Vec<String>,
    pub title: Option<String>,
    /// The source line of the first attribute or title line.
    pub line: Option<usize>,
}

impl Attrs {
    pub fn has_option(&self, name: &str) -> bool {
        self.options.iter().any(|o| o == name)
            || ["options", "opts"].iter().any(|k| {
                self.named
                    .get(*k)
                    .is_some_and(|v| v.split(',').any(|o| o.trim() == name))
            })
    }

    fn style_is(&self, names: &[&str]) -> bool {
        self.style
            .as_deref()
            .is_some_and(|s| names.iter().any(|n| s.eq_ignore_ascii_case(n)))
    }

    /// The `n`th positional attribute (0 is the style).
    fn pos(&self, n: usize) -> Option<&str> {
        self.positional
            .get(n)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    /// Fold an attribute list (`source,rust`, `#id.role%opt`, `cols="1,2"`) in.
    fn add_list(&mut self, list: &str) {
        for (i, part) in split_attr_list(list).into_iter().enumerate() {
            if let Some((k, v)) = part.split_once('=')
                && !k.trim().is_empty()
                && k.trim()
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            {
                let v = unquote(v.trim());
                let k = k.trim().to_ascii_lowercase();
                match k.as_str() {
                    "id" => self.id = Some(v.to_string()),
                    "role" => self.roles.extend(v.split_whitespace().map(String::from)),
                    "title" => self.title = Some(v.to_string()),
                    _ => {
                        self.named.insert(k, v.to_string());
                    }
                }
                continue;
            }
            let part = unquote(part.trim()).to_string();
            if i == 0 {
                // Shorthand: style#id.role%option.
                let cut = part.find(['#', '.', '%']).unwrap_or(part.len());
                let style = part[..cut].trim();
                let mut rest = &part[cut..];
                while let Some(kind) = rest.chars().next() {
                    let body = &rest[1..];
                    let end = body.find(['#', '.', '%']).unwrap_or(body.len());
                    let value = body[..end].to_string();
                    if !value.is_empty() {
                        match kind {
                            '#' => self.id = Some(value),
                            '.' => self.roles.push(value),
                            _ => self.options.push(value),
                        }
                    }
                    rest = &body[end..];
                }
                if !style.is_empty() {
                    self.style = Some(style.to_string());
                }
                self.positional.push(style.to_string());
            } else {
                self.positional.push(part);
            }
        }
    }
}

/// Split an attribute list at commas outside quotes.
fn split_attr_list(list: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (i, c) in list.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, ',') => {
                out.push(&list[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&list[start..]);
    out
}

fn unquote(s: &str) -> &str {
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return &s[1..s.len() - 1];
        }
    }
    s
}

/// `[…]` on its own line: an attribute list (not `[[id]]`).
fn attr_line(t: &str) -> Option<&str> {
    let inner = t.strip_prefix('[')?.strip_suffix(']')?;
    if inner.starts_with('[') {
        return None;
    }
    let first = inner.chars().next();
    let ok = match first {
        None => true,
        Some(c) => {
            c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '%' | '{' | ',' | '"' | '\'')
        }
    };
    ok.then_some(inner)
}

/// `[[id]]` or `[[id, reftext]]` on its own line.
fn anchor_line(t: &str) -> Option<&str> {
    let inner = t.strip_prefix("[[")?.strip_suffix("]]")?;
    let id = inner.split(',').next()?.trim();
    (!id.is_empty() && !id.contains(char::is_whitespace) && !id.contains('[')).then_some(id)
}

/// `.Title` on its own line (not `..` or `. item`).
fn title_line(t: &str) -> Option<&str> {
    let rest = t.strip_prefix('.')?;
    let c = rest.chars().next()?;
    (!c.is_whitespace() && c != '.').then_some(rest)
}

// ------------------------------------------------------------ line kinds

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delim {
    Listing,
    Literal,
    Example,
    Sidebar,
    Quote,
    Pass,
    Comment,
    Open,
    Table,
    Fenced,
}

/// A delimited block's opening line.
fn delimiter(t: &str) -> Option<Delim> {
    if t == "--" {
        return Some(Delim::Open);
    }
    if t.starts_with("```") {
        return Some(Delim::Fenced);
    }
    if t.len() >= 4
        && matches!(t.as_bytes()[0], b'|' | b',' | b':' | b'!')
        && t[1..].len() >= 3
        && t[1..].bytes().all(|b| b == b'=')
    {
        return Some(Delim::Table);
    }
    let first = *t.as_bytes().first()?;
    if t.len() < 4 || !t.bytes().all(|b| b == first) {
        return None;
    }
    Some(match first {
        b'-' => Delim::Listing,
        b'.' => Delim::Literal,
        b'=' => Delim::Example,
        b'*' => Delim::Sidebar,
        b'_' => Delim::Quote,
        b'+' => Delim::Pass,
        b'/' => Delim::Comment,
        _ => return None,
    })
}

/// Whether `t` closes a block opened by `open`.
fn closes(open: &str, kind: Delim, t: &str) -> bool {
    match kind {
        Delim::Fenced => t.len() >= 3 && t.bytes().all(|b| b == b'`'),
        _ => t == open,
    }
}

/// `== Title` or `## Title`: level (1 for `=`) and title.
fn heading(t: &str) -> Option<(u8, &str)> {
    let mark = t.chars().next().filter(|c| *c == '=' || *c == '#')?;
    let n = t.chars().take_while(|c| *c == mark).count();
    if n > 6 {
        return None;
    }
    let rest = &t[n..];
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut title = rest.trim();
    // Symmetric closing marks: "== Title ==".
    let closing: String = std::iter::repeat_n(mark, n).collect();
    if let Some(t) = title.strip_suffix(closing.as_str())
        && t.ends_with(' ')
    {
        title = t.trim_end();
    }
    (!title.is_empty()).then_some((n as u8, title))
}

fn is_rule(t: &str) -> bool {
    (t.len() >= 3 && t.bytes().all(|b| b == b'\''))
        || matches!(t, "---" | "***" | "- - -" | "* * *")
}

fn is_comment(t: &str) -> bool {
    t.starts_with("//") && !t.starts_with("///")
}

/// `name::target[attrs]` on its own line.
fn block_macro(t: &str) -> Option<(&str, &str, &str)> {
    let (name, rest) = t.split_once("::")?;
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let open = rest.find('[')?;
    let attrs = rest[open + 1..].strip_suffix(']')?;
    let target = &rest[..open];
    (!target.contains(char::is_whitespace)).then_some((name, target, attrs))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Marker {
    /// `*`, `**`, … or `-`.
    Bullet(String),
    /// `.`, `..`, … or `1.` (all numbered items share one marker).
    Ordered(String),
    /// `<1>` or `<.>`.
    Callout,
    /// `::`, `:::`, `::::` or `;;`.
    Desc(String),
}

struct ListItem<'a> {
    marker: Marker,
    /// Text after the marker (for a description list, the definition).
    text: &'a str,
    /// A description list's term.
    term: &'a str,
    /// An explicit number (`3.`).
    number: Option<u64>,
}

fn list_item(t: &str) -> Option<ListItem<'_>> {
    let s = t.trim_start();
    fn item(marker: Marker, text: &str, number: Option<u64>) -> ListItem<'_> {
        ListItem {
            marker,
            text: text.trim(),
            term: "",
            number,
        }
    }
    let spaced = |rest: &str| rest.starts_with([' ', '\t']) && !rest.trim().is_empty();
    if let Some(rest) = s.strip_prefix('-')
        && spaced(rest)
    {
        return Some(item(Marker::Bullet("-".into()), rest, None));
    }
    for (mark, ordered) in [('*', false), ('.', true)] {
        let n = s.chars().take_while(|c| *c == mark).count();
        if (1..=5).contains(&n) && spaced(&s[n..]) {
            let m = s[..n].to_string();
            let marker = if ordered {
                Marker::Ordered(m)
            } else {
                Marker::Bullet(m)
            };
            return Some(item(marker, &s[n..], None));
        }
    }
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=9).contains(&digits)
        && let Some(rest) = s[digits..].strip_prefix('.')
        && spaced(rest)
    {
        return Some(item(
            Marker::Ordered("1.".into()),
            rest,
            s[..digits].parse().ok(),
        ));
    }
    if let Some(rest) = s.strip_prefix('<')
        && let Some(end) = rest.find('>')
        && (rest[..end] == *"."
            || (!rest[..end].is_empty() && rest[..end].bytes().all(|b| b.is_ascii_digit())))
        && spaced(&rest[end + 1..])
    {
        return Some(item(Marker::Callout, &rest[end + 1..], None));
    }
    // Description list: "term:: definition" or "term::" alone.
    if t.starts_with([' ', '\t']) || is_comment(t) {
        return None;
    }
    let bytes = t.as_bytes();
    let mut i = 1;
    while i < bytes.len() {
        let (mark, len) = if bytes[i] == b':' {
            let n = bytes[i..].iter().take_while(|b| **b == b':').count();
            (b':', n)
        } else if bytes[i] == b';' && bytes.get(i + 1) == Some(&b';') {
            (b';', 2)
        } else {
            i += 1;
            continue;
        };
        let after = &t[i + len..];
        let ok_len = if mark == b':' {
            (2..=4).contains(&len)
        } else {
            true
        };
        if ok_len && (after.is_empty() || after.starts_with([' ', '\t'])) {
            let term = t[..i].trim();
            if term.is_empty() {
                return None;
            }
            return Some(ListItem {
                marker: Marker::Desc(t[i..i + len].to_string()),
                text: after.trim(),
                term,
                number: None,
            });
        }
        i += len;
    }
    None
}

fn admonition_label(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_uppercase().as_str() {
        "NOTE" => "Note",
        "TIP" => "Tip",
        "IMPORTANT" => "Important",
        "WARNING" => "Warning",
        "CAUTION" => "Caution",
        _ => return None,
    })
}

/// `NOTE: text` at the start of a paragraph.
fn admonition_paragraph(t: &str) -> Option<(&'static str, &str)> {
    let (name, rest) = t.split_once(':')?;
    let label = admonition_label(name)?;
    (name.chars().all(|c| c.is_ascii_uppercase()) && rest.starts_with([' ', '\t']))
        .then_some((label, rest.trim_start()))
}

// ------------------------------------------------------------ output

/// Where blocks go: the document (with line numbers and alignment for each
/// top-level block) or a container.
pub(super) struct Sink {
    blocks: Vec<Block>,
    lines: Vec<usize>,
    aligns: Vec<Align>,
    top: bool,
}

impl Sink {
    fn top() -> Sink {
        Sink {
            blocks: Vec::new(),
            lines: Vec::new(),
            aligns: Vec::new(),
            top: true,
        }
    }

    fn nested() -> Sink {
        Sink {
            top: false,
            ..Sink::top()
        }
    }

    fn push(&mut self, block: Block, line: usize, align: Align) {
        self.blocks.push(block);
        if self.top {
            self.lines.push(line);
            self.aligns.push(align);
        }
    }
}

fn bold() -> SpanStyle {
    SpanStyle {
        bold: true,
        ..Default::default()
    }
}

fn italic() -> SpanStyle {
    SpanStyle {
        italic: true,
        ..Default::default()
    }
}

fn text(t: impl Into<String>, style: SpanStyle) -> Inline {
    Inline::Text {
        text: t.into(),
        style,
        link: None,
    }
}

fn has_content(inl: &Inlines) -> bool {
    inl.iter().any(|i| match i {
        Inline::Text { text, .. } => !text.trim().is_empty(),
        Inline::Break => false,
        _ => true,
    })
}

// ------------------------------------------------------------ the parser

#[derive(Default)]
pub(super) struct Ctx {
    pub attrs: HashMap<String, String>,
    /// How many times each section id was made, for `_title_2`.
    ids: HashMap<String, usize>,
    /// Section and anchor titles by slug, for `<<id>>` without text.
    titles: HashMap<String, String>,
    outline: Vec<Heading>,
    anchors: Vec<(String, usize)>,
    /// The top-level block being parsed, for the ids of blocks inside it.
    top_block: usize,
    pub footnotes: Vec<Block>,
    /// Named footnotes: id to number.
    pub footnote_ids: HashMap<String, usize>,
    pub footnote_count: usize,
    sect: [usize; 7],
    doctitle: Option<String>,
    authors: Option<String>,
}

impl Ctx {
    /// The document header: `= Title`, author and revision lines, attribute
    /// entries, up to the first blank line. Returns the line it ends on.
    fn header(&mut self, lines: &[Line], sink: &mut Sink) -> usize {
        self.attrs = default_attrs();
        let mut i = 0;
        // Leading blank lines and comments.
        while i < lines.len() {
            let t = lines[i].text;
            if t.is_empty() || is_comment(t) {
                i += 1;
            } else if delimiter(t) == Some(Delim::Comment) {
                i = skip_block(lines, i);
            } else {
                break;
            }
        }
        let Some(first) = lines.get(i) else { return i };
        let title = match heading(first.text) {
            Some((1, t)) => t,
            _ => return i,
        };
        let title_line = first.no;
        i += 1;
        let mut info = 0;
        while let Some(l) = lines.get(i) {
            let t = l.text;
            if t.is_empty() || heading(t).is_some() || delimiter(t).is_some() {
                break;
            }
            if is_comment(t) {
            } else if let Some((name, value)) = attr_entry(t) {
                self.set_attr(name, value);
            } else if info == 0 && !t.starts_with(':') {
                self.author_line(t);
                info = 1;
            } else if info == 1 && !t.starts_with(':') {
                self.revision_line(t);
                info = 2;
            } else {
                break;
            }
            i += 1;
        }
        let content = self.inlines(title, false);
        let title_text = inline_text(&content);
        self.doctitle = Some(title_text.clone()).filter(|t| !t.is_empty());
        let slug = slugify(&title_text);
        self.outline.push(Heading {
            level: 1,
            text: title_text,
            slug: slug.clone(),
            block: sink.blocks.len(),
        });
        sink.push(
            Block::Heading {
                level: 1,
                content,
                slug,
            },
            title_line,
            Align::None,
        );
        if self.authors.is_none() {
            self.authors = self.attrs.get("author").cloned().filter(|a| !a.is_empty());
        }
        let mut parts = Vec::new();
        if let Some(a) = &self.authors {
            parts.push(a.clone());
        }
        let get = |k: &str| self.attrs.get(k).filter(|v| !v.is_empty()).cloned();
        let mut rev = String::new();
        if let Some(n) = get("revnumber") {
            rev.push_str("Version ");
            rev.push_str(n.trim_start_matches(['v', 'V']));
        }
        if let Some(d) = get("revdate") {
            if !rev.is_empty() {
                rev.push_str(", ");
            }
            rev.push_str(&d);
        }
        if let Some(r) = get("revremark") {
            if !rev.is_empty() {
                rev.push_str(": ");
            }
            rev.push_str(&r);
        }
        if !rev.is_empty() {
            parts.push(rev);
        }
        if !parts.is_empty() {
            sink.push(
                Block::Paragraph(vec![text(parts.join(" · "), italic())]),
                title_line + 1,
                Align::None,
            );
        }
        i
    }

    /// "First Last <mail@example.com>; Second Author".
    fn author_line(&mut self, t: &str) {
        let names: Vec<String> = t
            .split(';')
            .filter_map(|a| {
                let (name, mail) = match a.split_once('<') {
                    Some((n, m)) => (n.trim(), m.trim_end_matches('>').trim()),
                    None => (a.trim(), ""),
                };
                if !mail.is_empty() && !self.attrs.contains_key("email") {
                    self.attrs.insert("email".into(), mail.to_string());
                }
                let name = name.replace('_', " ");
                (!name.is_empty()).then_some(name)
            })
            .collect();
        if let Some(first) = names.first() {
            self.attrs.insert("author".into(), first.clone());
            self.attrs.insert("authors".into(), names.join(", "));
            self.authors = Some(names.join(", "));
        }
    }

    /// "v1.2, 2024-05-01: A remark", "2024-05-01" or "v1.2".
    fn revision_line(&mut self, t: &str) {
        let (head, remark) = match t.split_once(": ") {
            Some((h, r)) => (h, Some(r.trim())),
            None => (t, None),
        };
        let parts: Vec<&str> = head.split(',').map(str::trim).collect();
        let looks_versioned = |s: &str| {
            let s = s.trim_start_matches(['v', 'V']);
            s.chars().next().is_some_and(|c| c.is_ascii_digit()) && !s.contains('-')
        };
        match parts.as_slice() {
            [n, d, ..] => {
                self.attrs.insert("revnumber".into(), n.to_string());
                self.attrs.insert("revdate".into(), d.to_string());
            }
            [one] if looks_versioned(one) && one.starts_with(['v', 'V']) => {
                self.attrs.insert("revnumber".into(), one.to_string());
            }
            [one] => {
                self.attrs.insert("revdate".into(), one.to_string());
            }
            [] => {}
        }
        if let Some(r) = remark.filter(|r| !r.is_empty()) {
            self.attrs.insert("revremark".into(), r.to_string());
        }
    }

    fn set_attr(&mut self, name: String, value: Option<&str>) {
        match value {
            Some(v) => {
                let v = inline::substitute_attrs(v, &self.attrs);
                if name == "author" {
                    self.authors = Some(v.clone()).filter(|a| !a.is_empty());
                }
                self.attrs.insert(name, v);
            }
            None => {
                self.attrs.remove(&name);
            }
        }
    }

    pub(super) fn inlines(&mut self, text: &str, hardbreaks: bool) -> Inlines {
        inline::parse(self, text, hardbreaks, SpanStyle::default())
    }

    /// Parse `lines` into `sink`, one block at a time.
    fn run(&mut self, lines: &[Line], depth: usize, sink: &mut Sink) {
        let mut i = 0;
        let mut attrs = Attrs::default();
        while i < lines.len() {
            i = self.block(lines, i, depth, sink, &mut attrs, &[]);
        }
    }

    /// Parse one block starting at line `i` (after any attribute and title
    /// lines, which collect in `attrs`). Returns the line after it.
    /// `ancestors` are the list markers open around it.
    fn block(
        &mut self,
        lines: &[Line],
        mut i: usize,
        depth: usize,
        sink: &mut Sink,
        attrs: &mut Attrs,
        ancestors: &[Marker],
    ) -> usize {
        let line = lines[i];
        let t = line.text;
        if t.is_empty() {
            return i + 1;
        }
        if is_comment(t) {
            return i + 1;
        }
        if let Some((name, value)) = attr_entry(t) {
            self.set_attr(name, value);
            return i + 1;
        }
        if let Some(id) = anchor_line(t) {
            attrs.line.get_or_insert(line.no);
            attrs.id = Some(id.to_string());
            return i + 1;
        }
        if let Some(list) = attr_line(t) {
            attrs.line.get_or_insert(line.no);
            attrs.add_list(list);
            return i + 1;
        }
        if let Some(title) = title_line(t)
            && delimiter(t).is_none()
        {
            attrs.line.get_or_insert(line.no);
            attrs.title = Some(title.to_string());
            return i + 1;
        }
        let taken = std::mem::take(attrs);
        let attrs = taken;
        let at = attrs.line.unwrap_or(line.no);
        if sink.top {
            self.top_block = sink.blocks.len();
        }
        if let Some(id) = &attrs.id {
            self.anchors.push((slugify(id), self.top_block));
        }
        let align = match attrs.named.get("align").map(String::as_str) {
            Some("center") => Align::Center,
            Some("right") => Align::Right,
            Some("left") => Align::Left,
            _ if attrs.roles.iter().any(|r| r == "text-center") => Align::Center,
            _ if attrs.roles.iter().any(|r| r == "text-right") => Align::Right,
            _ => Align::None,
        };

        if let Some(kind) = delimiter(t) {
            let end = skip_block(lines, i);
            let inner_end = if end > i + 1 && closes(t, kind, lines[end - 1].text) {
                end - 1
            } else {
                end
            };
            let inner = &lines[(i + 1).min(inner_end)..inner_end];
            self.delimited(kind, t, inner, &attrs, depth, sink, at, align);
            return end;
        }
        if let Some((level, title)) = heading(t)
            && ancestors.is_empty()
        {
            self.section(level, title, &attrs, sink, at);
            return i + 1;
        }
        if is_rule(t) {
            sink.push(Block::Rule, at, Align::None);
            return i + 1;
        }
        if t == "<<<" {
            return i + 1;
        }
        if let Some((name, target, list)) = block_macro(t) {
            self.macro_block(name, target, list, attrs, sink, at, align);
            return i + 1;
        }
        if list_item(t).is_some() {
            let (block, next) = self.list(lines, i, depth, ancestors, &attrs);
            self.titled(&attrs, sink, at);
            sink.push(block, at, align);
            return next;
        }
        if t.starts_with("> ") || t == ">" {
            let start = i;
            while i < lines.len() && (lines[i].text.starts_with("> ") || lines[i].text == ">") {
                i += 1;
            }
            let inner: Vec<Line> = lines[start..i]
                .iter()
                .map(|l| Line {
                    no: l.no,
                    text: l
                        .text
                        .strip_prefix('>')
                        .unwrap_or("")
                        .strip_prefix(' ')
                        .unwrap_or(""),
                })
                .collect();
            let body = self.nested(&inner, depth);
            sink.push(Block::Quote(body), at, align);
            return i;
        }

        // A paragraph: lines up to a blank line, a delimiter, or (in a list)
        // a list item or continuation.
        let literal = t.starts_with([' ', '\t']);
        let start = i;
        let mut body: Vec<&str> = Vec::new();
        while i < lines.len() {
            let t = lines[i].text;
            if t.is_empty() {
                break;
            }
            if i > start {
                if delimiter(t).is_some() && !literal {
                    break;
                }
                if (!ancestors.is_empty() || !literal)
                    && list_item(t).is_some_and(|li| !matches!(li.marker, Marker::Desc(_)))
                {
                    break;
                }
                if !ancestors.is_empty() && t == "+" {
                    break;
                }
                if is_comment(t) && !literal {
                    i += 1;
                    continue;
                }
            }
            body.push(t);
            i += 1;
        }
        self.paragraph(&body, literal, attrs, sink, at, align);
        i
    }

    /// Parse lines into blocks of their own (a container's body).
    fn nested(&mut self, lines: &[Line], depth: usize) -> Vec<Block> {
        let mut sink = Sink::nested();
        if depth + 1 > MAX_DEPTH {
            let text = lines.iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
            sink.push(plain_code(String::new(), text), 0, Align::None);
        } else {
            self.run(lines, depth + 1, &mut sink);
        }
        sink.blocks
    }

    /// A block title (`.Title`) shown as a bold line before the block.
    fn titled(&mut self, attrs: &Attrs, sink: &mut Sink, at: usize) {
        if let Some(title) = &attrs.title {
            let inl = inline::parse(self, title, false, bold());
            sink.push(Block::Paragraph(inl), at, Align::None);
        }
    }

    fn section(&mut self, level: u8, title: &str, attrs: &Attrs, sink: &mut Sink, at: usize) {
        let discrete = attrs.style_is(&["discrete", "float"]);
        let mut content = self.inlines(title, false);
        let plain = inline_text(&content);
        if !discrete && level >= 2 && self.attrs.contains_key("sectnums") {
            let l = level as usize;
            self.sect[l] += 1;
            for n in &mut self.sect[l + 1..] {
                *n = 0;
            }
            let number: Vec<String> = self.sect[2..=l].iter().map(|n| n.to_string()).collect();
            content.insert(
                0,
                text(format!("{}. ", number.join(".")), SpanStyle::default()),
            );
        }
        let id = match &attrs.id {
            Some(id) => id.clone(),
            None => self.auto_id(&plain),
        };
        let slug = slugify(&id);
        self.titles
            .entry(slug.clone())
            .or_insert_with(|| plain.clone());
        let text_all = inline_text(&content);
        if sink.top && !discrete {
            self.outline.push(Heading {
                level,
                text: text_all,
                slug: slug.clone(),
                block: sink.blocks.len(),
            });
        }
        sink.push(
            Block::Heading {
                level,
                content,
                slug,
            },
            at,
            Align::None,
        );
    }

    /// Asciidoctor's section id: `_` + the title in lower case with words
    /// joined by `_` (both settable with `:idprefix:` and `:idseparator:`),
    /// `_2`, `_3` for repeats.
    fn auto_id(&mut self, title: &str) -> String {
        let prefix = self.attrs.get("idprefix").cloned().unwrap_or_default();
        let sep = self
            .attrs
            .get("idseparator")
            .cloned()
            .unwrap_or_default()
            .chars()
            .next();
        let mut id = String::new();
        let mut pending = false;
        for c in title.to_lowercase().chars() {
            if c.is_alphanumeric() || c == '_' {
                if pending && !id.is_empty() {
                    id.extend(sep);
                }
                pending = false;
                id.push(c);
            } else if matches!(c, ' ' | '-' | '.') {
                pending = true;
            }
        }
        let base = format!("{prefix}{id}");
        let n = self.ids.entry(base.clone()).or_insert(0);
        *n += 1;
        if *n == 1 {
            base
        } else {
            format!("{base}{}{n}", sep.map(String::from).unwrap_or_default())
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn delimited(
        &mut self,
        kind: Delim,
        open: &str,
        inner: &[Line],
        attrs: &Attrs,
        depth: usize,
        sink: &mut Sink,
        at: usize,
        align: Align,
    ) {
        let raw = || inner.iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
        if let Some(id) = &attrs.id
            && let Some(title) = &attrs.title
        {
            self.titles
                .entry(slugify(id))
                .or_insert_with(|| title.clone());
        }
        match kind {
            Delim::Comment => {}
            Delim::Listing | Delim::Literal | Delim::Fenced => {
                let lang = if kind == Delim::Fenced {
                    open.trim_start_matches('`').trim().to_string()
                } else {
                    self.code_lang(attrs, kind == Delim::Listing)
                };
                self.titled(attrs, sink, at);
                sink.push(code_block(lang, raw()), at, align);
            }
            Delim::Pass => {
                if let Some(b) = self.stem_block(attrs, raw()) {
                    sink.push(b, at, align);
                } else {
                    // Raw HTML (a README's centred logo): through the
                    // Markdown sanitiser's allow-list, never run.
                    let html = crate::parse::blocks(&raw());
                    for (n, b) in html.blocks.into_iter().enumerate() {
                        let a = html.aligns.get(n).copied().unwrap_or(Align::None);
                        sink.push(b, at, if align == Align::None { a } else { align });
                    }
                }
            }
            Delim::Table => {
                self.titled(attrs, sink, at);
                let block = table::parse(self, open, inner, attrs);
                sink.push(block, at, align);
            }
            Delim::Quote if attrs.style_is(&["verse"]) => {
                let text = raw();
                let mut body = vec![Block::Paragraph(self.inlines(&text, true))];
                self.attribution(attrs, &mut body);
                self.titled(attrs, sink, at);
                sink.push(Block::Quote(body), at, align);
            }
            Delim::Example | Delim::Sidebar | Delim::Quote | Delim::Open => {
                let style = attrs.style.as_deref().unwrap_or("");
                if kind == Delim::Open && attrs.style_is(&["source", "listing", "literal"]) {
                    let lang = self.code_lang(attrs, true);
                    self.titled(attrs, sink, at);
                    sink.push(code_block(lang, raw()), at, align);
                    return;
                }
                if attrs.style_is(&["stem", "latexmath", "asciimath", "mermaid"])
                    && let Some(b) = self.stem_block(attrs, raw())
                {
                    sink.push(b, at, align);
                    return;
                }
                let mut body = self.nested(inner, depth);
                if let Some(label) = admonition_label(style) {
                    let block = self.admonition(label, attrs.title.as_deref(), body);
                    sink.push(block, at, align);
                    return;
                }
                if kind == Delim::Example && attrs.has_option("collapsible") {
                    let summary = match &attrs.title {
                        Some(t) => self.inlines(t, false),
                        None => vec![text("Details", SpanStyle::default())],
                    };
                    sink.push(Block::Details { summary, body }, at, align);
                    return;
                }
                if kind == Delim::Open
                    && !attrs.style_is(&["abstract", "partintro", "quote", "example", "sidebar"])
                {
                    // An open block only groups: its blocks stand in place.
                    self.titled(attrs, sink, at);
                    for b in body {
                        sink.push(b, at, align);
                    }
                    return;
                }
                if kind == Delim::Quote || attrs.style_is(&["quote"]) {
                    self.attribution(attrs, &mut body);
                }
                if let Some(t) = &attrs.title {
                    let title = inline::parse(self, t, false, bold());
                    body.insert(0, Block::Paragraph(title));
                }
                sink.push(Block::Quote(body), at, align);
            }
        }
    }

    /// The language of a listing: `[source,rust]`, or the document's
    /// `:source-language:` for a bare `[source]`. Diagram styles
    /// (`[plantuml]`) name themselves.
    fn code_lang(&self, attrs: &Attrs, listing: bool) -> String {
        match attrs.style.as_deref() {
            Some(s) if s.eq_ignore_ascii_case("source") => attrs
                .pos(1)
                .map(str::to_string)
                .or_else(|| attrs.named.get("language").cloned())
                .or_else(|| self.attrs.get("source-language").cloned())
                .unwrap_or_default(),
            Some(s) if s.eq_ignore_ascii_case("listing") || s.eq_ignore_ascii_case("literal") => {
                String::new()
            }
            Some(s) if !s.is_empty() => s.to_string(),
            _ if listing => attrs.named.get("language").cloned().unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// `[stem]`, `[latexmath]`, `[asciimath]` and `[mermaid]` blocks.
    fn stem_block(&self, attrs: &Attrs, text: String) -> Option<Block> {
        let style = attrs.style.as_deref()?.to_ascii_lowercase();
        let interpreter = match style.as_str() {
            "stem" => self
                .attrs
                .get("stem")
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default(),
            other => other.to_string(),
        };
        Some(match interpreter.as_str() {
            "mermaid" => Block::Mermaid(text),
            "latexmath" | "latex" | "tex" => Block::Math(text),
            "asciimath" | "" => code_block("asciimath".into(), text),
            _ => return None,
        })
    }

    fn admonition(&mut self, label: &str, title: Option<&str>, mut body: Vec<Block>) -> Block {
        match title {
            Some(t) => {
                let mut inl = vec![text(format!("{label}: "), bold())];
                inl.extend(inline::parse(self, t, false, bold()));
                body.insert(0, Block::Paragraph(inl));
            }
            None => match body.first_mut() {
                Some(Block::Paragraph(p)) => p.insert(0, text(format!("{label}: "), bold())),
                _ => body.insert(0, Block::Paragraph(vec![text(label, bold())])),
            },
        }
        Block::Quote(body)
    }

    /// "— Author, Source" under a quote.
    fn attribution(&mut self, attrs: &Attrs, body: &mut Vec<Block>) {
        let who = attrs
            .pos(1)
            .map(str::to_string)
            .or_else(|| attrs.named.get("attribution").cloned());
        let cite = attrs
            .pos(2)
            .map(str::to_string)
            .or_else(|| attrs.named.get("citetitle").cloned());
        let line = match (who, cite) {
            (Some(w), Some(c)) => format!("— {w}, {c}"),
            (Some(w), None) => format!("— {w}"),
            (None, Some(c)) => format!("— {c}"),
            (None, None) => return,
        };
        body.push(Block::Paragraph(vec![text(line, italic())]));
    }

    #[allow(clippy::too_many_arguments)]
    fn macro_block(
        &mut self,
        name: &str,
        target: &str,
        list: &str,
        mut attrs: Attrs,
        sink: &mut Sink,
        at: usize,
        align: Align,
    ) {
        let target = inline::substitute_attrs(target, &self.attrs);
        match name {
            "image" => {
                attrs.add_list(list);
                let align = match attrs.named.get("align").map(String::as_str) {
                    Some("center") => Align::Center,
                    Some("right") => Align::Right,
                    Some("left") => Align::Left,
                    _ => align,
                };
                let image = self.image(&target, &attrs);
                let title = attrs.title.take();
                sink.push(Block::Paragraph(vec![image]), at, align);
                if let Some(t) = title {
                    let inl = inline::parse(self, &t, false, italic());
                    sink.push(Block::Paragraph(inl), at, align);
                }
            }
            "toc" => {}
            "include" | "video" | "audio" => {
                self.titled(&attrs, sink, at);
                let label = match name {
                    "include" => "Included file: ",
                    "video" => "Video: ",
                    _ => "Audio: ",
                };
                let link = crate::html::safe_target(&target).then(|| target.clone());
                sink.push(
                    Block::Paragraph(vec![
                        text(label, italic()),
                        Inline::Text {
                            text: target.clone(),
                            style: SpanStyle::default(),
                            link,
                        },
                    ]),
                    at,
                    align,
                );
            }
            _ => {
                // An unknown block macro: its text, as written.
                let line = format!("{name}::{target}[{list}]");
                let inl = self.inlines(&line, false);
                sink.push(Block::Paragraph(inl), at, align);
            }
        }
    }

    /// An image with `alt`, `width` and `height` from its attributes, under
    /// `:imagesdir:` when relative. A target that isn't allowed shows its
    /// alt text.
    pub(super) fn image(&self, target: &str, attrs: &Attrs) -> Inline {
        let alt = attrs
            .pos(0)
            .map(str::to_string)
            .or_else(|| attrs.named.get("alt").cloned())
            .unwrap_or_else(|| {
                let file = target.rsplit('/').next().unwrap_or(target);
                let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
                stem.replace(['-', '_'], " ")
            });
        let num = |s: Option<&String>| s.and_then(|v| crate::html::css_px(v));
        let width = num(attrs.positional.get(1)).or_else(|| num(attrs.named.get("width")));
        let height = num(attrs.positional.get(2)).or_else(|| num(attrs.named.get("height")));
        let src = self.image_path(target);
        if crate::html::safe_target(&src) {
            Inline::Image {
                src,
                alt,
                width,
                height,
            }
        } else {
            text(alt, SpanStyle::default())
        }
    }

    fn image_path(&self, target: &str) -> String {
        let absolute =
            target.contains("://") || target.starts_with('/') || target.starts_with("data:");
        match self.attrs.get("imagesdir").filter(|d| !d.is_empty()) {
            Some(dir) if !absolute => format!("{}/{}", dir.trim_end_matches('/'), target),
            _ => target.to_string(),
        }
    }

    fn paragraph(
        &mut self,
        body: &[&str],
        literal: bool,
        attrs: Attrs,
        sink: &mut Sink,
        at: usize,
        align: Align,
    ) {
        if body.is_empty() {
            return;
        }
        let raw = || body.join("\n");
        if literal || attrs.style_is(&["literal", "listing", "source"]) {
            let lang = if literal {
                String::new()
            } else {
                self.code_lang(&attrs, true)
            };
            let text = if literal { dedent(body) } else { raw() };
            self.titled(&attrs, sink, at);
            sink.push(code_block(lang, text), at, align);
            return;
        }
        if attrs.style_is(&["stem", "latexmath", "asciimath", "mermaid"])
            && let Some(b) = self.stem_block(&attrs, raw())
        {
            sink.push(b, at, align);
            return;
        }
        if attrs.style_is(&["pass"]) {
            for b in crate::parse::blocks(&raw()).blocks {
                sink.push(b, at, align);
            }
            return;
        }
        if let Some(label) = attrs.style.as_deref().and_then(admonition_label) {
            let inl = self.inlines(&raw(), attrs.has_option("hardbreaks"));
            let block = self.admonition(label, attrs.title.as_deref(), vec![Block::Paragraph(inl)]);
            sink.push(block, at, align);
            return;
        }
        if let Some((label, rest)) = admonition_paragraph(body[0]) {
            let mut text = rest.to_string();
            for l in &body[1..] {
                text.push('\n');
                text.push_str(l);
            }
            let inl = self.inlines(&text, attrs.has_option("hardbreaks"));
            let block = self.admonition(label, attrs.title.as_deref(), vec![Block::Paragraph(inl)]);
            sink.push(block, at, align);
            return;
        }
        if attrs.style_is(&["quote", "verse"]) {
            let verse = attrs.style_is(&["verse"]);
            let inl = self.inlines(&raw(), verse);
            let mut q = vec![Block::Paragraph(inl)];
            self.attribution(&attrs, &mut q);
            self.titled(&attrs, sink, at);
            sink.push(Block::Quote(q), at, align);
            return;
        }
        if attrs.style_is(&["example", "sidebar", "abstract"]) {
            let inl = self.inlines(&raw(), false);
            let mut q = vec![Block::Paragraph(inl)];
            if let Some(t) = &attrs.title {
                let title = inline::parse(self, t, false, bold());
                q.insert(0, Block::Paragraph(title));
            }
            sink.push(Block::Quote(q), at, align);
            return;
        }
        let hard = attrs.has_option("hardbreaks") || self.attrs.contains_key("hardbreaks-option");
        let inl = self.inlines(&raw(), hard);
        self.titled(&attrs, sink, at);
        if has_content(&inl) {
            sink.push(Block::Paragraph(inl), at, align);
        }
    }

    /// A list starting at line `i`: its items and any lists nested in them.
    fn list(
        &mut self,
        lines: &[Line],
        mut i: usize,
        depth: usize,
        ancestors: &[Marker],
        attrs: &Attrs,
    ) -> (Block, usize) {
        let Some(first) = list_item(lines[i].text) else {
            return (Block::Paragraph(Vec::new()), i + 1);
        };
        let marker = first.marker.clone();
        let mut chain: Vec<Marker> = ancestors.to_vec();
        chain.push(marker.clone());
        let start = match &marker {
            Marker::Ordered(_) | Marker::Callout => Some(
                attrs
                    .named
                    .get("start")
                    .and_then(|s| s.parse().ok())
                    .or(first.number)
                    .unwrap_or(1),
            ),
            _ => None,
        };
        let desc = matches!(marker, Marker::Desc(_));
        let mut items: Vec<Item> = Vec::new();
        'items: while i < lines.len() {
            let Some(li) = list_item(lines[i].text) else {
                break;
            };
            if li.marker != marker {
                break;
            }
            // The item's own text: its line and the lines run on to it.
            let mut task = None;
            let mut text_lines: Vec<&str> = Vec::new();
            let mut item_text = li.text;
            if matches!(marker, Marker::Bullet(_)) {
                for (box_, done) in [
                    ("[ ] ", false),
                    ("[x] ", true),
                    ("[X] ", true),
                    ("[*] ", true),
                ] {
                    if let Some(rest) = item_text.strip_prefix(box_) {
                        task = Some(done);
                        item_text = rest;
                    }
                }
            }
            if !item_text.is_empty() {
                text_lines.push(item_text);
            }
            let term = li.term;
            i += 1;
            let mut blocks: Vec<Block> = Vec::new();
            // Lines run on until a blank, a list item, `+` or a delimiter.
            while i < lines.len() {
                let t = lines[i].text;
                if t.is_empty()
                    || t == "+"
                    || list_item(t).is_some()
                    || delimiter(t).is_some()
                    || attr_line(t).is_some()
                {
                    break;
                }
                if !is_comment(t) {
                    text_lines.push(t.trim_start());
                }
                i += 1;
            }
            if desc {
                let term_inl = inline::parse(self, term, false, bold());
                blocks.push(Block::Paragraph(term_inl));
            }
            if !text_lines.is_empty() {
                let inl = self.inlines(&text_lines.join("\n"), false);
                blocks.push(Block::Paragraph(inl));
            }
            // What belongs to the item after its text: continuations and
            // nested lists, across blank lines.
            loop {
                let mut j = i;
                while j < lines.len() && lines[j].text.is_empty() {
                    j += 1;
                }
                let Some(next) = lines.get(j) else {
                    i = j;
                    break 'items;
                };
                let t = next.text;
                if t == "+" && j == i {
                    // A continuation: the next block joins this item.
                    let mut sink = Sink::nested();
                    let mut a = Attrs::default();
                    let mut k = j + 1;
                    // Attribute and title lines, then one block.
                    while k < lines.len()
                        && sink.blocks.is_empty()
                        && !lines[k].text.is_empty()
                        && list_item(lines[k].text).is_none_or(|li| !chain.contains(&li.marker))
                    {
                        k = if depth + 1 > MAX_DEPTH {
                            k + 1
                        } else {
                            self.block(lines, k, depth + 1, &mut sink, &mut a, &chain)
                        };
                    }
                    blocks.extend(sink.blocks);
                    i = k;
                    continue;
                }
                if let Some(nli) = list_item(t) {
                    if nli.marker == marker {
                        i = j;
                        break;
                    }
                    if chain.contains(&nli.marker) {
                        // An outer list's item: this list ends here.
                        items.push(Item { task, blocks });
                        i = j;
                        break 'items;
                    }
                    if depth + 1 > MAX_DEPTH {
                        i = j;
                        break;
                    }
                    let (nested, after) = self.list(lines, j, depth + 1, &chain, &Attrs::default());
                    blocks.push(nested);
                    i = after;
                    continue;
                }
                if desc && j > i && lines[j].text.starts_with([' ', '\t']) && blocks.len() == 1 {
                    // "term::", a blank line, then an indented definition.
                    let mut k = j;
                    let mut def = Vec::new();
                    while k < lines.len() && !lines[k].text.is_empty() {
                        def.push(lines[k].text.trim_start());
                        k += 1;
                    }
                    let inl = self.inlines(&def.join("\n"), false);
                    blocks.push(Block::Paragraph(inl));
                    i = k;
                    continue;
                }
                // Anything else ends the list.
                items.push(Item { task, blocks });
                i = j;
                break 'items;
            }
            items.push(Item { task, blocks });
        }
        (Block::List { start, items }, i)
    }

    /// Fill in the text of `<<id>>` cross references from the titles of the
    /// sections they point at.
    fn resolve_xrefs(&self, blocks: &mut [Block]) {
        fn inl(titles: &HashMap<String, String>, v: &mut [Inline]) {
            for i in v {
                if let Inline::Text { text, .. } = i
                    && let Some(id) = text.strip_prefix(XREF)
                {
                    *text = titles
                        .get(&slugify(id))
                        .cloned()
                        .unwrap_or_else(|| format!("[{id}]"));
                }
            }
        }
        fn walk(titles: &HashMap<String, String>, blocks: &mut [Block]) {
            for b in blocks {
                match b {
                    Block::Heading { content, .. } | Block::Paragraph(content) => {
                        inl(titles, content)
                    }
                    Block::List { items, .. } => {
                        for it in items {
                            walk(titles, &mut it.blocks);
                        }
                    }
                    Block::Quote(b) | Block::Footnote { body: b, .. } => walk(titles, b),
                    Block::Details { summary, body } => {
                        inl(titles, summary);
                        walk(titles, body);
                    }
                    Block::Table { head, rows, .. } => {
                        for c in head.iter_mut().chain(rows.iter_mut().flatten()) {
                            inl(titles, c);
                        }
                    }
                    _ => {}
                }
            }
        }
        walk(&self.titles, blocks);
    }
}

/// The line after a delimited block opening at `i`: past its closing line,
/// or the end when it never closes.
fn skip_block(lines: &[Line], i: usize) -> usize {
    let open = lines[i].text;
    let Some(kind) = delimiter(open) else {
        return i + 1;
    };
    // An open block `--` holds no `--` of its own; others match exactly.
    lines[i + 1..]
        .iter()
        .position(|l| closes(open, kind, l.text))
        .map_or(lines.len(), |p| i + 1 + p + 1)
}

/// Lines with their common indent removed (a literal paragraph).
fn dedent(lines: &[&str]) -> String {
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| l.get(indent..).unwrap_or(l.trim_start()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn plain_code(lang: String, text: String) -> Block {
    Block::Code {
        tokens: crate::highlight::highlight(&lang, &text),
        lang,
        text,
    }
}

/// A listing, or a diagram or formula when its language says so.
fn code_block(lang: String, text: String) -> Block {
    match lang.to_ascii_lowercase().as_str() {
        "mermaid" => Block::Mermaid(text),
        "math" | "latex" | "tex" | "latexmath" => Block::Math(text),
        _ => plain_code(lang, text),
    }
}
