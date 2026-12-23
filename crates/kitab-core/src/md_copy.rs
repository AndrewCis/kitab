// SPDX-License-Identifier: AGPL-3.0-or-later

//! Copy as Markdown (the page menu, with text selected): a page's text, with
//! what its fonts say, as Markdown. Lines much larger than the page's body
//! text become headings, lines that start with a bullet or a number become
//! list items, bold, italic and monospaced runs keep their marks, and lines
//! of one paragraph join up (a word broken by a hyphen at a line's end is
//! put back together). A PDF has no headings of its own, only sizes, so the
//! headings are a good guess, not a certainty.

use crate::TextChar;

/// How one character is set: its font size in points and the font's kind.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CharStyle {
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
}

/// The page's body text size: the size most of its characters have.
pub fn body_size(styles: &[CharStyle]) -> f32 {
    let mut counts: Vec<(i32, usize)> = Vec::new();
    for s in styles.iter().filter(|s| s.size > 0.0) {
        // In half points, so 10.02 and 9.98 count as one size.
        let key = (s.size * 2.0).round() as i32;
        match counts.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += 1,
            None => counts.push((key, 1)),
        }
    }
    counts
        .into_iter()
        .max_by_key(|&(k, n)| (n, -k))
        .map_or(0.0, |(k, _)| k as f32 / 2.0)
}

/// The heading level for a line `ratio` times the body size: 1 to 3, or 0
/// for body text.
fn heading_level(ratio: f32) -> usize {
    if ratio >= 1.6 {
        1
    } else if ratio >= 1.25 {
        2
    } else if ratio >= 1.12 {
        3
    } else {
        0
    }
}

/// Bold, italic and monospaced, as one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Marks {
    bold: bool,
    italic: bool,
    mono: bool,
}

struct Line {
    chars: Vec<(char, Marks)>,
    size: f32,
    top: f32,
    bottom: f32,
    left: f32,
}

impl Line {
    fn text(&self) -> String {
        self.chars.iter().map(|(c, _)| *c).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Heading(usize),
    Bullet,
    Numbered,
    Para,
}

const BULLETS: &[char] = &[
    '•', '◦', '▪', '●', '‣', '∙', '·', '–', '-', '*', '■', '□', '○',
];

/// The line's text past a bullet and its space, when it starts with one.
fn after_bullet(text: &str) -> Option<&str> {
    let t = text.trim_start();
    let mut it = t.chars();
    let first = it.next()?;
    let rest = it.as_str();
    (BULLETS.contains(&first) && rest.starts_with(char::is_whitespace)).then(|| rest.trim_start())
}

/// Whether the line is only a list marker: "•", "1." or "12)". Many PDFs
/// set a list's bullet apart from its text, as a line of its own.
fn lone_marker(text: &str) -> bool {
    let t = text.trim();
    let mut it = t.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => BULLETS.contains(&c),
        _ => {
            let digits = t.chars().take_while(char::is_ascii_digit).count();
            (1..=3).contains(&digits)
                && t.len() == digits + 1
                && t[digits..].starts_with(['.', ')'])
        }
    }
}

/// Whether the line starts with "1." or "12)" and a space.
fn numbered(text: &str) -> bool {
    let t = text.trim_start();
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    (1..=3).contains(&digits)
        && t[digits..].starts_with(['.', ')'])
        && t[digits + 1..].starts_with(char::is_whitespace)
}

/// `chars` (part of a page, in reading order) as Markdown. `styles` go with
/// `chars` one for one; without them (a scanned page's text, say) the text
/// keeps its paragraphs and lists but no headings or marks. `body` is the
/// page's body text size ([`body_size`]).
pub fn to_markdown(chars: &[TextChar], styles: &[CharStyle], body: f32) -> String {
    let styled = styles.len() == chars.len();
    let mut lines: Vec<Line> = Vec::new();
    let mut last_line = None;
    for (i, c) in chars.iter().enumerate() {
        let s = if styled {
            styles[i]
        } else {
            CharStyle::default()
        };
        let marks = Marks {
            bold: s.bold,
            italic: s.italic,
            mono: s.mono,
        };
        if last_line != Some(c.line) || lines.is_empty() {
            lines.push(Line {
                chars: Vec::new(),
                size: 0.0,
                top: f32::MAX,
                bottom: f32::MIN,
                left: f32::MAX,
            });
            last_line = Some(c.line);
        }
        let Some(line) = lines.last_mut() else {
            continue;
        };
        line.chars.push((c.ch, marks));
        if !c.ch.is_whitespace() {
            line.size = line.size.max(s.size);
            line.top = line.top.min(c.rect.y);
            line.bottom = line.bottom.max(c.rect.y + c.rect.h);
            line.left = line.left.min(c.rect.x);
        }
    }
    lines.retain(|l| l.chars.iter().any(|(c, _)| !c.is_whitespace()));
    // A bullet on a line of its own goes back in front of the text level
    // with it (after or before it in reading order).
    let level = |a: &Line, b: &Line| a.top < b.bottom && b.top < a.bottom;
    let mut i = 0;
    while i < lines.len() {
        if lone_marker(&lines[i].text()) {
            let item = if i + 1 < lines.len() && level(&lines[i], &lines[i + 1]) {
                Some(i + 1)
            } else if i > 0 && level(&lines[i - 1], &lines[i]) {
                Some(i - 1)
            } else {
                None
            };
            if let Some(item) = item {
                let marker = lines.remove(i);
                let item = if item > i { item - 1 } else { item };
                let line = &mut lines[item];
                let mut chars: Vec<(char, Marks)> = marker
                    .chars
                    .into_iter()
                    .filter(|(c, _)| !c.is_whitespace())
                    .collect();
                chars.push((' ', Marks::default()));
                chars.extend(line.chars.drain(..).skip_while(|(c, _)| c.is_whitespace()));
                line.chars = chars;
                line.top = line.top.min(marker.top);
                line.bottom = line.bottom.max(marker.bottom);
                line.left = line.left.min(marker.left);
                continue;
            }
        }
        i += 1;
    }

    let kind_of = |l: &Line| {
        let text = l.text();
        // A big icon or page number on its own isn't a heading: it takes words.
        let wordy = text.chars().filter(|c| c.is_alphanumeric()).count() >= 2;
        let level = if styled && body > 0.0 && wordy && text.chars().count() < 200 {
            heading_level(l.size / body)
        } else {
            0
        };
        if level > 0 {
            Kind::Heading(level)
        } else if after_bullet(&text).is_some() {
            Kind::Bullet
        } else if numbered(&text) {
            Kind::Numbered
        } else {
            Kind::Para
        }
    };

    // Lines into blocks: a heading, a list item (with the lines under it),
    // or a paragraph.
    let mut blocks: Vec<(Kind, Vec<&Line>)> = Vec::new();
    let mut prev: Option<&Line> = None;
    for line in &lines {
        let kind = kind_of(line);
        let gap = prev.is_some_and(|p| {
            let height = (p.bottom - p.top).max(1.0);
            line.top - p.bottom > 0.7 * height
        });
        let joins = match (blocks.last(), kind) {
            (Some((Kind::Heading(a), _)), Kind::Heading(b)) => a == &b && !gap,
            (Some((Kind::Heading(_), _)), _) => false,
            // A list item's next line sits in from its bullet; a line back
            // at the bullet's edge starts a paragraph after the list.
            (Some((Kind::Bullet | Kind::Numbered, ls)), Kind::Para) => {
                !gap && ls.first().is_some_and(|f| line.left > f.left + 1.0)
            }
            (Some((Kind::Para, _)), Kind::Para) => !gap,
            _ => false,
        };
        match blocks.last_mut() {
            Some((_, ls)) if joins => ls.push(line),
            _ => blocks.push((kind, vec![line])),
        }
        prev = Some(line);
    }

    let mut out = String::new();
    let mut last_kind: Option<Kind> = None;
    for (kind, ls) in &blocks {
        let joined = join_lines(ls);
        let text = match kind {
            Kind::Heading(level) => {
                let plain: String = joined.iter().map(|(c, _)| *c).collect();
                format!("{} {}", "#".repeat(*level), plain.trim())
            }
            Kind::Bullet => {
                let md = inline(&joined);
                let md = md.trim_start();
                // The bullet itself may sit inside a mark ("**• Item**").
                let rest = after_bullet(md)
                    .map(str::to_string)
                    .unwrap_or_else(|| md.to_string());
                format!("- {rest}")
            }
            Kind::Numbered | Kind::Para => {
                let md = inline(&joined);
                let md = md.trim().to_string();
                if *kind == Kind::Para && md.starts_with('#') {
                    format!("\\{md}")
                } else {
                    md
                }
            }
        };
        if !out.is_empty() {
            let list = |k: Option<Kind>| matches!(k, Some(Kind::Bullet | Kind::Numbered));
            out.push_str(if list(last_kind) && list(Some(*kind)) {
                "\n"
            } else {
                "\n\n"
            });
        }
        out.push_str(&text);
        last_kind = Some(*kind);
    }
    out
}

/// A block's lines as one run of text: a space between lines, or nothing
/// where a word was broken by a hyphen at a line's end.
fn join_lines(lines: &[&Line]) -> Vec<(char, Marks)> {
    let mut out: Vec<(char, Marks)> = Vec::new();
    for line in lines {
        let mut chars = line.chars.clone();
        while chars.last().is_some_and(|(c, _)| c.is_whitespace()) {
            chars.pop();
        }
        let start = chars
            .iter()
            .position(|(c, _)| !c.is_whitespace())
            .unwrap_or(0);
        let chars = &chars[start..];
        if out.last().is_some_and(|(c, _)| *c == crate::SOFT_HYPHEN) {
            // The word it broke goes on.
            out.pop();
        } else if !out.is_empty() {
            let broken = out.len() >= 2
                && out[out.len() - 1].0 == '-'
                && out[out.len() - 2].0.is_alphabetic()
                && chars.first().is_some_and(|(c, _)| c.is_lowercase());
            if broken {
                out.pop();
            } else {
                let marks = out.last().map(|(_, m)| *m).unwrap_or_default();
                out.push((' ', marks));
            }
        }
        out.extend_from_slice(chars);
    }
    out.retain(|(c, _)| *c != crate::SOFT_HYPHEN);
    out
}

/// Text with its bold, italic and code marks. Spaces take the marks of the
/// words either side when those agree, so "**two words**" stays one run;
/// spaces at a run's ends go outside its marks.
fn inline(chars: &[(char, Marks)]) -> String {
    let n = chars.len();
    let mut marks: Vec<Marks> = chars.iter().map(|(_, m)| *m).collect();
    for i in 0..n {
        if chars[i].0.is_whitespace() {
            let before = chars[..i].iter().rev().find(|(c, _)| !c.is_whitespace());
            let after = chars[i + 1..].iter().find(|(c, _)| !c.is_whitespace());
            marks[i] = match (before, after) {
                (Some((_, a)), Some((_, b))) if a == b => *a,
                _ => Marks::default(),
            };
        }
    }
    let mut out = String::new();
    let mut i = 0;
    while i < n {
        let m = marks[i];
        let mut j = i;
        while j < n && marks[j] == m {
            j += 1;
        }
        let run: String = chars[i..j].iter().map(|(c, _)| *c).collect();
        let (open, close) = if m.mono {
            ("`", "`")
        } else {
            match (m.bold, m.italic) {
                (true, true) => ("***", "***"),
                (true, false) => ("**", "**"),
                (false, true) => ("*", "*"),
                (false, false) => ("", ""),
            }
        };
        let core = run.trim();
        if open.is_empty() || core.is_empty() {
            out.push_str(&run);
        } else {
            let lead = &run[..run.len() - run.trim_start().len()];
            let trail = &run[run.trim_end().len()..];
            out.push_str(lead);
            out.push_str(open);
            out.push_str(core);
            out.push_str(close);
            out.push_str(trail);
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RectPt;

    /// A page from (text, size, bold, italic, mono, top) lines, 12 pt apart
    /// unless `top` says otherwise.
    fn page(lines: &[(&str, f32, bool, bool, bool, f32)]) -> (Vec<TextChar>, Vec<CharStyle>) {
        let (mut chars, mut styles) = (Vec::new(), Vec::new());
        for (n, (text, size, bold, italic, mono, top)) in lines.iter().enumerate() {
            for (i, ch) in text.chars().enumerate() {
                chars.push(TextChar {
                    ch,
                    rect: RectPt {
                        x: 50.0 + i as f32 * 6.0,
                        y: *top,
                        w: 6.0,
                        h: *size,
                    },
                    line: n as u32,
                });
                styles.push(CharStyle {
                    size: *size,
                    bold: *bold,
                    italic: *italic,
                    mono: *mono,
                });
            }
        }
        (chars, styles)
    }

    #[test]
    fn the_body_size_is_the_commonest() {
        let (_, styles) = page(&[
            ("Title", 24.0, true, false, false, 0.0),
            ("Some body text here", 10.0, false, false, false, 40.0),
        ]);
        assert_eq!(body_size(&styles), 10.0);
        assert_eq!(body_size(&[]), 0.0);
    }

    /// GitHub #173: a word broken at a soft hyphen is copied whole.
    #[test]
    fn a_soft_hyphen_is_not_copied() {
        let (chars, styles) = page(&[
            ("Airport co\u{ad}", 10.0, false, false, false, 0.0),
            ("operation.", 10.0, false, false, false, 12.0),
        ]);
        let md = to_markdown(&chars, &styles, 10.0);
        assert_eq!(md.trim(), "Airport cooperation.");
    }

    #[test]
    fn headings_paragraphs_and_lists() {
        let (chars, styles) = page(&[
            ("Getting started", 20.0, true, false, false, 0.0),
            (
                "Install the tool and run it. It reads",
                10.0,
                false,
                false,
                false,
                30.0,
            ),
            ("every file in the folder.", 10.0, false, false, false, 42.0),
            ("Options", 13.5, true, false, false, 70.0),
            ("• Fast mode", 10.0, false, false, false, 95.0),
            ("• Safe mode", 10.0, false, false, false, 107.0),
            ("1. First step", 10.0, false, false, false, 135.0),
        ]);
        let md = to_markdown(&chars, &styles, body_size(&styles));
        assert_eq!(
            md,
            "# Getting started\n\nInstall the tool and run it. It reads every file in the folder.\n\n## Options\n\n- Fast mode\n- Safe mode\n1. First step"
        );
    }

    #[test]
    fn marks_wrap_their_words_and_hyphens_rejoin() {
        let mut chars = Vec::new();
        let mut styles = Vec::new();
        // "Use the bold word and code() here, a hyphen-" / "ated word."
        let runs: &[(&str, Marks)] = &[
            ("Use the ", Marks::default()),
            (
                "bold word",
                Marks {
                    bold: true,
                    ..Marks::default()
                },
            ),
            (" and ", Marks::default()),
            (
                "code()",
                Marks {
                    mono: true,
                    ..Marks::default()
                },
            ),
            (" with ", Marks::default()),
            (
                "emphasis ",
                Marks {
                    italic: true,
                    ..Marks::default()
                },
            ),
            ("in a hyphen-", Marks::default()),
        ];
        let mut x = 0.0;
        for (text, m) in runs {
            for ch in text.chars() {
                chars.push(TextChar {
                    ch,
                    rect: RectPt {
                        x,
                        y: 0.0,
                        w: 5.0,
                        h: 10.0,
                    },
                    line: 0,
                });
                styles.push(CharStyle {
                    size: 10.0,
                    bold: m.bold,
                    italic: m.italic,
                    mono: m.mono,
                });
                x += 5.0;
            }
        }
        for (i, ch) in "ated word.".chars().enumerate() {
            chars.push(TextChar {
                ch,
                rect: RectPt {
                    x: i as f32 * 5.0,
                    y: 12.0,
                    w: 5.0,
                    h: 10.0,
                },
                line: 1,
            });
            styles.push(CharStyle {
                size: 10.0,
                ..CharStyle::default()
            });
        }
        assert_eq!(
            to_markdown(&chars, &styles, 10.0),
            "Use the **bold word** and `code()` with *emphasis* in a hyphenated word."
        );
    }

    #[test]
    fn without_styles_the_text_keeps_its_paragraphs() {
        let (chars, _) = page(&[
            ("First paragraph", 10.0, false, false, false, 0.0),
            ("Second paragraph", 10.0, false, false, false, 40.0),
            ("- a dash item", 10.0, false, false, false, 60.0),
        ]);
        assert_eq!(
            to_markdown(&chars, &[], 0.0),
            "First paragraph\n\nSecond paragraph\n\n- a dash item"
        );
    }

    #[test]
    fn a_bullet_set_apart_from_its_text_rejoins_it() {
        // Each "•" and "2." is a line of its own, level with its item.
        let (mut chars, styles) = page(&[
            ("•", 10.0, false, false, false, 0.0),
            ("The chimney", 10.0, false, false, false, 0.0),
            ("•", 10.0, false, false, false, 14.0),
            ("The globe", 10.0, false, false, false, 14.0),
            ("2.", 10.0, false, false, false, 28.0),
            ("Light it", 10.0, false, false, false, 28.0),
        ]);
        for c in chars.iter_mut().filter(|c| c.line % 2 == 1) {
            c.rect.x += 30.0;
        }
        assert_eq!(
            to_markdown(&chars, &styles, 10.0),
            "- The chimney\n- The globe\n2. Light it"
        );
    }

    #[test]
    fn a_list_item_runs_on_until_a_line_comes_back_to_the_margin() {
        let (mut chars, styles) = page(&[
            ("• A long item that", 10.0, false, false, false, 0.0),
            ("wraps to a second line", 10.0, false, false, false, 12.0),
            ("Then a paragraph.", 10.0, false, false, false, 24.0),
        ]);
        for c in chars.iter_mut().filter(|c| c.line == 1) {
            c.rect.x += 12.0;
        }
        assert_eq!(
            to_markdown(&chars, &styles, 10.0),
            "- A long item that wraps to a second line\n\nThen a paragraph."
        );
    }

    #[test]
    fn a_paragraph_starting_with_a_hash_is_not_a_heading() {
        let (chars, styles) = page(&[("#1 in sales", 10.0, false, false, false, 0.0)]);
        assert_eq!(to_markdown(&chars, &styles, 10.0), "\\#1 in sales");
    }
}
