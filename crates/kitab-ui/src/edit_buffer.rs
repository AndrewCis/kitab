// SPDX-License-Identifier: AGPL-3.0-or-later

//! The text behind the Markdown editor: a string, a selection, line starts,
//! and undo/redo. No GPUI here, so it is tested on its own. Offsets are byte
//! offsets on character boundaries; the IME speaks UTF-16, so conversions live
//! here too.

use std::collections::VecDeque;
use std::ops::Range;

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
    fn record(&mut self, typing: bool, before: (usize, usize), edit: Edit) {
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
            let new = step.bytes();
            self.undo_bytes = self.undo_bytes - old + new;
            self.trim_undo();
        } else {
            self.push_undo(Step {
                edits: vec![edit],
                before,
                after,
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
        self.head = start + with.len();
        self.anchor = self.head;
        self.record(
            one_char,
            before,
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
                self.prev_char(self.head)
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

    fn prev_char(&self, o: usize) -> usize {
        self.text[..o]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_char(&self, o: usize) -> usize {
        self.text[o..]
            .chars()
            .next()
            .map_or(o, |c| o + c.len_utf8())
    }

    fn word_left(&self, o: usize) -> usize {
        let before = &self.text[..o];
        let trimmed = before.trim_end_matches(|c: char| !c.is_alphanumeric());
        let word_start = trimmed
            .char_indices()
            .rev()
            .find(|(_, c)| !c.is_alphanumeric())
            .map_or(0, |(i, c)| i + c.len_utf8());
        word_start.min(o)
    }

    fn word_right(&self, o: usize) -> usize {
        let after = &self.text[o..];
        let skip = after.len()
            - after
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .len();
        let rest = &after[skip..];
        let word = rest
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(rest.len());
        o + skip + word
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

    /// Characters from the line start to `offset`.
    fn col(&self, offset: usize) -> usize {
        let line = self.line_of(offset);
        self.text[self.lines[line]..offset].chars().count()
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
            self.offset_at(line as usize, col)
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
            .char_indices()
            .rev()
            .find(|(_, c)| !is_word(*c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let end = self.text[o..]
            .find(|c: char| !is_word(c))
            .map_or(self.text.len(), |i| o + i);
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
        self.push_undo(step);
        self.restore(anchor, head);
        true
    }

    fn restore(&mut self, anchor: usize, head: usize) {
        self.anchor = anchor.min(self.text.len());
        self.head = head.min(self.text.len());
        self.typing = false;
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

#[cfg(test)]
mod tests {
    use super::*;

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
