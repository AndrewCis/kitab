// SPDX-License-Identifier: AGPL-3.0-or-later

//! MDX: Markdown with JSX. Kitab runs no code, so before the Markdown parser
//! sees the text, the parts only a JavaScript build can use are taken out
//! or shown plainly:
//!
//! - `import` and `export` statements (one line or several) go;
//! - `{/* comments */}` go;
//! - a component's tags (`<Callout type="tip">` … `</Callout>`) go and the
//!   Markdown inside them stays;
//! - a component with no inside (`<Chart data={x} />`) shows as its name in
//!   code, so the reader sees something was there.
//!
//! Lowercase HTML is left to the Markdown sanitiser (its allow-list). Every
//! line keeps its place (removed lines become blank), so the editor's lines
//! and the preview's blocks still match. Code fences are left alone.

/// MDX as plain Markdown, line for line.
pub fn to_markdown(source: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    // Inside a statement or comment that runs over several lines.
    let mut statement = false;
    let mut braces: i32 = 0;
    // A template literal or comment the statement's line left open.
    let mut inside: Option<char> = None;
    let mut comment = false;
    for line in source.split('\n') {
        let trimmed = line.trim_start();
        // Code fences pass through untouched.
        if let Some(c @ ('`' | '~')) = trimmed.chars().next() {
            let n = trimmed.chars().take_while(|x| *x == c).count();
            if n >= 3 && !statement && !comment {
                match fence {
                    None => fence = Some((c, n)),
                    Some((fc, fnum)) if fc == c && n >= fnum => fence = None,
                    _ => {}
                }
                out.push(line.to_string());
                continue;
            }
        }
        if fence.is_some() {
            out.push(line.to_string());
            continue;
        }
        if comment {
            if let Some(end) = line.find("*/}") {
                comment = false;
                out.push(line[end + 3..].to_string());
            } else {
                out.push(String::new());
            }
            continue;
        }
        if statement {
            braces += brace_balance(line, &mut inside);
            if braces <= 0 && inside.is_none() && ends_statement(line) {
                statement = false;
            }
            out.push(String::new());
            continue;
        }
        let starts = |w: &str| {
            trimmed
                .strip_prefix(w)
                .is_some_and(|r| r.starts_with([' ', '{', '*']))
        };
        if line == trimmed && (starts("import") || starts("export")) {
            inside = None;
            braces = brace_balance(line, &mut inside);
            statement = !(braces <= 0 && inside.is_none() && ends_statement(line));
            out.push(String::new());
            continue;
        }
        let (text, open) = strip_comments(line);
        comment = open;
        out.push(components(&text));
    }
    out.join("\n")
}

/// Brackets a statement's line opens less those it closes, strings and
/// comments skipped. `inside` carries a template literal (`` ` ``) or block
/// comment (`*`) over to the next line.
fn brace_balance(line: &str, inside: &mut Option<char>) -> i32 {
    let mut depth = 0;
    let mut chars = line.char_indices().peekable();
    let mut last = ' ';
    while let Some((i, c)) = chars.next() {
        match (*inside, c) {
            (Some('`'), '\\') => {
                chars.next();
            }
            (Some('`'), '`') => *inside = None,
            (Some('*'), '/') if last == '*' => *inside = None,
            (Some(_), _) => {}
            (None, '`') => *inside = Some('`'),
            (None, '/') if chars.next_if(|&(_, n)| n == '*').is_some() => {
                *inside = Some('*');
                last = ' ';
                continue;
            }
            // A comment to the line's end (not the `//` of an address).
            (None, '/') if last != ':' && chars.peek().is_some_and(|&(_, n)| n == '/') => break,
            // A quote that doesn't close on its line is an apostrophe in text.
            (None, '"' | '\'') => {
                if let Some(end) = closing_quote(&line[i + 1..], c) {
                    while chars.next_if(|&(j, _)| j <= i + 1 + end).is_some() {}
                }
            }
            (None, '{' | '(' | '[') => depth += 1,
            (None, '}' | ')' | ']') => depth -= 1,
            _ => {}
        }
        last = c;
    }
    depth
}

/// Where the string `s` is the inside of ends.
fn closing_quote(s: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    s.char_indices()
        .find(|&(_, c)| {
            let end = c == quote && !escaped;
            escaped = c == '\\' && !escaped;
            end
        })
        .map(|(i, _)| i)
}

/// Whether a statement's last line: it ends with `;`, names its module
/// (`from '…'`), or closes what it opened.
fn ends_statement(line: &str) -> bool {
    let t = line.trim_end();
    t.ends_with(';')
        || t.contains(" from ")
        || t.ends_with('}')
        || t.ends_with(')')
        || t.ends_with(']')
        || t.ends_with('\'')
        || t.ends_with('"')
        || !t.ends_with([',', '{', '(', '[', '=', '>'])
}

/// `{/* … */}` taken out of a line, except inside inline code; `true` when
/// one opens and doesn't close.
fn strip_comments(line: &str) -> (String, bool) {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(['{', '`']) {
        let here = &rest[at..];
        let ticks = here.len() - here.trim_start_matches('`').len();
        let keep = if ticks > 0 && !rest[..at].ends_with('\\') {
            // The whole code span, or just the backticks if it never closes.
            at + ticks + closing_run(&here[ticks..], ticks).unwrap_or(0)
        } else if here.starts_with("{/*") {
            out.push_str(&rest[..at]);
            match here.find("*/}") {
                Some(end) => rest = &here[end + 3..],
                None => return (out, true),
            }
            continue;
        } else {
            at + ticks.max(1)
        };
        out.push_str(&rest[..keep]);
        rest = &rest[keep..];
    }
    out.push_str(rest);
    (out, false)
}

/// The end of the next run of exactly `n` backticks in `s`.
fn closing_run(s: &str, n: usize) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = s[from..].find('`') {
        let start = from + at;
        let len = s[start..].len() - s[start..].trim_start_matches('`').len();
        from = start + len;
        if len == n {
            return Some(from);
        }
    }
    None
}

/// Component tags (a capital first letter, or a dotted name) taken out of a
/// line, their insides kept; a self-closing one shows as its name in code.
fn components(line: &str) -> String {
    if !line.contains('<') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    // Not inside inline code.
    let mut ticks = 0;
    while let Some(at) = rest.find(['<', '`']) {
        out.push_str(&rest[..at]);
        let here = &rest[at..];
        if let Some(after) = here.strip_prefix('`') {
            ticks += 1;
            out.push('`');
            rest = after;
            continue;
        }
        if ticks % 2 == 1 {
            out.push('<');
            rest = &here[1..];
            continue;
        }
        match component_tag(here) {
            Some((len, name, closing, self_closing)) => {
                if self_closing {
                    out.push('`');
                    out.push('<');
                    out.push_str(name);
                    out.push_str(" />`");
                }
                let _ = closing;
                rest = &here[len..];
            }
            None => {
                out.push('<');
                rest = &here[1..];
            }
        }
    }
    out.push_str(rest);
    // A line that held only tags is blank (not a stray space).
    if out.trim().is_empty() {
        String::new()
    } else {
        out
    }
}

/// A component tag at the start of `s`: its length, name, and whether it
/// closes (`</X>`) or closes itself (`<X />`). Attributes may hold `>` in
/// quotes or braces.
fn component_tag(s: &str) -> Option<(usize, &str, bool, bool)> {
    let body = s.strip_prefix('<')?;
    let (closing, body) = match body.strip_prefix('/') {
        Some(b) => (true, b),
        None => (false, body),
    };
    let first = body.chars().next()?;
    let name_len = body
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-')))
        .unwrap_or(body.len());
    let name = &body[..name_len];
    // A fragment (`<>` / `</>`) or a component; lowercase tags are HTML.
    let fragment = name.is_empty() && body.starts_with('>');
    if !fragment && !(first.is_ascii_uppercase() || name.contains('.')) {
        return None;
    }
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let offset = s.len() - body.len() + name_len;
    for (i, c) in s[offset..].char_indices() {
        // A tag this long is text (and an unclosed `<A` costs no more).
        if i > 2048 {
            return None;
        }
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => depth -= 1,
            (None, '>') if depth <= 0 => {
                let end = offset + i + 1;
                let self_closing = s[..end - 1].trim_end().ends_with('/');
                return Some((end, name, closing, self_closing && !closing));
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_and_comments_go_lines_stay() {
        let src = "import { Tabs, Tab } from '@site/tabs';\nimport Chart from './chart'\nexport const meta = {\n  title: 'Hi',\n};\n\n# Title {/* note */}\n\n{/* a\nlong comment */}\nText";
        let out = to_markdown(src);
        assert_eq!(out.lines().count(), src.lines().count(), "{out}");
        assert!(!out.contains("import") && !out.contains("export") && !out.contains("meta"));
        assert!(out.contains("# Title "));
        assert!(!out.contains("note") && !out.contains("long comment"));
        assert!(out.ends_with("Text"));
    }

    #[test]
    fn brackets_in_strings_do_not_hide_what_follows() {
        for statement in [
            "export const open = '{';",
            "export const a = {\n  b: \"}(\", // ) {\n  /* [ */\n};",
            "export const t = `\n{ ${x}\n`;",
            "export default () => (\n  <p>Don't stop</p>\n)",
            "export const u = {\n  at: <a>http://x</a> }",
        ] {
            let out = to_markdown(&format!("{statement}\n\n# Kept"));
            assert_eq!(out.trim(), "# Kept", "{statement}");
            assert_eq!(out.lines().count(), statement.lines().count() + 2);
        }
    }

    #[test]
    fn a_comment_opener_in_inline_code_is_text() {
        for line in ["Type `{/*` to start.", "``a ` {/* b */}`` c"] {
            assert_eq!(
                to_markdown(&format!("{line}\nnext")),
                format!("{line}\nnext")
            );
        }
        assert_eq!(to_markdown("a {/* b */} `c` {d}"), "a  `c` {d}");
        // A lone backtick hides nothing.
        assert_eq!(to_markdown("` {/* gone */}x"), "` x");
    }

    #[test]
    fn components_keep_their_markdown() {
        let out =
            to_markdown("<Callout type=\"tip\" icon={<Star />}>\n\n**Bold** inside.\n\n</Callout>");
        assert_eq!(out, "\n\n**Bold** inside.\n\n");
        assert_eq!(
            to_markdown("A <Badge color=\"red\">new</Badge> thing"),
            "A new thing"
        );
        assert_eq!(to_markdown("<Chart data={[1, 2]} />"), "`<Chart />`");
        assert_eq!(to_markdown("<Docs.Note>x</Docs.Note>"), "x");
        assert_eq!(to_markdown("<>frag</>"), "frag");
    }

    #[test]
    fn html_code_and_comparisons_are_left_alone() {
        assert_eq!(
            to_markdown("<details><summary>S</summary>"),
            "<details><summary>S</summary>"
        );
        assert_eq!(to_markdown("Use `<Tabs>` here"), "Use `<Tabs>` here");
        assert_eq!(to_markdown("a < B and C > d"), "a < B and C > d");
        let fenced = "```jsx\nimport X from 'x'\n<Tabs />\n```";
        assert_eq!(to_markdown(fenced), fenced);
        // An export in prose (not at the line start) is text.
        assert_eq!(to_markdown("We export data."), "We export data.");
    }

    #[test]
    fn hostile_input_ends() {
        let long = "<A ".repeat(10_000);
        let _ = to_markdown(&long);
        let _ = to_markdown("import {\n");
        let _ = to_markdown("{/* never closed");
    }
}
