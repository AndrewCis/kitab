// SPDX-License-Identifier: AGPL-3.0-or-later

//! Plain-text and data files that open straight into the editor: JSON and
//! its relatives, INI and the formats that share it (TOML, systemd units,
//! `.desktop`, `.inf`, `.reg`…), `.env`, logs, ignore lists and text. Colours come from small line tokenizers here, not
//! syntect: they run on the lines on screen only, every frame, so they must
//! be cheap and need nothing from the lines above. JSON also gets its fold
//! ranges, worked out once per edit.

use crate::model::{Token, TokenKind};
use std::path::Path;

/// What a text file is, for its colours and folding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Json,
    /// One JSON value per line (`.jsonl`, `.ndjson`): JSON's colours, but the
    /// file as a whole isn't one JSON document.
    JsonLines,
    Ini,
    Env,
    Log,
    /// Lists with `#` comments: `.gitignore`, `hosts`, `fstab`.
    Lines,
    /// Comma- and tab-separated values.
    Csv,
    Tsv,
    Plain,
}

/// Extensions that open in the editor (`.txt` opens as a book first).
pub const CODE_EXTENSIONS: &[&str] = &[
    "json",
    "jsonc",
    "json5",
    "geojson",
    "webmanifest",
    "har",
    "code-workspace",
    "jsonl",
    "ndjson",
    "ini",
    "cfg",
    "conf",
    "toml",
    "properties",
    "desktop",
    "service",
    "timer",
    "socket",
    "mount",
    "inf",
    "url",
    "reg",
    "env",
    "log",
    "gitignore",
    "dockerignore",
    "npmignore",
    "csv",
    "tsv",
    "srt",
    "vtt",
];

/// Whole file names (lower case) and the language each is written in: tool
/// settings named only by a dot, and Unix files with no extension.
const NAMES: &[(&str, Lang)] = &[
    (".babelrc", Lang::Json),
    (".eslintrc", Lang::Json),
    (".prettierrc", Lang::Json),
    (".jshintrc", Lang::Json),
    (".swcrc", Lang::Json),
    (".stylelintrc", Lang::Json),
    (".editorconfig", Lang::Ini),
    (".gitconfig", Lang::Ini),
    (".gitmodules", Lang::Ini),
    (".npmrc", Lang::Ini),
    (".gitignore", Lang::Lines),
    (".dockerignore", Lang::Lines),
    (".npmignore", Lang::Lines),
    (".gitattributes", Lang::Lines),
    ("hosts", Lang::Lines),
    ("fstab", Lang::Lines),
    ("crontab", Lang::Lines),
    ("license", Lang::Plain),
    ("licence", Lang::Plain),
    ("copying", Lang::Plain),
    ("authors", Lang::Plain),
    ("notice", Lang::Plain),
];

impl Lang {
    /// The language a file is written in, from its name: `.json`, `.ini`,
    /// `.env` (and `.env.local`, `prod.env`), `.log`, `.txt`. `None` for
    /// anything else.
    pub fn from_path(path: &Path) -> Option<Lang> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if name == ".env" || name.starts_with(".env.") {
            return Some(Lang::Env);
        }
        if let Some((_, lang)) = NAMES.iter().find(|(n, _)| *n == name) {
            return Some(*lang);
        }
        let ext = name.rsplit_once('.').map(|(_, e)| e)?;
        Some(match ext {
            "json" | "jsonc" | "json5" | "geojson" | "webmanifest" | "har" | "code-workspace" => {
                Lang::Json
            }
            "jsonl" | "ndjson" => Lang::JsonLines,
            "ini" | "cfg" | "conf" | "toml" | "properties" | "desktop" | "service" | "timer"
            | "socket" | "mount" | "inf" | "url" | "reg" => Lang::Ini,
            "env" => Lang::Env,
            "log" => Lang::Log,
            "gitignore" | "dockerignore" | "npmignore" => Lang::Lines,
            "csv" => Lang::Csv,
            "tsv" => Lang::Tsv,
            // Subtitles: their timestamps colour as a log's do.
            "srt" | "vtt" => Lang::Log,
            "txt" => Lang::Plain,
            _ => return None,
        })
    }

    /// A short name for the status line.
    pub fn label(self) -> &'static str {
        match self {
            Lang::Json => "JSON",
            Lang::JsonLines => "JSON Lines",
            Lang::Ini => "Settings",
            Lang::Env => "Environment",
            Lang::Log => "Log",
            Lang::Lines => "Text",
            Lang::Csv => "CSV",
            Lang::Tsv => "TSV",
            Lang::Plain => "Plain text",
        }
    }

    /// The colours of one line (byte ranges into it).
    pub fn tokens(self, line: &str) -> Vec<Token> {
        // A very long line (minified JSON) is coloured up to here only.
        const MAX: usize = 4096;
        let mut end = line.len().min(MAX);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        let line = &line[..end];
        match self {
            Lang::Json | Lang::JsonLines => json_tokens(line),
            Lang::Ini => ini_tokens(line),
            Lang::Env => env_tokens(line),
            Lang::Log => log_tokens(line),
            Lang::Lines => comment_tokens(line),
            Lang::Csv => separated_tokens(line, b','),
            Lang::Tsv => separated_tokens(line, b'\t'),
            Lang::Plain => Vec::new(),
        }
    }
}

/// A CSV or TSV line: separators, quoted fields and numbers.
fn separated_tokens(line: &str, sep: u8) -> Vec<Token> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let field = |out: &mut Vec<Token>, a: usize, z: usize| {
        let text = line[a..z].trim();
        if text.is_empty() {
            return;
        }
        let lead = a + (line[a..z].len() - line[a..z].trim_start().len());
        let kind = if text.starts_with('"') {
            TokenKind::String
        } else if text.parse::<f64>().is_ok() {
            TokenKind::Number
        } else {
            return;
        };
        out.push(tok(lead, lead + text.len(), kind));
    };
    let mut quoted = false;
    while i < b.len() {
        match b[i] {
            b'"' => quoted = !quoted,
            c if c == sep && !quoted => {
                field(&mut out, start, i);
                out.push(tok(i, i + 1, TokenKind::Punctuation));
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    field(&mut out, start, b.len());
    out
}

/// A list with `#` comments: the comment lines.
fn comment_tokens(line: &str) -> Vec<Token> {
    let t = line.trim_start();
    if t.starts_with('#') {
        vec![tok(line.len() - t.len(), line.len(), TokenKind::Comment)]
    } else {
        Vec::new()
    }
}

fn tok(start: usize, end: usize, kind: TokenKind) -> Token {
    Token { start, end, kind }
}

/// JSON (and JSONC's comments): keys, strings, numbers, `true`/`false`/
/// `null`, punctuation. A string left open runs to the end of the line.
fn json_tokens(line: &str) -> Vec<Token> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b'"' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                // A key: the next thing after the string is a colon.
                let rest = line[i..].trim_start();
                let kind = if rest.starts_with(':') {
                    TokenKind::Function
                } else {
                    TokenKind::String
                };
                out.push(tok(start, i, kind));
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                out.push(tok(i, b.len(), TokenKind::Comment));
                break;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let end = line[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
                out.push(tok(i, end, TokenKind::Comment));
                i = end;
            }
            b'-' | b'0'..=b'9' => {
                let start = i;
                i += 1;
                while i < b.len() && matches!(b[i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                {
                    i += 1;
                }
                out.push(tok(start, i, TokenKind::Number));
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                out.push(tok(i, i + 1, TokenKind::Punctuation));
                i += 1;
            }
            b'a'..=b'z' | b'A'..=b'Z' => {
                let start = i;
                while i < b.len() && b[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                if matches!(&line[start..i], "true" | "false" | "null") {
                    out.push(tok(start, i, TokenKind::Keyword));
                }
            }
            _ => i += 1,
        }
    }
    out
}

/// `; comment`, `# comment`, `[section]`, `key = value`.
fn ini_tokens(line: &str) -> Vec<Token> {
    let t = line.trim_start();
    let lead = line.len() - t.len();
    if t.starts_with(';') || t.starts_with('#') {
        return vec![tok(lead, line.len(), TokenKind::Comment)];
    }
    if t.starts_with('[') {
        let end = t.find(']').map_or(line.len(), |e| lead + e + 1);
        return vec![tok(lead, end, TokenKind::Tag)];
    }
    key_value(line, &['=', ':'])
}

/// `# comment`, `export KEY=value`, `KEY="value"`.
fn env_tokens(line: &str) -> Vec<Token> {
    let t = line.trim_start();
    let lead = line.len() - t.len();
    if t.starts_with('#') {
        return vec![tok(lead, line.len(), TokenKind::Comment)];
    }
    let mut out = Vec::new();
    let mut offset = 0;
    if let Some(rest) = t.strip_prefix("export ") {
        out.push(tok(lead, lead + 6, TokenKind::Keyword));
        offset = line.len() - rest.len();
    }
    let mut kv = key_value(&line[offset..], &['=']);
    for k in &mut kv {
        k.start += offset;
        k.end += offset;
    }
    out.extend(kv);
    out
}

/// A key, the separator, and the value (a number, a quoted string, or text;
/// a ` #` comment after it on `.env` lines).
fn key_value(line: &str, seps: &[char]) -> Vec<Token> {
    let Some(at) = line.find(seps) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let key_start = line.len() - line.trim_start().len();
    let key_end = line[..at].trim_end().len();
    if key_end > key_start {
        out.push(tok(key_start, key_end, TokenKind::Function));
    }
    out.push(tok(at, at + 1, TokenKind::Punctuation));
    let value = &line[at + 1..];
    let v_start = at + 1 + (value.len() - value.trim_start().len());
    // A trailing comment, outside quotes.
    let mut v_end = line.len();
    let mut quote = None;
    for (i, c) in line[v_start..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '#') if i > 0 && line.as_bytes()[v_start + i - 1] == b' ' => {
                v_end = v_start + i;
                out.push(tok(v_end, line.len(), TokenKind::Comment));
                break;
            }
            _ => {}
        }
    }
    let v = line[v_start..v_end].trim_end();
    if !v.is_empty() {
        let kind = if v.parse::<f64>().is_ok() {
            TokenKind::Number
        } else if matches!(
            v.to_ascii_lowercase().as_str(),
            "true" | "false" | "yes" | "no" | "on" | "off"
        ) {
            TokenKind::Keyword
        } else {
            TokenKind::String
        };
        out.push(tok(v_start, v_start + v.len(), kind));
    }
    out.sort_by_key(|t| t.start);
    out
}

/// Timestamps, levels (ERROR, WARN, INFO, DEBUG…), quoted strings and
/// numbers in a log line.
fn log_tokens(line: &str) -> Vec<Token> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let at_word = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if c.is_ascii_digit() && at_word {
            // A run of digits and date/time punctuation: a timestamp or number.
            let start = i;
            while i < b.len()
                && (b[i].is_ascii_digit()
                    || matches!(b[i], b'-' | b':' | b'.' | b'T' | b'Z' | b'/' | b','))
            {
                i += 1;
            }
            while i > start + 1 && !b[i - 1].is_ascii_digit() && b[i - 1] != b'Z' {
                i -= 1;
            }
            out.push(tok(start, i, TokenKind::Number));
            continue;
        }
        if c.is_ascii_alphabetic() && at_word {
            let start = i;
            while i < b.len() && b[i].is_ascii_alphabetic() {
                i += 1;
            }
            let kind = match line[start..i].to_ascii_uppercase().as_str() {
                "ERROR" | "ERR" | "FATAL" | "CRITICAL" | "CRIT" | "PANIC" | "FAILED" | "FAIL" => {
                    Some(TokenKind::Tag)
                }
                "WARN" | "WARNING" => Some(TokenKind::Type),
                "INFO" | "NOTICE" => Some(TokenKind::Keyword),
                "DEBUG" | "TRACE" | "VERBOSE" => Some(TokenKind::Comment),
                _ => None,
            };
            if let Some(kind) = kind
                && (i == b.len() || !b[i].is_ascii_alphanumeric())
            {
                out.push(tok(start, i, kind));
            }
            continue;
        }
        if c == b'"' {
            let start = i;
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
            out.push(tok(start, i, TokenKind::String));
            continue;
        }
        i += 1;
    }
    out
}

/// A foldable range: the line an object or array opens on, and the line it
/// closes on (later than the first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fold {
    pub start: usize,
    pub end: usize,
}

/// JSON's fold ranges, in order of their first line: every `{` or `[` whose
/// closing bracket is on a later line. Strings and comments are skipped; one
/// pass over the text. Only the outermost range starting on a line is kept.
pub fn json_folds(text: &str) -> Vec<Fold> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut line = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => line += 1,
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                if b.get(i) == Some(&b'\n') {
                    line += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    if b[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'{' | b'[' => open.push(line),
            b'}' | b']' => {
                if let Some(start) = open.pop()
                    && line > start
                {
                    out.push(Fold { start, end: line });
                }
            }
            _ => {}
        }
        i += 1;
    }
    // Outermost first for each start line, then by start.
    out.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    out.dedup_by_key(|f| f.start);
    out
}

/// Where JSON stops being valid, as (line, column), both 1-based; `None`
/// when it parses. Only for the status line: Kitab never refuses to save.
pub fn json_error(text: &str) -> Option<(usize, usize)> {
    json_problem(text).map(|(line, col, _)| (line, col))
}

/// Where JSON stops being valid and why, in a few plain words ("a comma is
/// missing"); `None` when it parses. One pass, like `json_error`.
pub fn json_problem(text: &str) -> Option<(usize, usize, &'static str)> {
    let mut p = JsonCheck {
        b: text.as_bytes(),
        i: 0,
        depth: 0,
        why: "",
    };
    p.ws();
    let ok = p.value() && {
        p.ws();
        p.i == p.b.len() || p.fail("extra text after the end")
    };
    if ok {
        return None;
    }
    let why = if p.why.is_empty() {
        "not valid here"
    } else {
        p.why
    };
    let at = p.i.min(text.len());
    let before = &text.as_bytes()[..at];
    let line = before.iter().filter(|c| **c == b'\n').count() + 1;
    let col_start = before
        .iter()
        .rposition(|c| *c == b'\n')
        .map_or(0, |p| p + 1);
    let col = String::from_utf8_lossy(&before[col_start..])
        .chars()
        .count()
        + 1;
    Some((line, col, why))
}

/// A strict JSON reader that only says where it fails (JSONC comments and
/// trailing commas are allowed, as editors write them).
struct JsonCheck<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
    /// Why it failed, from the first (innermost) place that said so.
    why: &'static str,
}

impl JsonCheck<'_> {
    /// Note why, keeping the innermost reason; always false.
    fn fail(&mut self, why: &'static str) -> bool {
        if self.why.is_empty() {
            self.why = why;
        }
        false
    }

    /// Why a value can't start here.
    fn no_value(&mut self) -> bool {
        let why = match self.b.get(self.i) {
            None => "the file ends too soon",
            Some(b'\'') => "use double quotes, not single",
            Some(b',') => "an extra comma",
            Some(c) if c.is_ascii_alphabetic() => "text needs double quotes",
            Some(_) => "a value is missing",
        };
        self.fail(why)
    }
    fn ws(&mut self) {
        loop {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            }
            if self.b[self.i..].starts_with(b"//") {
                while self.i < self.b.len() && self.b[self.i] != b'\n' {
                    self.i += 1;
                }
            } else if self.b[self.i..].starts_with(b"/*") {
                match self.b[self.i + 2..].windows(2).position(|w| w == b"*/") {
                    Some(p) => self.i += 2 + p + 2,
                    None => {
                        self.i = self.b.len();
                        return;
                    }
                }
            } else {
                return;
            }
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn value(&mut self) -> bool {
        // Deep nesting can't overflow the stack.
        if self.depth > 512 {
            return self.fail("nested too deeply");
        }
        match self.b.get(self.i) {
            Some(b'{') => self.container(b'}', true),
            Some(b'[') => self.container(b']', false),
            Some(b'"') => self.string(),
            Some(b't') => self.word(b"true"),
            Some(b'f') => self.word(b"false"),
            Some(b'n') => self.word(b"null"),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.no_value(),
        }
    }

    fn container(&mut self, close: u8, object: bool) -> bool {
        self.i += 1;
        self.depth += 1;
        self.ws();
        if self.eat(close) {
            self.depth -= 1;
            return true;
        }
        loop {
            if object {
                match self.b.get(self.i) {
                    Some(b'"') => {}
                    None => return self.fail("the file ends too soon"),
                    Some(b'\'') => return self.fail("use double quotes, not single"),
                    Some(b',') => return self.fail("an extra comma"),
                    Some(_) => return self.fail("a name needs double quotes"),
                }
                if !self.string() {
                    return false;
                }
                self.ws();
                if !self.eat(b':') {
                    return self.fail("a colon is missing after the name");
                }
                self.ws();
            }
            if !self.value() {
                return false;
            }
            self.ws();
            if self.eat(b',') {
                self.ws();
                if self.eat(close) {
                    self.depth -= 1;
                    return true;
                }
                continue;
            }
            if self.eat(close) {
                self.depth -= 1;
                return true;
            }
            return match self.b.get(self.i) {
                None if close == b'}' => self.fail("a closing } is missing"),
                None => self.fail("a closing ] is missing"),
                Some(b'"' | b'{' | b'[' | b'-' | b'0'..=b'9' | b't' | b'f' | b'n') => {
                    self.fail("a comma is missing")
                }
                Some(b'}' | b']') => self.fail("the brackets don\u{2019}t match"),
                Some(_) => self.fail("not valid here"),
            };
        }
    }

    fn string(&mut self) -> bool {
        if !self.eat(b'"') {
            return false;
        }
        while let Some(&c) = self.b.get(self.i) {
            match c {
                b'"' => {
                    self.i += 1;
                    return true;
                }
                b'\\' => {
                    self.i += 1;
                    match self.b.get(self.i) {
                        Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => self.i += 1,
                        Some(b'u') => {
                            self.i += 1;
                            for _ in 0..4 {
                                if !self.b.get(self.i).is_some_and(u8::is_ascii_hexdigit) {
                                    return self.fail("a Unicode escape needs four hex digits");
                                }
                                self.i += 1;
                            }
                        }
                        _ => return self.fail("not a valid escape"),
                    }
                }
                b'\n' => return self.fail("a closing \" is missing"),
                0..=0x1f => return self.fail("escape the control character"),
                _ => self.i += 1,
            }
        }
        self.fail("a closing \" is missing")
    }

    fn word(&mut self, w: &[u8]) -> bool {
        if self.b[self.i..].starts_with(w) {
            self.i += w.len();
            true
        } else {
            self.fail("text needs double quotes")
        }
    }

    fn digits(&mut self) -> bool {
        let start = self.i;
        while self.b.get(self.i).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
        }
        self.i > start || self.fail("not a number")
    }

    fn number(&mut self) -> bool {
        self.eat(b'-');
        if self.eat(b'0') {
            if self.b.get(self.i).is_some_and(u8::is_ascii_digit) {
                return self.fail("a number cannot start with a leading zero");
            }
        } else if !self.digits() {
            return false;
        }
        if self.eat(b'.') && !self.digits() {
            return false;
        }
        if self.eat(b'e') || self.eat(b'E') {
            if !self.eat(b'-') {
                self.eat(b'+');
            }
            return self.digits();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(lang: Lang, line: &str) -> Vec<(String, TokenKind)> {
        lang.tokens(line)
            .into_iter()
            .map(|t| (line[t.start..t.end].to_string(), t.kind))
            .collect()
    }

    fn fixture(name: &str) -> (std::path::PathBuf, String) {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/code")
            .join(name);
        let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
        (p, text.replace("\r\n", "\n"))
    }

    /// Every fixture: its language from its name, tokens in bounds and in
    /// order on every line, and the needle it carries.
    #[test]
    fn fixtures_colour_cleanly() {
        for (name, lang) in [
            ("01-nested.json", Lang::Json),
            ("02-comments.jsonc", Lang::Json),
            ("03-invalid.json", Lang::Json),
            ("04-settings.ini", Lang::Ini),
            ("05-sample.env", Lang::Env),
            ("06-server.log", Lang::Log),
            ("07-config.toml", Lang::Ini),
            ("08-events.jsonl", Lang::JsonLines),
            ("09-backup.service", Lang::Ini),
            ("10-sample.gitignore", Lang::Lines),
            ("11-table.csv", Lang::Csv),
        ] {
            let (path, text) = fixture(name);
            assert_eq!(Lang::from_path(&path), Some(lang), "{name}");
            for line in text.lines() {
                let mut at = 0;
                for t in lang.tokens(line) {
                    assert!(
                        t.start >= at && t.start < t.end && t.end <= line.len(),
                        "{name}: {line:?} {t:?}"
                    );
                    at = t.end;
                }
            }
        }
    }

    #[test]
    fn json_fixtures_fold_and_check() {
        let (_, text) = fixture("01-nested.json");
        let folds = json_folds(&text);
        let starts: Vec<usize> = folds.iter().map(|f| f.start).collect();
        // The object, tasks, build, dev, matrix and its multi-line inner
        // array; one-line arrays and the string with brackets fold nothing.
        assert_eq!(starts, [0, 8, 9, 13, 19, 21], "{folds:?}");
        assert_eq!(folds[0], Fold { start: 0, end: 26 });
        assert_eq!(json_error(&text), None);
        let (_, text) = fixture("02-comments.jsonc");
        assert_eq!(json_error(&text), None);
        assert_eq!(
            json_folds(&text)
                .iter()
                .map(|f| f.start)
                .collect::<Vec<_>>(),
            [1, 5]
        );
        let (_, text) = fixture("03-invalid.json");
        assert_eq!(json_error(&text), Some((3, 3)));
    }

    #[test]
    fn env_and_log_fixtures_colour_their_parts() {
        let (_, text) = fixture("05-sample.env");
        let line = text.lines().find(|l| l.starts_with("export")).unwrap();
        let k = kinds(Lang::Env, line);
        assert!(k.contains(&(
            "\"https://api.example.invalid # not a comment\"".into(),
            TokenKind::String
        )));
        assert!(
            !k.iter().any(|(_, t)| *t == TokenKind::Comment),
            "a # inside quotes is text"
        );
        let (_, text) = fixture("06-server.log");
        let levels: Vec<TokenKind> = text
            .lines()
            .filter_map(|l| {
                Lang::Log
                    .tokens(l)
                    .into_iter()
                    .find(|t| t.kind != TokenKind::Number)
                    .map(|t| t.kind)
            })
            .collect();
        use TokenKind::*;
        assert_eq!(levels, [Keyword, Comment, Type, Tag, Tag]);
    }

    #[test]
    fn languages_from_file_names() {
        let l = |p: &str| Lang::from_path(Path::new(p));
        assert_eq!(l("package.json"), Some(Lang::Json));
        assert_eq!(l("tsconfig.JSONC"), Some(Lang::Json));
        assert_eq!(l("setup.cfg"), Some(Lang::Ini));
        assert_eq!(l("php.ini"), Some(Lang::Ini));
        assert_eq!(l(".env"), Some(Lang::Env));
        assert_eq!(l("/x/.env.local"), Some(Lang::Env));
        assert_eq!(l("prod.env"), Some(Lang::Env));
        assert_eq!(l("server.log"), Some(Lang::Log));
        assert_eq!(l("notes.txt"), Some(Lang::Plain));
        assert_eq!(l("book.epub"), None);
        assert_eq!(l("README"), None);
        // JSON's relatives, and settings named only by a dot.
        for p in [
            "a.geojson",
            "site.webmanifest",
            "x.har",
            "k.code-workspace",
            ".babelrc",
            ".ESLINTRC",
        ] {
            assert_eq!(l(p), Some(Lang::Json), "{p}");
        }
        assert_eq!(l("events.jsonl"), Some(Lang::JsonLines));
        assert_eq!(l("events.NDJSON"), Some(Lang::JsonLines));
        // INI and the formats that share it.
        for p in [
            "Cargo.toml",
            "app.properties",
            ".editorconfig",
            ".gitconfig",
            ".gitmodules",
            "kitab.desktop",
            "nginx.service",
            "backup.timer",
            "a.socket",
            "home.mount",
            "driver.inf",
            "site.url",
            "tweak.reg",
        ] {
            assert_eq!(l(p), Some(Lang::Ini), "{p}");
        }
        // Lists with # comments, and plain text.
        for p in [".gitignore", ".dockerignore", "/etc/hosts", "/etc/fstab"] {
            assert_eq!(l(p), Some(Lang::Lines), "{p}");
        }
        assert_eq!(l("LICENSE"), Some(Lang::Plain));
        assert_eq!(l("data.csv"), Some(Lang::Csv));
        assert_eq!(l("data.tsv"), Some(Lang::Tsv));
        assert_eq!(l("movie.srt"), Some(Lang::Log));
        assert_eq!(l("talk.vtt"), Some(Lang::Log));
        // Every extension listed opens as something.
        for e in CODE_EXTENSIONS {
            assert!(l(&format!("x.{e}")).is_some(), "{e}");
        }
    }

    #[test]
    fn json_lines() {
        use TokenKind::*;
        assert_eq!(
            kinds(
                Lang::Json,
                r#"  "name": "kitab", "n": -1.5e3, "ok": true, "x": null,"#
            ),
            [
                (r#""name""#.into(), Function),
                (":".into(), Punctuation),
                (r#""kitab""#.into(), String),
                (",".into(), Punctuation),
                (r#""n""#.into(), Function),
                (":".into(), Punctuation),
                ("-1.5e3".into(), Number),
                (",".into(), Punctuation),
                (r#""ok""#.into(), Function),
                (":".into(), Punctuation),
                ("true".into(), Keyword),
                (",".into(), Punctuation),
                (r#""x""#.into(), Function),
                (":".into(), Punctuation),
                ("null".into(), Keyword),
                (",".into(), Punctuation),
            ]
        );
        // Escaped quotes stay inside the string; comments (JSONC).
        assert_eq!(
            kinds(Lang::Json, r#""a\"b" // note"#),
            [(r#""a\"b""#.into(), String), ("// note".into(), Comment)]
        );
        // Unclosed string, multibyte text: no panic, runs to the end.
        assert_eq!(kinds(Lang::Json, "\"বাংলা"), [("\"বাংলা".into(), String)]);
    }

    #[test]
    fn ini_env_and_log_lines() {
        use TokenKind::*;
        assert_eq!(kinds(Lang::Ini, "[server]"), [("[server]".into(), Tag)]);
        assert_eq!(kinds(Lang::Ini, "; off"), [("; off".into(), Comment)]);
        assert_eq!(
            kinds(Lang::Ini, "port = 8080"),
            [
                ("port".into(), Function),
                ("=".into(), Punctuation),
                ("8080".into(), Number)
            ]
        );
        assert_eq!(
            kinds(Lang::Env, "export API_URL=\"https://x # y\" # the API"),
            [
                ("export".into(), Keyword),
                ("API_URL".into(), Function),
                ("=".into(), Punctuation),
                ("\"https://x # y\"".into(), String),
                ("# the API".into(), Comment),
            ]
        );
        assert_eq!(
            kinds(Lang::Env, "DEBUG=true"),
            [
                ("DEBUG".into(), Function),
                ("=".into(), Punctuation),
                ("true".into(), Keyword)
            ]
        );
        let log = kinds(
            Lang::Log,
            "2026-12-01T10:00:00Z ERROR db: \"timeout\" after 30s",
        );
        assert_eq!(log[0], ("2026-12-01T10:00:00Z".into(), Number));
        assert_eq!(log[1], ("ERROR".into(), Tag));
        assert!(log.contains(&("\"timeout\"".into(), String)));
        // Level words inside other words don't count.
        assert!(kinds(Lang::Log, "INFORMATION ERRORS").is_empty());
        assert!(Lang::Plain.tokens("anything").is_empty());
        assert_eq!(
            kinds(Lang::Lines, "  # a comment"),
            [("# a comment".into(), Comment)]
        );
        assert!(kinds(Lang::Lines, "target/").is_empty());
        assert_eq!(
            kinds(Lang::Csv, r#"a.pdf, 1200,"text, plain""#),
            [
                (",".into(), Punctuation),
                ("1200".into(), Number),
                (",".into(), Punctuation),
                ("\"text, plain\"".into(), String),
            ]
        );
        assert_eq!(
            kinds(Lang::Tsv, "a,b\t3"),
            [("\t".into(), Punctuation), ("3".into(), Number)]
        );
        assert_eq!(kinds(Lang::JsonLines, r#"{"a":1}"#).len(), 5);
        // TOML and a .reg file colour as INI.
        assert_eq!(kinds(Lang::Ini, "[package]"), [("[package]".into(), Tag)]);
        assert_eq!(
            kinds(Lang::Ini, r#""Theme"="dark""#),
            [
                ("\"Theme\"".into(), Function),
                ("=".into(), Punctuation),
                ("\"dark\"".into(), String)
            ]
        );
    }

    #[test]
    fn tokens_stay_in_bounds_on_long_lines() {
        let line = format!("{{\"k\": \"{}\"}}", "ক".repeat(5000));
        for t in Lang::Json.tokens(&line) {
            assert!(
                t.end <= line.len()
                    && line.is_char_boundary(t.start)
                    && line.is_char_boundary(t.end)
            );
        }
    }

    #[test]
    fn json_fold_ranges() {
        let text = "{\n  \"a\": [1, 2],\n  \"b\": {\n    \"c\": [\n      1\n    ]\n  },\n  \"s\": \"{ not [ a fold\"\n}\n";
        assert_eq!(
            json_folds(text),
            [
                Fold { start: 0, end: 8 },
                Fold { start: 2, end: 6 },
                Fold { start: 3, end: 5 }
            ]
        );
        // Unbalanced or minified: no panic, nothing across one line.
        assert!(json_folds("{\"a\":[1,2]}").is_empty());
        assert!(json_folds("]]]}}{").is_empty());
        let _ = json_folds("[\n// ]\n/* ]\n */\n]");
        assert_eq!(
            json_folds("[\n// ]\n/* ]\n */\n]"),
            [Fold { start: 0, end: 4 }]
        );
    }

    #[test]
    fn json_checks_number_parts_without_converting_the_value() {
        assert_eq!(json_error(r#"{"price":1.2.3,"next":2}"#), Some((1, 13)));
        for bad in [
            "01", "-01", "-.1", "1.", "1.e3", "1-2", "1e", "1e+", "1e2e3",
        ] {
            assert!(json_error(bad).is_some(), "{bad}");
        }
        assert_eq!(json_error("[-0, 1.23e-4, 0E+12, 1e9999, /* ok */]"), None);
    }

    #[test]
    fn json_checks_escapes_in_both_names_and_values() {
        assert_eq!(json_error(r#"{"label":"test\q","next":2}"#), Some((1, 16)));
        assert_eq!(json_error("{\n\"é\\u01x0\":1}"), Some((2, 7)));
        for bad in [r#""\u123""#, r#""\x00""#, "\"a\tb\"", "\"a\\"] {
            assert!(json_error(bad).is_some(), "{bad:?}");
        }
        assert_eq!(
            json_error(r#"{"a\"b":"\\\/\b\f\n\r\t\u00E9\uD83D\uDE00",}"#),
            None
        );
    }

    #[test]
    fn json_validity_and_where_it_breaks() {
        assert_eq!(json_error("{\"a\": [1, 2.5, true, null, \"x\"]}"), None);
        assert_eq!(
            json_error("// c\n{\"a\": 1,}\n"),
            None,
            "JSONC comments and trailing commas"
        );
        assert_eq!(json_error("{\n  \"a\": 1\n  \"b\": 2\n}"), Some((3, 3)));
        assert_eq!(json_error("[1, 2"), Some((1, 6)));
        assert!(json_error("").is_some());
        let why = |t: &str| json_problem(t).map(|(_, _, w)| w);
        assert_eq!(
            why("{\n  \"a\": 1\n  \"b\": 2\n}"),
            Some("a comma is missing")
        );
        assert_eq!(why("{\"a\": 1, , \"b\": 2}"), Some("an extra comma"));
        assert_eq!(why("[1, , 2]"), Some("an extra comma"));
        assert_eq!(why("{\"a: 1}"), Some("a closing \" is missing"));
        assert_eq!(why("{a: 1}"), Some("a name needs double quotes"));
        assert_eq!(why("{'a': 1}"), Some("use double quotes, not single"));
        assert_eq!(why("{\"a\" 1}"), Some("a colon is missing after the name"));
        assert_eq!(why("{\"a\": yes}"), Some("text needs double quotes"));
        assert_eq!(why("[1, 2"), Some("a closing ] is missing"));
        assert_eq!(why("{\"a\": [1}"), Some("the brackets don\u{2019}t match"));
        assert_eq!(why("{} x"), Some("extra text after the end"));
        assert_eq!(why(""), Some("the file ends too soon"));
        let deep = "[".repeat(100_000);
        assert!(
            json_error(&deep).is_some(),
            "deep nesting fails, never overflows"
        );
    }
}
