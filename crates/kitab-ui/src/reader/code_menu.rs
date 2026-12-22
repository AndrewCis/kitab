// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's right-click rows for each kind of text file: JSON laid out
//! or squeezed, the path to a value and the way to its error, a CSV as a
//! Markdown table, a log that follows its end and its next error, config
//! lines commented, a .env's names, a subtitle's words, Go to line and
//! Reload. The text work itself is in `code_tools.rs`.

use super::code_tools;
use super::{Reader, ReaderEvent};
use gpui::{ClipboardItem, Context, Window};
use kitab_md::code::Lang;

/// What the editor's menu needs to know about the file and the editor.
#[derive(Default)]
pub struct EditorMenuState {
    pub selected: bool,
    pub can_fold: bool,
    /// A `.txt` turned into text to edit: Back to book.
    pub from_book: bool,
    /// The data file's language; `None` in the Markdown editor.
    pub lang: Option<Lang>,
    /// The file's extension, lower case ("srt", "toml").
    pub ext: String,
    pub json_error: bool,
    pub follow: bool,
    pub dirty: bool,
}

impl EditorMenuState {
    pub fn is_subtitles(&self) -> bool {
        matches!(self.ext.as_str(), "srt" | "vtt")
    }

    /// A log (not subtitles, which open as one).
    pub fn is_log(&self) -> bool {
        self.lang == Some(Lang::Log) && !self.is_subtitles()
    }

    /// The comment mark lines take, where lines can be commented.
    pub fn comment_mark(&self) -> Option<&'static str> {
        match self.lang? {
            Lang::Ini if matches!(self.ext.as_str(), "ini" | "inf" | "reg") => Some(";"),
            Lang::Ini | Lang::Env | Lang::Lines => Some("#"),
            _ => None,
        }
    }

    /// A CSV's or TSV's separator.
    pub fn separator(&self) -> Option<char> {
        match self.lang? {
            Lang::Csv => Some(','),
            Lang::Tsv => Some('\t'),
            _ => None,
        }
    }
}

impl Reader {
    pub fn editor_menu_state(&self) -> EditorMenuState {
        let md = self.md.as_ref();
        let Some(edit) = md.and_then(|m| m.edit.as_ref()) else {
            return EditorMenuState::default();
        };
        EditorMenuState {
            selected: edit.buf.has_selection(),
            can_fold: edit.can_fold(),
            from_book: md.is_some_and(|m| m.from_book),
            lang: edit.lang,
            ext: self
                .path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default(),
            json_error: edit.json_error().is_some(),
            follow: edit.follow,
            dirty: edit.buf.dirty,
        }
    }

    /// Put `text` on the clipboard and say so.
    fn copied(&self, text: String, note: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.emit(ReaderEvent::Note(note));
    }

    /// JSON laid out with two spaces, or on one line. One undo takes it back.
    pub fn editor_json_layout(&mut self, pretty: bool, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        if edit.json_error().is_some() {
            return;
        }
        let text = code_tools::json_layout(edit.buf.text(), pretty);
        if text == edit.buf.text() {
            return;
        }
        let all = 0..edit.buf.text().len();
        edit.buf.replace(Some(all), &text, false);
        edit.buf.click(0, false);
        self.edited(cx);
    }

    /// The path to the JSON value at the caret (`items[2].name`), copied.
    pub fn editor_copy_json_path(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_ref().and_then(|m| m.edit.as_ref()) else {
            return;
        };
        match code_tools::json_path_at(edit.buf.text(), edit.buf.head) {
            Some(path) => {
                let note = crate::i18n::trf("Copied {what}.", &[("what", &path)]);
                self.copied(path, note, cx);
            }
            None => cx.emit(ReaderEvent::Note(
                crate::i18n::tr("Put the caret on a value first.").into(),
            )),
        }
    }

    /// The caret to where JSON stops being valid.
    pub fn editor_go_to_json_error(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let Some((line, col, _)) = edit.json_error() else {
            return;
        };
        let at = edit.buf.offset_at(line - 1, col - 1);
        edit.select_and_show(at, at);
        window.focus(&edit.focus);
        cx.notify();
    }

    /// A CSV or TSV as a Markdown table, copied.
    pub fn editor_copy_table(&mut self, sep: char, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_ref().and_then(|m| m.edit.as_ref()) else {
            return;
        };
        let table = code_tools::table_markdown(edit.buf.text(), sep);
        self.copied(
            table,
            crate::i18n::tr("Copied as a Markdown table.").into(),
            cx,
        );
    }

    /// A log keeps (or stops keeping) its newest line in view.
    pub fn editor_follow(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        edit.follow = !edit.follow;
        if edit.follow {
            edit.follow_end();
        }
        cx.notify();
    }

    /// The next error (or, with `warnings`, warning too) after the caret.
    pub fn editor_next_problem(
        &mut self,
        warnings: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let from = edit.buf.line_of(edit.buf.head);
        let lines: Vec<&str> = (0..edit.buf.line_count())
            .map(|i| edit.buf.line(i))
            .collect();
        match code_tools::next_problem(&lines, from, warnings) {
            Some(line) => {
                let r = edit.buf.line_range(line);
                edit.select_and_show(r.start, r.end);
                window.focus(&edit.focus);
                cx.notify();
            }
            None => cx.emit(ReaderEvent::Note(
                if warnings {
                    crate::i18n::tr("No errors or warnings in this log.")
                } else {
                    crate::i18n::tr("No errors in this log.")
                }
                .into(),
            )),
        }
    }

    /// The selected lines (or the caret's) commented with `mark`, or
    /// uncommented when they all are.
    pub fn editor_toggle_comment(&mut self, mark: &str, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let sel = edit.buf.selection();
        let first = edit.buf.line_of(sel.start);
        let mut last = edit.buf.line_of(sel.end);
        // A selection ending at a line's start leaves that line alone.
        if last > first && edit.buf.line_range(last).start == sel.end {
            last -= 1;
        }
        let lines: Vec<&str> = (first..=last).map(|i| edit.buf.line(i)).collect();
        let text = code_tools::toggle_comment(&lines, mark).join("\n");
        let range = edit.buf.line_range(first).start..edit.buf.line_range(last).end;
        let start = range.start;
        edit.buf.replace(Some(range), &text, false);
        edit.buf.click(start, false);
        edit.buf.click(start + text.len(), true);
        self.edited(cx);
    }

    /// The .env with its values taken out, copied.
    pub fn editor_copy_env_keys(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_ref().and_then(|m| m.edit.as_ref()) else {
            return;
        };
        let keys = code_tools::env_keys(edit.buf.text());
        self.copied(
            keys,
            crate::i18n::tr("Copied the keys without their values.").into(),
            cx,
        );
    }

    /// What a subtitle file says, without numbers or timings, copied.
    pub fn editor_copy_subtitle_text(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_ref().and_then(|m| m.edit.as_ref()) else {
            return;
        };
        let text = code_tools::subtitle_text(edit.buf.text());
        self.copied(
            text,
            crate::i18n::tr("Copied the text without timings.").into(),
            cx,
        );
    }

    /// The file as it is on disk now (nothing unsaved here: the menu greys
    /// it out then).
    pub fn editor_reload(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let Some(md) = self.md.as_mut() else {
            return;
        };
        let Some(edit) = md.edit.as_mut() else {
            return;
        };
        if edit.buf.dirty {
            return;
        }
        match std::fs::read(&path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                edit.reload(crate::edit_buffer::to_lf(&text));
                md.source = text.into();
                self.edited(cx);
            }
            Err(e) => cx.emit(ReaderEvent::Message(crate::i18n::trf(
                "Couldn't read it: {error}",
                &[("error", &e.to_string())],
            ))),
        }
    }

    /// The editor's lines and the caret's (from 1), for Go to line.
    pub fn editor_lines(&self) -> Option<(usize, usize)> {
        let edit = self.md.as_ref().and_then(|m| m.edit.as_ref())?;
        Some((edit.buf.line_count(), edit.buf.line_of(edit.buf.head) + 1))
    }

    /// The caret to the start of `line` (from 1), in view.
    pub fn editor_go_to_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let line = line.clamp(1, edit.buf.line_count().max(1)) - 1;
        let at = edit.buf.line_range(line).start;
        edit.select_and_show(at, at);
        window.focus(&edit.focus);
        cx.notify();
    }
}
