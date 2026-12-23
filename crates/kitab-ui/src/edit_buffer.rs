// SPDX-License-Identifier: AGPL-3.0-or-later

//! The text behind the Markdown editor: a string, a selection, line starts,
//! and undo/redo. No GPUI here, so it is tested on its own. Offsets are byte
//! offsets on character boundaries; the IME speaks UTF-16, so conversions live
//! here too.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// A file's text with the editor's own line endings (LF).
pub fn to_lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// `new` (LF) written with the line endings of `old`, the text it came from.
/// In a file with both kinds, lines that didn't change keep their own and
/// the others take the more common one.
pub fn with_line_endings<'a>(old: &str, new: &'a str) -> Cow<'a, str> {
    let crlf = old.matches("\r\n").count();
    let lf = old.matches('\n').count() - crlf;
    if crlf == 0 {
        return new.into();
    }
    if lf == 0 {
        return new.replace('\n', "\r\n").into();
    }
    /// A line's text and its ending ("" for a last line without one).
    fn split(line: &str) -> (&str, &str) {
        for end in ["\r\n", "\n"] {
            if let Some(body) = line.strip_suffix(end) {
                return (body, end);
            }
        }
        (line, "")
    }
    let common = if crlf >= lf { "\r\n" } else { "\n" };
    let old: Vec<_> = old.split_inclusive('\n').map(split).collect();
    let new: Vec<_> = new.split_inclusive('\n').map(split).collect();
    // Unchanged lines at the end, matched from the back.
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(o, n)| o.0 == n.0)
        .count();
    /// How far ahead a line is looked for after lines were taken out.
    const AHEAD: usize = 256;
    let mut out = String::new();
    let mut at = 0;
    for (i, &(body, end)) in new.iter().enumerate() {
        let found = if i >= new.len() - tail {
            Some(old.len() - (new.len() - i))
        } else {
            (at..old.len().min(at + AHEAD)).find(|&j| old[j].0 == body)
        };
        out.push_str(body);
        if !end.is_empty() {
            let own = found.map(|j| old[j].1).filter(|e| !e.is_empty());
            out.push_str(own.unwrap_or(common));
        }
        if let Some(j) = found {
            at = j + 1;
        }
    }
    out.into()
}

/// The text to write when saving `new` (LF) over `disk` (the file's bytes
/// now, `None` if it is gone), given `source`, the text loaded or last saved.
/// `None`: the file already holds it, so it is left byte for byte.
pub fn save_text<'a>(disk: Option<&[u8]>, source: &'a str, new: &'a str) -> Option<Cow<'a, str>> {
    let unedited = to_lf(source) == new;
    let out = if unedited {
        Cow::Borrowed(source)
    } else {
        with_line_endings(source, new)
    };
    match disk {
        Some(d) if d == out.as_bytes() => None,
        // Bytes that aren't UTF-8, and nothing edited: don't rewrite them.
        Some(d) if unedited && String::from_utf8_lossy(d) == source => None,
        _ => Some(out),
    }
}

/// Undo steps kept.
const UNDO_MAX: usize = 200;
/// Bytes the undo history may hold before the oldest steps are dropped.
const UNDO_BYTES_MAX: usize = 32 * 1024 * 1024;

/// One replace: at byte `at`, `removed` gave way to `inserted`.
struct Edit {
    at: usize,
    removed: String,
    inserted: String,
}

/// One undo step: its edits in the order they were made, and the
/// selection (anchor, head) on either side of them.
struct Step {
    edits: Vec<Edit>,
    before: (usize, usize),
    after: (usize, usize),
    /// The text's revision on either side.
    revs: (u64, u64),
}

impl Step {
    /// Roughly what the step holds in memory.
    fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.edits.capacity() * size_of::<Edit>()
            + self
                .edits
                .iter()
                .map(|e| e.removed.capacity() + e.inserted.capacity())
                .sum::<usize>()
    }
}

pub struct EditBuffer {
    text: String,
    /// Where the selection started; equals `head` when nothing is selected.
    pub anchor: usize,
    /// The caret.
    pub head: usize,
    /// Byte offset of each line's start.
    lines: Vec<usize>,
    undo: VecDeque<Step>,
    /// What `undo` holds, by `Step::bytes`.
    undo_bytes: usize,
    undo_bytes_max: usize,
    redo: Vec<Step>,
    /// Typing into the same run merges into one undo step.
    typing: bool,
    /// The column up/down movement tries to keep, in characters.
    goal_col: Option<usize>,
    /// IME composition in progress.
    pub marked: Option<Range<usize>>,
    /// Text differs from what was loaded or last saved.
    pub dirty: bool,
    /// Which text this is: undo and redo bring a number back.
    rev: u64,
    last_rev: u64,
    /// The revision on disk; `None` after recovered work was put back.
    saved: Option<u64>,
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut v = vec![0];
    v.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    v
}

impl EditBuffer {
    pub fn new(text: String) -> Self {
        let lines = line_starts(&text);
        Self {
            text,
            anchor: 0,
            head: 0,
            lines,
            undo: VecDeque::new(),
            undo_bytes: 0,
            undo_bytes_max: UNDO_BYTES_MAX,
            redo: Vec::new(),
            typing: false,
            goal_col: None,
            marked: None,
            dirty: false,
            rev: 0,
            last_rev: 0,
            saved: Some(0),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Line `ix` without its newline.
    pub fn line(&self, ix: usize) -> &str {
        let range = self.line_range(ix);
        &self.text[range]
    }

    /// Byte range of line `ix`, without its newline.
    pub fn line_range(&self, ix: usize) -> Range<usize> {
        let start = self.lines.get(ix).copied().unwrap_or(self.text.len());
        let end = self
            .lines
            .get(ix + 1)
            .map_or(self.text.len(), |n| n.saturating_sub(1));
        start..end.max(start)
    }

    /// The line an offset is on.
    pub fn line_of(&self, offset: usize) -> usize {
        match self.lines.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.head
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    /// Replace `start..end` with `with` in the text and keep `lines` in step
    /// without rescanning: drop the line starts inside the replaced range,
    /// shift the ones after it, and add the ones `with` brings.
    fn splice(&mut self, start: usize, end: usize, with: &str) {
        self.text.replace_range(start..end, with);
        // A start `s` follows a newline at `s - 1`; those in `start..end` are gone.
        let lo = self.lines.partition_point(|&s| s <= start);
        let hi = self.lines.partition_point(|&s| s <= end);
        let (grow, shrink) = (with.len(), end - start);
        for s in &mut self.lines[hi..] {
            *s = *s + grow - shrink;
        }
        self.lines
            .splice(lo..hi, with.match_indices('\n').map(|(i, _)| start + i + 1));
    }

    fn push_undo(&mut self, step: Step) {
        self.undo_bytes += step.bytes();
        self.undo.push_back(step);
        self.trim_undo();
    }

    /// Drop the oldest steps past the count or byte cap; the newest stays.
    fn trim_undo(&mut self) {
        while self.undo.len() > 1
            && (self.undo.len() > UNDO_MAX || self.undo_bytes > self.undo_bytes_max)
        {
            if let Some(old) = self.undo.pop_front() {
                self.undo_bytes -= old.bytes();
            }
        }
    }

    /// Record an edit just made. A typed character continuing a typing run
    /// joins the last step; anything else starts a new one.
    fn record(&mut self, typing: bool, before: (usize, usize), from: u64, edit: Edit) {
        let after = (self.anchor, self.head);
        if let (true, Some(step)) = (typing && self.typing, self.undo.back_mut()) {
            let old = step.bytes();
            match step.edits.last_mut() {
                Some(last)
                    if last.removed.is_empty()
                        && edit.removed.is_empty()
                        && edit.at == last.at + last.inserted.len() =>
                {
                    last.inserted.push_str(&edit.inserted);
                }
                _ => step.edits.push(edit),
            }
            step.after = after;
            step.revs.1 = self.rev;
            let new = step.bytes();
            self.undo_bytes = self.undo_bytes - old + new;
            self.trim_undo();
        } else {
            self.push_undo(Step {
                edits: vec![edit],
                before,
                after,
                revs: (from, self.rev),
            });
        }
        self.typing = typing;
        self.redo.clear();
    }

    fn clamp(&self, offset: usize) -> usize {
        let mut o = offset.min(self.text.len());
        while !self.text.is_char_boundary(o) {
            o -= 1;
        }
        o
    }

    /// Replace `range` (or the selection) with `with`; the caret lands after it.
    pub fn replace(&mut self, range: Option<Range<usize>>, with: &str, typing: bool) {
        let range = range.unwrap_or_else(|| self.selection());
        let (start, end) = (
            self.clamp(range.start),
            self.clamp(range.end.max(range.start)),
        );
        // A single typed character continues a typing run; anything else is its own step.
        let one_char = typing && with.chars().count() == 1 && start == end && !with.contains('\n');
        let before = (self.anchor, self.head);
        let removed = self.text[start..end].to_string();
        self.splice(start, end, with);
        // A new revision, after the one the step came from.
        let from = self.rev;
        self.last_rev += 1;
        self.rev = self.last_rev;
        self.head = start + with.len();
        self.anchor = self.head;
        self.record(
            one_char,
            before,
            from,
            Edit {
                at: start,
                removed,
                inserted: with.to_string(),
            },
        );
        self.goal_col = None;
        self.dirty = true;
    }

    pub fn insert(&mut self, s: &str) {
        self.replace(None, s, true);
    }

    pub fn backspace(&mut self, word: bool) {
        if !self.has_selection() {
            let to = if word {
                self.word_left(self.head)
            } else {
                // One code point, not the whole letter: a mark or vowel
                // sign can be taken off and typed again.
                self.text[..self.head]
                    .char_indices()
                    .next_back()
                    .map_or(0, |(i, _)| i)
            };
            self.anchor = to;
        }
        if self.has_selection() {
            self.replace(None, "", false);
        }
    }

    pub fn delete(&mut self, word: bool) {
        if !self.has_selection() {
            self.head = if word {
                self.word_right(self.head)
            } else {
                self.next_char(self.head)
            };
        }
        if self.has_selection() {
            self.replace(None, "", false);
        }
    }

    /// The letter before `o` as it is seen, its accents and marks with it
    /// (GitHub #178).
    fn prev_char(&self, o: usize) -> usize {
        GraphemeCursor::new(o, self.text.len(), true)
            .prev_boundary(&self.text, 0)
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    fn next_char(&self, o: usize) -> usize {
        GraphemeCursor::new(o, self.text.len(), true)
            .next_boundary(&self.text, 0)
            .ok()
            .flatten()
            .unwrap_or(o)
    }

    fn word_left(&self, o: usize) -> usize {
        self.text[..o]
            .grapheme_indices(true)
            .rev()
            .skip_while(|(_, g)| !starts(g, char::is_alphanumeric))
            .take_while(|(_, g)| starts(g, char::is_alphanumeric))
            .last()
            .map_or(0, |(i, _)| i)
    }

    fn word_right(&self, o: usize) -> usize {
        self.text[o..]
            .grapheme_indices(true)
            .skip_while(|(_, g)| !starts(g, char::is_alphanumeric))
            .find(|(_, g)| !starts(g, char::is_alphanumeric))
            .map_or(self.text.len(), |(i, _)| o + i)
    }

    fn set_head(&mut self, to: usize, select: bool) {
        self.head = self.clamp(to);
        if !select {
            self.anchor = self.head;
        }
        self.typing = false;
    }

    pub fn left(&mut self, word: bool, select: bool) {
        let to = if !select && self.has_selection() {
            self.selection().start
        } else if word {
            self.word_left(self.head)
        } else {
            self.prev_char(self.head)
        };
        self.set_head(to, select);
        self.goal_col = None;
    }

    pub fn right(&mut self, word: bool, select: bool) {
        let to = if !select && self.has_selection() {
            self.selection().end
        } else if word {
            self.word_right(self.head)
        } else {
            self.next_char(self.head)
        };
        self.set_head(to, select);
        self.goal_col = None;
    }

    /// Letters, as seen, from the line start to `offset`.
    fn col(&self, offset: usize) -> usize {
        let line = self.line_of(offset);
        self.text[self.lines[line]..offset].graphemes(true).count()
    }

    /// The offset `col` characters into line `line` (or its end).
    pub fn offset_at(&self, line: usize, col: usize) -> usize {
        let r = self.line_range(line.min(self.line_count() - 1));
        let s = &self.text[r.clone()];
        r.start + s.char_indices().nth(col).map_or(s.len(), |(i, _)| i)
    }

    pub fn vertical(&mut self, lines: isize, select: bool) {
        let col = match self.goal_col {
            Some(c) => c,
            None => self.col(self.head),
        };
        self.goal_col = Some(col);
        let line = self.line_of(self.head) as isize + lines;
        let to = if line < 0 {
            0
        } else if line as usize >= self.line_count() {
            self.text.len()
        } else {
            let r = self.line_range(line as usize);
            let s = &self.text[r.clone()];
            r.start
                + s.grapheme_indices(true)
                    .nth(col)
                    .map_or(s.len(), |(i, _)| i)
        };
        let goal = self.goal_col;
        self.set_head(to, select);
        self.goal_col = goal;
    }

    pub fn home(&mut self, doc: bool, select: bool) {
        let to = if doc {
            0
        } else {
            let start = self.lines[self.line_of(self.head)];
            // First press goes to the indentation, the second to column 0.
            let indent = start
                + self.text[start..]
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .map(char::len_utf8)
                    .sum::<usize>();
            if self.head == indent { start } else { indent }
        };
        self.set_head(to, select);
        self.goal_col = None;
    }

    pub fn end(&mut self, doc: bool, select: bool) {
        let to = if doc {
            self.text.len()
        } else {
            self.line_range(self.line_of(self.head)).end
        };
        self.set_head(to, select);
        self.goal_col = None;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.head = self.text.len();
    }

    /// Put the caret at `offset` (a click), or extend the selection (shift-click, drag).
    pub fn click(&mut self, offset: usize, select: bool) {
        self.set_head(offset, select);
        self.goal_col = None;
    }

    /// Select the word around `offset` (double-click).
    pub fn select_word(&mut self, offset: usize) {
        let r = self.word_range(offset);
        self.anchor = r.start;
        self.head = r.end;
    }

    /// The word (letters, digits, `_`) around `offset`.
    pub fn word_range(&self, offset: usize) -> Range<usize> {
        let o = self.clamp(offset);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let start = self.text[..o]
            .grapheme_indices(true)
            .rev()
            .take_while(|(_, g)| starts(g, is_word))
            .last()
            .map_or(o, |(i, _)| i);
        let end = self.text[o..]
            .grapheme_indices(true)
            .find(|(_, g)| !starts(g, is_word))
            .map_or(self.text.len(), |(i, _)| o + i);
        start..end
    }

    pub fn undo(&mut self) -> bool {
        let Some(mut step) = self.undo.pop_back() else {
            return false;
        };
        self.undo_bytes -= step.bytes();
        // Redo comes back to the selection as it is now, as a snapshot would.
        step.after = (self.anchor, self.head);
        for e in step.edits.iter().rev() {
            self.splice(e.at, e.at + e.inserted.len(), &e.removed);
        }
        let (anchor, head) = step.before;
        self.rev = step.revs.0;
        self.redo.push(step);
        self.restore(anchor, head);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut step) = self.redo.pop() else {
            return false;
        };
        step.before = (self.anchor, self.head);
        for e in &step.edits {
            self.splice(e.at, e.at + e.removed.len(), &e.inserted);
        }
        let (anchor, head) = step.after;
        self.rev = step.revs.1;
        self.push_undo(step);
        self.restore(anchor, head);
        true
    }

    fn restore(&mut self, anchor: usize, head: usize) {
        self.anchor = anchor.min(self.text.len());
        self.head = head.min(self.text.len());
        self.typing = false;
        self.dirty = self.saved != Some(self.rev);
    }

    /// The text's revision, to hand back to `mark_saved`.
    pub fn revision(&self) -> u64 {
        self.rev
    }

    /// Revision `rev` is what the file holds now.
    pub fn mark_saved(&mut self, rev: u64) {
        self.saved = Some(rev);
        // Typing after a save is its own undo step, so undo comes back here.
        self.typing = false;
        self.dirty = self.rev != rev;
    }

    /// Nothing here is on disk (recovered work).
    pub fn mark_unsaved(&mut self) {
        self.saved = None;
        self.dirty = true;
    }

    // ── UTF-16 for the IME ──

    pub fn to_utf16(&self, offset: usize) -> usize {
        self.text[..self.clamp(offset)].encode_utf16().count()
    }

    pub fn from_utf16(&self, utf16: usize) -> usize {
        let mut count = 0;
        for (i, c) in self.text.char_indices() {
            if count >= utf16 {
                return i;
            }
            count += c.len_utf16();
        }
        self.text.len()
    }

    pub fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.from_utf16(r.start)..self.from_utf16(r.end)
    }

    pub fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.to_utf16(r.start)..self.to_utf16(r.end)
    }
}

/// Whether the letter `g` is of the kind `f` says, by its base character.
fn starts(g: &str, f: impl Fn(char) -> bool) -> bool {
    g.chars().next().is_some_and(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GitHub #178: the same word selects the same, however it is encoded.
    #[test]
    fn a_letter_and_its_accent_move_as_one() {
        for word in ["Caf\u{e9}ine", "Cafe\u{301}ine"] {
            let mut b = EditBuffer::new(format!("x {word}"));
            b.end(true, false);
            b.left(true, true);
            assert_eq!(b.selected_text(), word);
            b.click(2, false);
            b.right(true, true);
            assert_eq!(b.selected_text(), word);
            assert_eq!(b.word_range(4), 2..b.text().len());
        }
        let mut b = EditBuffer::new("Ae\u{301}B".into());
        b.end(true, false);
        b.left(false, false);
        b.left(false, true);
        assert_eq!(b.selected_text(), "e\u{301}");
        b.click(1, false);
        b.right(false, true);
        assert_eq!(b.selected_text(), "e\u{301}");
        b.click(1, false);
        b.delete(false);
        assert_eq!(b.text(), "AB");
    }

    #[test]
    fn up_and_down_count_letters_as_seen() {
        let mut b = EditBuffer::new("e\u{301}e\u{301}x\nabc".into());
        b.click(b.text().len() - 1, false);
        b.vertical(-1, false);
        assert_eq!(b.selection().start, "e\u{301}e\u{301}".len());
        b.vertical(1, false);
        assert_eq!(b.selection().start, b.text().len() - 1);
    }

    /// Backspace still takes one mark at a time, to retype a vowel sign.
    #[test]
    fn backspace_takes_the_last_mark_only() {
        let mut b = EditBuffer::new("\u{995}\u{9bf}".into());
        b.end(true, false);
        b.backspace(false);
        assert_eq!(b.text(), "\u{995}");
    }

    #[test]
    fn saving_keeps_the_files_own_line_endings() {
        for source in [
            "a,b\r\n1,2\r\n",
            "a\nb\n",
            "\u{feff}a\r\nb",
            "a\r\nb\nc\r\n",
        ] {
            let lf = to_lf(source);
            assert!(!lf.contains("\r\n"));
            assert_eq!(
                save_text(Some(source.as_bytes()), source, &lf),
                None,
                "{source:?}"
            );
            assert_eq!(with_line_endings(source, &lf), source);
        }
        assert_eq!(
            with_line_endings("a\r\nb\r\n", "a\nx\nb\n"),
            "a\r\nx\r\nb\r\n"
        );
        // Mixed: untouched lines keep theirs, whatever is edited around them.
        let mixed = "one\r\ntwo\nthree\r\nfour\nfive\r\n";
        assert_eq!(
            with_line_endings(mixed, "ONE\ntwo\nthree\nfour\nFIVE\n"),
            "ONE\r\ntwo\nthree\r\nfour\nFIVE\r\n"
        );
        assert_eq!(
            with_line_endings(mixed, "one\nfour\nfive\n"),
            "one\r\nfour\nfive\r\n"
        );
    }

    #[test]
    fn end_stops_before_a_crlf_files_line_break() {
        let mut b = EditBuffer::new(to_lf("ab\r\ncd\r\n"));
        b.end(false, false);
        assert_eq!(b.head, 2);
    }

    #[test]
    fn saving_unedited_text_leaves_bytes_that_are_not_utf8() {
        let latin1: &[u8] = b"caf\xe9\r\n";
        let source = String::from_utf8_lossy(latin1);
        assert_eq!(save_text(Some(latin1), &source, &to_lf(&source)), None);
        // Gone from disk: written again, CRLF kept.
        assert_eq!(
            save_text(None, "old\r\n", "old\n").as_deref(),
            Some("old\r\n")
        );
    }

    #[test]
    fn undoing_back_to_the_saved_text_is_not_dirty() {
        let mut b = EditBuffer::new("a".into());
        b.insert("x");
        assert!(b.dirty);
        b.undo();
        assert!(!b.dirty);
        b.redo();
        assert!(b.dirty);
        let saved = b.revision();
        b.mark_saved(saved);
        b.insert("y");
        b.undo();
        assert!(!b.dirty, "back to what was saved");
        b.undo();
        assert!(b.dirty, "before the save is not on disk");
        // Saved while more was typed: still dirty.
        b.redo();
        b.insert("z");
        b.mark_saved(saved);
        assert!(b.dirty);
        // Recovered work is never clean.
        let mut r = EditBuffer::new("a".into());
        r.mark_unsaved();
        r.insert("x");
        r.undo();
        assert!(r.dirty);
    }

    #[test]
    fn typing_merges_into_one_undo_step() {
        let mut b = EditBuffer::new(String::new());
        for c in ["h", "i", " ", "x"] {
            b.insert(c);
        }
        assert_eq!(b.text(), "hi x");
        assert!(b.undo());
        assert_eq!(b.text(), "");
        assert!(b.redo());
        assert_eq!(b.text(), "hi x");
    }

    #[test]
    fn lines_and_vertical_movement_keep_the_column() {
        let mut b = EditBuffer::new("abcdef\nab\nabcdef".into());
        assert_eq!(b.line_count(), 3);
        b.click(5, false);
        b.vertical(1, false);
        assert_eq!(b.head, 9, "end of the short line");
        b.vertical(1, false);
        assert_eq!(b.head, 10 + 5, "back to column 5");
    }

    #[test]
    fn words_selection_and_unicode() {
        let mut b = EditBuffer::new("কিতাব reader".into());
        b.end(false, false);
        b.backspace(true);
        assert_eq!(b.text(), "কিতাব ");
        b.home(false, true);
        assert_eq!(b.selected_text(), "কিতাব ");
        b.insert("x");
        assert_eq!(b.text(), "x");
        // UTF-16 round trip with a character outside the BMP.
        let b = EditBuffer::new("a😀b".into());
        assert_eq!(b.to_utf16(5), 3);
        assert_eq!(b.from_utf16(3), 5);
    }

    /// Line starts kept incrementally match a full rescan, and the byte count is right.
    fn check(b: &EditBuffer) {
        assert_eq!(
            b.lines,
            line_starts(&b.text),
            "line starts for {:?}",
            b.text
        );
        assert_eq!(
            b.undo_bytes,
            b.undo.iter().map(Step::bytes).sum::<usize>(),
            "undo byte count"
        );
    }

    fn sel(b: &EditBuffer) -> (usize, usize) {
        (b.anchor, b.head)
    }

    #[test]
    fn undo_redo_mixed_typing_backspace_and_enter() {
        let mut b = EditBuffer::new(String::new());
        b.insert("a");
        b.insert("b");
        b.replace(None, "\n", false); // Enter
        b.insert("c");
        b.backspace(false);
        check(&b);
        assert_eq!(b.text(), "ab\n");
        assert_eq!(b.undo.len(), 4);

        let back = [
            ("ab\nc", (3, 4)), // Backspace's selection comes back, as before
            ("ab\n", (3, 3)),
            ("ab", (2, 2)),
            ("", (0, 0)),
        ];
        for (text, s) in back {
            assert!(b.undo());
            check(&b);
            assert_eq!((b.text(), sel(&b)), (text, s));
        }
        assert!(!b.undo());
        let forward = [
            ("ab", (2, 2)),
            ("ab\n", (3, 3)),
            // Redo lands on the selection as it was when undo was pressed
            // (the Backspace's, restored by undoing it), as snapshots did.
            ("ab\nc", (3, 4)),
            ("ab\n", (3, 3)),
        ];
        for (text, s) in forward {
            assert!(b.redo());
            check(&b);
            assert_eq!((b.text(), sel(&b)), (text, s));
        }
        assert!(!b.redo());
    }

    #[test]
    fn paste_over_a_selection_undoes_to_the_selection() {
        let mut b = EditBuffer::new("hello world\nnext".into());
        b.anchor = 6;
        b.head = 11;
        b.replace(None, "Rust 🦀\nকিতাব", false);
        check(&b);
        assert_eq!(b.text(), "hello Rust 🦀\nকিতাব\nnext");
        assert_eq!(b.line_count(), 3);
        let end = 6 + "Rust 🦀\nকিতাব".len();
        assert_eq!(sel(&b), (end, end));
        assert!(b.undo());
        check(&b);
        assert_eq!((b.text(), sel(&b)), ("hello world\nnext", (6, 11)));
        assert!(b.redo());
        check(&b);
        assert_eq!(
            (b.text(), sel(&b)),
            ("hello Rust 🦀\nকিতাব\nnext", (end, end))
        );
    }

    #[test]
    fn multi_byte_typing_and_backspace() {
        let mut b = EditBuffer::new(String::new());
        for c in ["é", "😀", "ক", "ি", "ত"] {
            b.insert(c);
        }
        check(&b);
        assert_eq!(b.text(), "é😀কিত");
        assert_eq!(b.undo.len(), 1, "one typing run");
        b.backspace(false);
        b.backspace(false);
        check(&b);
        assert_eq!(b.text(), "é😀ক");
        b.left(false, false);
        b.left(false, false);
        b.delete(false); // the emoji
        check(&b);
        assert_eq!(b.text(), "éক");
        assert!(b.undo());
        assert_eq!(b.text(), "é😀ক");
        assert_eq!(sel(&b), (2, 6));
        assert!(b.undo());
        assert_eq!(b.text(), "é😀কি");
        assert!(b.undo());
        assert_eq!(b.text(), "é😀কিত");
        assert!(b.undo());
        assert_eq!((b.text(), sel(&b)), ("", (0, 0)));
        while b.redo() {}
        check(&b);
        assert_eq!(b.text(), "éক");
    }

    #[test]
    fn typing_runs_merge_and_break_where_they_did() {
        let mut b = EditBuffer::new("xy".into());
        b.click(1, false);
        for c in ["a", "b", "c"] {
            b.insert(c);
        }
        assert_eq!(b.undo.len(), 1);
        assert_eq!(b.undo[0].edits.len(), 1, "contiguous run is one edit");
        assert_eq!(b.undo[0].edits[0].inserted, "abc");
        // Moving the caret ends the run.
        b.click(0, false);
        b.insert("z");
        assert_eq!(b.undo.len(), 2);
        // Several characters at once (a paste) are their own step.
        b.insert("pq");
        assert_eq!(b.undo.len(), 3);
        b.insert("r");
        assert_eq!(b.undo.len(), 4);
        // Setting the caret directly keeps the run, as before: one step, two edits.
        b.head = b.text().len();
        b.anchor = b.head;
        b.insert("!");
        assert_eq!(b.undo.len(), 4);
        assert_eq!(b.undo[3].edits.len(), 2);
        check(&b);
        assert_eq!(b.text(), "zpqrxabcy!");
        assert!(b.undo());
        assert_eq!(b.text(), "zpqxabcy");
        assert!(b.undo());
        assert!(b.undo());
        assert_eq!(b.text(), "xabcy");
        assert!(b.undo());
        assert_eq!((b.text(), sel(&b)), ("xy", (1, 1)));
        check(&b);
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let mut b = EditBuffer::new("one".into());
        b.end(true, false);
        b.replace(None, " two", false);
        assert!(b.undo());
        assert_eq!(b.redo.len(), 1);
        b.insert("!");
        assert!(b.redo.is_empty());
        assert!(!b.redo());
        assert_eq!(b.text(), "one!");
    }

    #[test]
    fn caps_drop_the_oldest_steps() {
        // Count cap.
        let mut b = EditBuffer::new(String::new());
        for _ in 0..UNDO_MAX + 50 {
            b.replace(None, "\n", false);
        }
        assert_eq!(b.undo.len(), UNDO_MAX);
        check(&b);

        // Byte cap: 1 KB pastes against a 10 KB budget.
        let mut b = EditBuffer::new(String::new());
        b.undo_bytes_max = 10 * 1024;
        let chunk = "x".repeat(1024);
        for i in 0..40 {
            b.end(true, false);
            b.replace(None, &format!("{i:02}{chunk}"), false);
            assert!(b.undo_bytes <= b.undo_bytes_max);
            check(&b);
        }
        let kept = b.undo.len();
        assert!((5..10).contains(&kept), "kept {kept}");
        for _ in 0..kept {
            assert!(b.undo());
        }
        assert!(!b.undo());
        // The newest `kept` pastes undone; the older ones stay.
        let left = 40 - kept;
        assert_eq!(b.text().len(), left * (1024 + 2));
        assert!(b.text().starts_with("00x"));
        check(&b);

        // A single step bigger than the budget is still kept.
        b.replace(None, &"y".repeat(20 * 1024), false);
        assert_eq!(b.undo.len(), 1);
    }

    #[test]
    fn a_backspace_step_is_small_in_a_large_file() {
        let big = "lorem ipsum dolor sit amet\n".repeat(40_000); // ~1.1 MB
        let mut b = EditBuffer::new(big);
        b.end(true, false);
        for _ in 0..200 {
            b.backspace(false);
        }
        assert_eq!(b.undo.len(), 200);
        let per_step = b.undo_bytes / 200;
        assert!(per_step < 256, "{per_step} bytes per Backspace");
        check(&b);
    }

    #[test]
    fn incremental_line_starts_match_a_rescan_under_random_edits() {
        let pieces = ["", "a", "\n", "é", "😀", "কি", "\n\n", "ab\ncd", "x\n😀\n"];
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) as usize) % n.max(1)
        };
        let start = "first\nsecond line\n\nকিতাব\n".to_string();
        let mut b = EditBuffer::new(start.clone());
        let mut history = vec![start.clone()];
        for _ in 0..3000 {
            let len = b.text().len();
            match next(10) {
                0..=4 => {
                    let a = b.clamp(next(len + 1));
                    let h = b.clamp(next(len + 1));
                    let (a, h) = if next(3) == 0 { (a, h) } else { (h, h) };
                    b.anchor = a;
                    b.head = h;
                    let piece = pieces[next(pieces.len())];
                    b.replace(None, piece, next(2) == 0);
                }
                5 => b.backspace(next(2) == 0),
                6 => b.delete(next(2) == 0),
                7 => {
                    b.undo();
                }
                8 => {
                    b.redo();
                }
                _ => b.click(next(len + 1), false),
            }
            check(&b);
            history.push(b.text().to_string());
        }
        // Everything still undoes cleanly to some earlier state.
        while b.undo() {
            check(&b);
        }
        assert!(history.contains(&b.text().to_string()));
        while b.redo() {
            check(&b);
        }
    }

    #[test]
    fn home_toggles_between_indent_and_column_zero() {
        let mut b = EditBuffer::new("    code".into());
        b.end(false, false);
        b.home(false, false);
        assert_eq!(b.head, 4);
        b.home(false, false);
        assert_eq!(b.head, 0);
    }
}
