// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a text or data file's right-click menu does to its text: JSON laid
//! out or squeezed, the path to a JSON value, a CSV as a Markdown table, the
//! next error in a log, lines commented, a .env's names, a subtitle's words.
//! Plain text in, plain text out, so each is tested on its own.

/// JSON laid out with two spaces (`pretty`), or on one line. Keys keep
/// their order and numbers their spelling: only the space between tokens
/// changes. The text must be valid JSON (the editor checks first).
pub fn json_layout(text: &str, pretty: bool) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push('"');
                let mut escaped = false;
                for s in chars.by_ref() {
                    out.push(s);
                    if escaped {
                        escaped = false;
                    } else if s == '\\' {
                        escaped = true;
                    } else if s == '"' {
                        break;
                    }
                }
            }
            '{' | '[' => {
                out.push(c);
                // An empty object or array stays `{}` / `[]`.
                while chars.peek().is_some_and(|n| n.is_whitespace()) {
                    chars.next();
                }
                if matches!(chars.peek(), Some('}' | ']')) {
                    out.push(chars.next().unwrap_or(' '));
                    continue;
                }
                depth += 1;
                if pretty {
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                if pretty {
                    newline(&mut out, depth);
                }
                out.push(c);
            }
            ',' => {
                out.push(',');
                if pretty {
                    newline(&mut out, depth);
                }
            }
            ':' => out.push_str(if pretty { ": " } else { ":" }),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    if pretty {
        out.push('\n');
    }
    out
}

/// The path to the JSON value at byte `at`, as code would write it:
/// `scripts.build`, `items[2].name`, `["odd key"]`. None outside any value.
pub fn json_path_at(text: &str, at: usize) -> Option<String> {
    enum Frame {
        Object { key: Option<String>, want_key: bool },
        Array { index: usize },
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut iter = text.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if i >= at {
            break;
        }
        match c {
            '"' => {
                let start = i + 1;
                let mut end = text.len();
                let mut escaped = false;
                for (j, s) in iter.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if s == '\\' {
                        escaped = true;
                    } else if s == '"' {
                        end = j;
                        break;
                    }
                }
                if let Some(Frame::Object { key, want_key }) = stack.last_mut()
                    && *want_key
                {
                    *key = Some(text[start..end].to_string());
                    *want_key = false;
                }
            }
            '{' => stack.push(Frame::Object {
                key: None,
                want_key: true,
            }),
            '[' => stack.push(Frame::Array { index: 0 }),
            '}' | ']' => {
                stack.pop();
            }
            ',' => match stack.last_mut() {
                Some(Frame::Object { key, want_key }) => {
                    *key = None;
                    *want_key = true;
                }
                Some(Frame::Array { index }) => *index += 1,
                None => {}
            },
            _ => {}
        }
    }
    let mut path = String::new();
    for f in &stack {
        match f {
            Frame::Object { key: Some(k), .. } => {
                let plain = !k.is_empty()
                    && !k.starts_with(|c: char| c.is_ascii_digit())
                    && k.chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
                if plain {
                    if !path.is_empty() {
                        path.push('.');
                    }
                    path.push_str(k);
                } else {
                    path.push_str(&format!("[{k:?}]"));
                }
            }
            Frame::Object { key: None, .. } => break,
            Frame::Array { index } => path.push_str(&format!("[{index}]")),
        }
    }
    (!path.is_empty()).then_some(path)
}

/// One row of a comma- (or tab-) separated file: quoted fields may hold the
/// separator, and `""` is a quote.
fn split_row(line: &str, sep: char) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => cells.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    cells.push(cell);
    cells
}

/// A CSV or TSV as a Markdown table, its first row the header. Pipes in a
/// cell are escaped; short rows are filled out.
pub fn table_markdown(text: &str, sep: char) -> String {
    let rows: Vec<Vec<String>> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| split_row(l, sep))
        .collect();
    let Some(width) = rows.iter().map(Vec::len).max() else {
        return String::new();
    };
    let line = |row: &[String]| {
        let mut s = String::from("|");
        for i in 0..width {
            let cell = row.get(i).map_or("", |c| c.trim());
            s.push(' ');
            s.push_str(&cell.replace('|', "\\|"));
            s.push_str(" |");
        }
        s
    };
    let mut out = vec![line(&rows[0])];
    out.push(format!("|{}", " --- |".repeat(width)));
    out.extend(rows[1..].iter().map(|r| line(r)));
    out.join("\n") + "\n"
}

/// Whether a log line says something went wrong: ERROR, FATAL, CRITICAL,
/// PANIC or an exception (and, with `warnings`, WARN or WARNING), as a word.
pub fn is_problem(line: &str, warnings: bool) -> bool {
    line.split(|c: char| !c.is_ascii_alphabetic())
        .any(|w| match w.to_ascii_uppercase().as_str() {
            "ERROR" | "ERR" | "FATAL" | "CRITICAL" | "CRIT" | "PANIC" | "EXCEPTION" => true,
            "WARN" | "WARNING" => warnings,
            _ => false,
        })
}

/// The next line after `from` that `is_problem`, wrapping round to the top.
pub fn next_problem(lines: &[&str], from: usize, warnings: bool) -> Option<usize> {
    let n = lines.len();
    (1..=n)
        .map(|step| (from + step) % n.max(1))
        .find(|&i| lines.get(i).is_some_and(|l| is_problem(l, warnings)))
}

/// The lines given, commented with `mark` (`#` or `;`), or uncommented when
/// every line that has text already is. Blank lines stay as they are.
pub fn toggle_comment(lines: &[&str], mark: &str) -> Vec<String> {
    let commented = |l: &str| l.trim_start().starts_with(mark);
    let all = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| commented(l));
    lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() {
                l.to_string()
            } else if all {
                let indent = l.len() - l.trim_start().len();
                let rest = &l[indent + mark.len()..];
                format!("{}{}", &l[..indent], rest.strip_prefix(' ').unwrap_or(rest))
            } else {
                let indent = l.len() - l.trim_start().len();
                format!("{}{mark} {}", &l[..indent], &l[indent..])
            }
        })
        .collect()
}

/// A .env file with its values taken out (`KEY=`), comments and blank lines
/// kept: safe to share as an example.
pub fn env_keys(text: &str) -> String {
    text.lines()
        .map(|l| {
            let t = l.trim_start();
            if t.is_empty() || t.starts_with('#') {
                return l.to_string();
            }
            match l.split_once('=') {
                Some((key, _)) => format!("{}=", key.trim_end()),
                None => l.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// What an SRT or VTT file says, without its numbers, timings, header and
/// notes: one paragraph per cue.
pub fn subtitle_text(text: &str) -> String {
    let mut cues: Vec<String> = Vec::new();
    let text = text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines: Vec<_> = text.lines().map(str::trim).collect();
    for (index, block) in lines.split(|l| l.is_empty()).enumerate() {
        let Some(&first) = block.first() else {
            continue;
        };
        let keyword = first.split_ascii_whitespace().next();
        if keyword == Some("NOTE") || (index == 0 && keyword == Some("WEBVTT")) {
            continue;
        }

        // A cue may have one identifier. Only strip it when followed by timing.
        let timing = block.iter().take(2).position(|l| {
            l.split_once("-->")
                .is_some_and(|(start, end)| start.contains(':') && end.contains(':'))
        });
        let words = match timing {
            Some(i) => &block[i + 1..],
            None if matches!(first, "STYLE" | "REGION") => continue,
            // A subtitle being edited may not have a timing line yet.
            None if block.len() > 1 && first.bytes().all(|b| b.is_ascii_digit()) => &block[1..],
            None => block,
        };
        if !words.is_empty() {
            cues.push(words.join(" "));
        }
    }
    cues.join("\n\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_laid_out_and_squeezed_keeping_its_order() {
        let text = r#"{"b":1,"a":[1, 2,{"x":"a, b: {c}"}],"e":{},"f":[ ],"n":1.50}"#;
        let pretty = json_layout(text, true);
        assert_eq!(
            pretty,
            "{\n  \"b\": 1,\n  \"a\": [\n    1,\n    2,\n    {\n      \"x\": \"a, b: {c}\"\n    }\n  ],\n  \"e\": {},\n  \"f\": [],\n  \"n\": 1.50\n}\n"
        );
        assert_eq!(
            json_layout(&pretty, false),
            r#"{"b":1,"a":[1,2,{"x":"a, b: {c}"}],"e":{},"f":[],"n":1.50}"#
        );
        assert_eq!(
            json_layout(r#"{"q":"say \"hi\""}"#, false),
            r#"{"q":"say \"hi\""}"#
        );
    }

    #[test]
    fn the_path_to_the_value_under_the_cursor() {
        let text = r#"{"scripts": {"build": "cargo build"}, "items": [{"name": "a"}, {"name": "b"}], "odd key": 1}"#;
        let at = |s: &str| text.find(s).expect("in the text");
        assert_eq!(
            json_path_at(text, at("cargo")).as_deref(),
            Some("scripts.build")
        );
        assert_eq!(
            json_path_at(text, at("\"b\"")).as_deref(),
            Some("items[1].name")
        );
        assert_eq!(
            json_path_at(text, at("1}")).as_deref(),
            Some("[\"odd key\"]")
        );
        assert_eq!(json_path_at(text, 0), None);
    }

    #[test]
    fn a_csv_becomes_a_markdown_table() {
        let csv = "name,note\n\"Smith, J\",\"says \"\"hi\"\"\"\nLee\na|b,x\n";
        assert_eq!(
            table_markdown(csv, ','),
            "| name | note |\n| --- | --- |\n| Smith, J | says \"hi\" |\n| Lee |  |\n| a\\|b | x |\n"
        );
        assert_eq!(
            table_markdown("a\tb\n1\t2", '\t'),
            "| a | b |\n| --- | --- |\n| 1 | 2 |\n"
        );
        assert_eq!(table_markdown("", ','), "");
    }

    #[test]
    fn finds_the_next_problem_in_a_log_wrapping_round() {
        let log = [
            "10:00 INFO start",
            "10:01 WARN disk low",
            "10:02 ERROR failed",
            "10:03 errors=0 ok",
            "[error] again",
        ];
        assert_eq!(next_problem(&log, 0, false), Some(2));
        assert_eq!(next_problem(&log, 0, true), Some(1));
        assert_eq!(next_problem(&log, 2, false), Some(4), "not 'errors=0'");
        assert_eq!(next_problem(&log, 4, false), Some(2), "wraps round");
        assert_eq!(next_problem(&["ok"], 0, true), None);
    }

    #[test]
    fn comments_lines_or_takes_the_comment_off() {
        let on = toggle_comment(&["a = 1", "", "  b = 2"], "#");
        assert_eq!(on, ["# a = 1", "", "  # b = 2"]);
        let refs: Vec<&str> = on.iter().map(String::as_str).collect();
        assert_eq!(toggle_comment(&refs, "#"), ["a = 1", "", "  b = 2"]);
        // Some commented, some not: all get one.
        assert_eq!(toggle_comment(&["; x", "y"], ";"), ["; ; x", "; y"]);
    }

    #[test]
    fn a_dot_env_without_its_values() {
        let env = "# keys\nAPI_KEY=secret\nexport HOST = example.com\n\nODD\n";
        assert_eq!(env_keys(env), "# keys\nAPI_KEY=\nexport HOST=\n\nODD\n");
    }

    #[test]
    fn subtitle_text_preserves_drafts_and_numeric_dialogue() {
        let text =
            "1\n00:00:00,000 --> 00:00:01,000\n42\n\n2\nStill editing.\n\n123\n\nLook --> here";
        assert_eq!(
            subtitle_text(text),
            "42\n\nStill editing.\n\n123\n\nLook --> here\n"
        );
    }

    #[test]
    fn subtitle_text_handles_whitespace_and_metadata() {
        let vtt = concat!(
            "\u{feff}WEBVTT title\nKind: captions\n \t\n",
            "STYLE\n::cue { color: lime }\n\nREGION\nid:bottom\n\n",
            "NOTE\tinternal\nnot dialogue\n\n",
            "alpha\n00:00.100 --> 00:01.200\nOne.\n \n",
            "STYLEBOOK\n00:01.300 --> 00:02.000\nTwo.\n",
        );
        for ending in ["\n", "\r", "\r\n"] {
            assert_eq!(subtitle_text(&vtt.replace('\n', ending)), "One.\n\nTwo.\n");
        }
    }

    #[test]
    fn webvtt_is_a_header_only_at_the_start() {
        let vtt = concat!(
            "WEBVTT title\n\n",
            "00:00.000 --> 00:00.500\nFirst.\n\n",
            "WEBVTT\n00:01.000 --> 00:02.000\nSecond.\n\n",
            "WEBVTT third\n00:02.000 --> 00:03.000\nThird.\n",
        );
        assert_eq!(subtitle_text(vtt), "First.\n\nSecond.\n\nThird.\n");
    }

    #[test]
    fn subtitle_ids_are_not_dialogue_or_block_markers() {
        let vtt = concat!(
            "WEBVTT\n\nNOTE Editorial note\n\n",
            "00:01.000 --> 00:02.000\nHello.\n\n",
            "scene-A\n00:03.000 --> 00:04.000 align:start\n42\n\n",
            "NOTEBOOK\n00:05.000 --> 00:06.000\nKeep this cue.\n\n",
            "7\n00:07.000 --> 00:08.000\nCount\ntwo\n",
        );
        let expected = "Hello.\n\n42\n\nKeep this cue.\n\nCount two\n";
        assert_eq!(subtitle_text(vtt), expected);
        assert_eq!(subtitle_text(&vtt.replace('\n', "\r\n")), expected);
    }

    #[test]
    fn subtitles_without_numbers_or_timings() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\nHello there.\n\n2\n00:00:03,000 --> 00:00:04,000\nTwo\nlines\n";
        assert_eq!(subtitle_text(srt), "Hello there.\n\nTwo lines\n");
        let vtt = "WEBVTT\n\nNOTE made by hand\n\n00:01.000 --> 00:02.000\nHi\n";
        assert_eq!(subtitle_text(vtt), "Hi\n");
    }
}
