// SPDX-License-Identifier: AGPL-3.0-or-later

//! Editing Markdown in place (PLAN.md §3.4, Phase 5): Edit (Ctrl+E) splits the
//! tab into the source and a live preview. Lines are a virtualised list, so a
//! 1 MB file stays fast. Typing, IMEs (Bangla, CJK…), selection, clipboard,
//! undo/redo and Ctrl+S save; the preview re-parses off the UI thread a moment
//! after you stop typing. Saving writes next to the file and renames, so a
//! failed save never leaves half a file.

use super::{Reader, ReaderEvent};
use crate::actions::*;
use crate::edit_buffer::{EditBuffer, save_text, to_lf};
use crate::icons::icon;
use crate::style::Style;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, App, AppContext, AsyncWindowContext, Bounds, Context, ElementInputHandler,
    EntityInputHandler, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, ListOffset,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, Task, TextRun, UTF16Selection,
    UniformListScrollHandle, Window, canvas, div, point, prelude::FluentBuilder, px, size, svg,
    uniform_list,
};
use kitab_md::code::{Fold, Lang};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// The Markdown editor's text size and line height; a text or data file's
/// follow its own setting (`set_editor_type`).
const FONT_SIZE: f32 = 14.0;
const LINE_H: f32 = 22.0;
/// Space kept between the caret's line and the bottom of the editor: the
/// sideways scroll bar's height and a little air.
const REVEAL_MARGIN: f32 = BAR + 6.0;
const GUTTER: f32 = 52.0;
/// Where JSON stops being valid, and why.
type JsonProblem = (usize, usize, &'static str);
/// JSON's fold ranges, shared between frames.
type FoldList = Rc<Vec<Fold>>;
/// The lines that show while something is folded.
type RowList = Rc<Vec<usize>>;
/// The fold arrows' column, left of the line numbers (JSON).
const FOLD_W: f32 = 16.0;
const PAD: f32 = 12.0;
/// Pause after the last keystroke before the preview re-parses.
const REPARSE_AFTER: Duration = Duration::from_millis(180);

pub(super) struct Editor {
    pub buf: EditBuffer,
    pub focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The text area's bounds from the last frame (clicks and the IME).
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    generation: u64,
    dragging: bool,
    /// A double- or triple-click being dragged: by words or lines, and the
    /// one first clicked.
    unit_drag: Option<(super::select::SelectUnit, (usize, usize))>,
    /// "Saved" shows for a moment after Ctrl+S.
    pub saved_note: Option<SharedString>,
    /// The note is a failed save's: it shows in the error colour and stays
    /// until the next edit or save.
    pub save_failed: bool,
    /// A save is running: the next one starts after it.
    saving: Rc<Cell<bool>>,
    /// Where the caret was when the view last followed it sideways: it
    /// follows again only when the caret moves, not while you scroll.
    followed: Cell<usize>,
    /// How far the text is scrolled sideways, in pixels (0 = the line
    /// starts show). The line numbers stay put; only the text moves.
    hscroll: Rc<Cell<f32>>,
    /// The furthest `hscroll` can go: the widest line just fits.
    hmax: Rc<Cell<f32>>,
    /// The widest line, worked out once per edit: (edit generation, line).
    widest: Cell<Option<(u64, usize)>>,
    /// A scroll bar thumb being dragged.
    bar_drag: Option<BarDrag>,
    /// Where the source and the preview were after they were last put level
    /// (`sync_panes`). None: note where they are next frame, without moving
    /// either (the editor just opened, or the preview was re-parsed).
    synced: Cell<Option<Synced>>,
    /// A data or text file shown in the editor alone (no preview): its
    /// language colours the lines, and JSON folds. `None` for Markdown.
    pub lang: Option<Lang>,
    /// The first lines of the folds the reader closed.
    folded: BTreeSet<usize>,
    /// JSON's fold ranges, worked out once per edit: (generation, ranges).
    fold_cache: RefCell<Option<(u64, FoldList)>>,
    /// The lines that show while something is folded: (generation, fold
    /// version, lines). With nothing folded, row and line are the same.
    rows_cache: RefCell<Option<(u64, u64, RowList)>>,
    /// Bumped when a fold opens or closes.
    fold_version: u64,
    /// Where JSON stops being valid, worked out once per edit.
    json_check: RefCell<Option<(u64, Option<JsonProblem>)>>,
    /// A log keeps its newest line in view as it grows (its menu's Follow
    /// the end).
    pub follow: bool,
    /// Focus the editor when it next draws (it opened with the file).
    pub want_focus: Cell<bool>,
    /// Lines in the text at the last edit: when it changes, folds (kept
    /// by line number) are opened.
    line_total: usize,
    /// The minimap's bars: (generation, fold version, bands, bars).
    mini_cache: RefCell<Option<MiniCache>>,
    /// The minimap is being dragged: the view follows the pointer.
    mini_drag: bool,
}

/// The minimap's bars as last worked out (see `Editor::mini_bars`).
type MiniCache = (u64, u64, usize, Rc<Vec<super::minimap::Bar>>);

/// The two panes' places after a sync, to tell next frame which one moved.
#[derive(Clone, Copy)]
struct Synced {
    /// The source's scroll, in pixels from the top.
    editor: f32,
    /// The preview's top block and how far into it, in pixels.
    block: usize,
    offset: f32,
    /// What to do next frame when neither pane moved.
    next: Next,
}

#[derive(Clone, Copy, PartialEq)]
enum Next {
    /// Nothing: wait for a scroll.
    Watch,
    /// The preview went to a block it hadn't measured, so only to its
    /// top: place it again now that it's drawn.
    Again,
    /// The preview was just moved: note where it settled (the list tidies
    /// an offset past a block's end into the next block) without letting
    /// that move the source back.
    Settle,
}

/// Dragging one of the editor's scroll bars: which one, and where on the
/// thumb it was grabbed (pixels from the thumb's start).
#[derive(Clone, Copy)]
struct BarDrag {
    vertical: bool,
    grab: f32,
}

/// The scroll bars' thickness.
const BAR: f32 = 12.0;

impl Editor {
    /// The word or line around byte `at`.
    fn unit_range(&self, unit: super::select::SelectUnit, at: usize) -> std::ops::Range<usize> {
        match unit {
            super::select::SelectUnit::Word => self.buf.word_range(at),
            super::select::SelectUnit::Line => self.buf.line_range(self.buf.line_of(at)),
        }
    }

    pub fn new(text: String, cx: &mut Context<Reader>) -> Self {
        Self {
            buf: EditBuffer::new(text),
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            area: Rc::new(Cell::new(None)),
            generation: 0,
            dragging: false,
            unit_drag: None,
            saved_note: None,
            save_failed: false,
            saving: Rc::default(),
            followed: Cell::new(usize::MAX),
            hscroll: Rc::new(Cell::new(0.0)),
            hmax: Rc::new(Cell::new(0.0)),
            widest: Cell::new(None),
            bar_drag: None,
            synced: Cell::new(None),
            lang: None,
            folded: BTreeSet::new(),
            fold_cache: RefCell::new(None),
            rows_cache: RefCell::new(None),
            fold_version: 0,
            json_check: RefCell::new(None),
            follow: false,
            want_focus: Cell::new(false),
            line_total: 0,
            mini_cache: RefCell::new(None),
            mini_drag: false,
        }
    }

    /// The minimap's width: text and data files have one, Markdown (with its
    /// preview beside it) doesn't.
    fn minimap_w(&self) -> f32 {
        if self.lang.is_some() {
            super::minimap::WIDTH
        } else {
            0.0
        }
    }

    /// The minimap's bands for a view `height` pixels tall.
    fn mini_bands(height: f32) -> usize {
        (height / super::minimap::ROW).max(1.0) as usize
    }

    /// The minimap's bars for `bands` bands, worked out again only after an
    /// edit, a fold or a resize.
    fn mini_bars(&self, bands: usize) -> Rc<Vec<super::minimap::Bar>> {
        if let Some((generation, version, b, bars)) = self.mini_cache.borrow().as_ref()
            && *generation == self.generation
            && *version == self.fold_version
            && *b == bands
        {
            return bars.clone();
        }
        let lang = self.lang.unwrap_or(Lang::Plain);
        let rows = self.row_count();
        let bars: Vec<super::minimap::Bar> = super::minimap::sample(rows, bands)
            .into_iter()
            .enumerate()
            .flat_map(|(band, row)| {
                super::minimap::bars(lang, self.buf.line(self.line_at_row(row)), band)
            })
            .collect();
        let bars = Rc::new(bars);
        *self.mini_cache.borrow_mut() =
            Some((self.generation, self.fold_version, bands, bars.clone()));
        bars
    }

    /// Scroll so the row under minimap point `y` (pixels from its top) is in
    /// the middle of the view.
    fn mini_jump(&self, y: f32) {
        let Some(area) = self.area.get() else { return };
        let view = f32::from(area.size.height);
        let bands = Self::mini_bands(view);
        let row = super::minimap::row_at(self.row_count(), bands, y);
        let lh = self.line_h();
        let h = self.scroll.0.borrow().base_handle.clone();
        let max = f32::from(h.max_offset().height);
        let to = (row as f32 * lh - view / 2.0).clamp(0.0, max.max(0.0));
        h.set_offset(point(h.offset().x, px(-to)));
    }

    /// An editor for a data or text file in `lang`, with nothing beside it.
    pub fn for_code(text: String, lang: Lang, cx: &mut Context<Reader>) -> Self {
        let mut e = Self::new(text, cx);
        e.lang = Some(lang);
        e.line_total = e.buf.line_count();
        e.want_focus.set(true);
        e
    }

    /// The line numbers' column, with room for the fold arrows in JSON.
    fn gutter(&self) -> f32 {
        if self.lang == Some(Lang::Json) {
            GUTTER + FOLD_W
        } else {
            GUTTER
        }
    }

    /// JSON's fold ranges for the text as it is now.
    fn folds(&self) -> Rc<Vec<Fold>> {
        if self.lang != Some(Lang::Json) {
            return Rc::new(Vec::new());
        }
        if let Some((generation, folds)) = self.fold_cache.borrow().as_ref()
            && *generation == self.generation
        {
            return folds.clone();
        }
        let folds = Rc::new(kitab_md::code::json_folds(self.buf.text()));
        *self.fold_cache.borrow_mut() = Some((self.generation, folds.clone()));
        folds
    }

    /// The lines that show, while something is folded.
    fn rows(&self) -> Option<Rc<Vec<usize>>> {
        if self.folded.is_empty() {
            return None;
        }
        if let Some((generation, version, rows)) = self.rows_cache.borrow().as_ref()
            && *generation == self.generation
            && *version == self.fold_version
        {
            return Some(rows.clone());
        }
        let rows = Rc::new(super::folding::visible_lines(
            self.buf.line_count(),
            &self.folds(),
            &self.folded,
        ));
        *self.rows_cache.borrow_mut() = Some((self.generation, self.fold_version, rows.clone()));
        Some(rows)
    }

    /// How many rows the list draws.
    fn row_count(&self) -> usize {
        self.rows().map_or(self.buf.line_count(), |r| r.len())
    }

    /// The line drawn in `row`.
    fn line_at_row(&self, row: usize) -> usize {
        match self.rows() {
            Some(r) => r
                .get(row)
                .copied()
                .unwrap_or(self.buf.line_count().saturating_sub(1)),
            None => row,
        }
    }

    /// The row that shows `line` (or the fold hiding it).
    fn row_of_line(&self, line: usize) -> usize {
        match self.rows() {
            Some(r) => super::folding::row_of(&r, line),
            None => line,
        }
    }

    /// Select `start..end` (a find hit), opening any fold over it, and
    /// bring it into view.
    pub(super) fn select_and_show(&mut self, start: usize, end: usize) {
        self.buf.click(start, false);
        self.buf.click(end, true);
        let line = self.buf.line_of(start);
        self.show_line(line);
        self.reveal(line);
    }

    /// Scroll by (`dy`, `dx`) pixels, down and right positive, within the
    /// text (middle-click scrolling).
    pub(super) fn scroll_by(&self, dy: f32, dx: f32) {
        if dy != 0.0 {
            let h = self.scroll.0.borrow().base_handle.clone();
            let max = f32::from(h.max_offset().height).max(0.0);
            let to = (-f32::from(h.offset().y) + dy).clamp(0.0, max);
            h.set_offset(point(h.offset().x, px(-to)));
        }
        if dx != 0.0 {
            self.hscroll
                .set((self.hscroll.get() + dx).clamp(0.0, self.hmax.get()));
        }
    }

    /// The caret after the last line and that line in view, scrolled by
    /// the list as it next lays out (it may have just grown: a log
    /// followed).
    pub(super) fn follow_end(&mut self) {
        let end = self.buf.text().len();
        self.buf.click(end, false);
        let last = self.buf.line_count().saturating_sub(1);
        self.show_line(last);
        self.scroll
            .scroll_to_item(self.row_of_line(last), ScrollStrategy::Bottom);
    }

    /// Show `line` at the top (the editor just opened there).
    pub(super) fn scroll_to_line(&self, line: usize) {
        self.scroll
            .scroll_to_item(self.row_of_line(line), ScrollStrategy::Top);
    }

    /// Open or close the fold starting on `line`.
    pub(super) fn toggle_fold(&mut self, line: usize) {
        if super::folding::starting_at(&self.folds(), line).is_none() {
            return;
        }
        if !self.folded.remove(&line) {
            self.folded.insert(line);
            // The caret can't stay on a line that hides.
            let caret = self.buf.line_of(self.buf.head);
            if super::folding::hiding(&self.folds(), &self.folded, caret).is_some() {
                let at = self.buf.line_range(line).end;
                self.buf.click(at, false);
            }
        }
        self.fold_version += 1;
    }

    /// Close every fold (JSON): only the outermost lines show.
    pub(super) fn fold_all(&mut self) {
        self.folded = self.folds().iter().map(|f| f.start).collect();
        let caret = self.buf.line_of(self.buf.head);
        if super::folding::hiding(&self.folds(), &self.folded, caret).is_some() {
            self.buf.click(0, false);
        }
        self.fold_version += 1;
    }

    /// Open every fold.
    pub(super) fn unfold_all(&mut self) {
        self.folded.clear();
        self.fold_version += 1;
    }

    /// Whether the text has anything to fold (JSON with nested lines).
    pub(super) fn can_fold(&self) -> bool {
        !self.folds().is_empty()
    }

    /// Open every fold that hides `line` (the caret went there).
    fn show_line(&mut self, line: usize) {
        let folds = self.folds();
        let mut changed = false;
        while let Some(f) = super::folding::hiding(&folds, &self.folded, line) {
            self.folded.remove(&f.start);
            changed = true;
        }
        if changed {
            self.fold_version += 1;
        }
    }

    /// Up and down step over folded lines: the caret moved `dir` onto a
    /// hidden line goes on past its fold.
    fn skip_folded(&mut self, dir: isize, select: bool) {
        let folds = self.folds();
        let line = self.buf.line_of(self.buf.head);
        let Some(f) = super::folding::hiding(&folds, &self.folded, line) else {
            return;
        };
        let last = self.buf.line_count().saturating_sub(1);
        let to = if dir > 0 {
            (f.end + 1).min(last)
        } else {
            f.start
        };
        let col = self.buf.head - self.buf.line_range(line).start;
        let r = self.buf.line_range(to);
        let mut at = (r.start + col).min(r.end);
        while !self.buf.text().is_char_boundary(at) {
            at -= 1;
        }
        self.buf.click(at, select);
        // Still hidden (the fold ends the file): open it.
        self.show_line(to);
    }

    /// Where JSON stops being valid (line, column) and why, for the
    /// toolbar and the menu's Go to the error.
    pub(super) fn json_error(&self) -> Option<JsonProblem> {
        if self.lang != Some(Lang::Json) {
            return None;
        }
        if let Some((generation, err)) = *self.json_check.borrow()
            && generation == self.generation
        {
            return err;
        }
        let err = kitab_md::code::json_problem(self.buf.text());
        *self.json_check.borrow_mut() = Some((self.generation, err));
        err
    }

    /// The file changed on disk and nothing here was edited (a log grew):
    /// show the new text, keeping the caret's line.
    pub(super) fn reload(&mut self, text: String) {
        let line = self.buf.line_of(self.buf.head);
        self.buf = EditBuffer::new(text);
        let line = line.min(self.buf.line_count().saturating_sub(1));
        let at = self.buf.line_range(line).start;
        self.buf.click(at, false);
        self.folded.clear();
        self.generation += 1;
        self.fold_version += 1;
    }

    /// The preview re-parsed: its blocks changed under it, which mustn't
    /// scroll the source.
    pub(super) fn preview_changed(&self) {
        self.synced.set(None);
    }

    /// The text column's width on screen: the editor less the line numbers,
    /// the left padding and the vertical scroll bar.
    fn text_width(&self) -> f32 {
        self.area
            .get()
            .map_or(0.0, |a| {
                f32::from(a.size.width) - self.gutter() - PAD - BAR - self.minimap_w()
            })
            .max(0.0)
    }

    /// A line's height as the list lays it out. It can differ from
    /// [`LINE_H`] by a fraction of a pixel (rows snap to whole screen
    /// pixels), which adds up over hundreds of lines; clicks use this so
    /// they land on the line under the pointer all the way down the file.
    /// The list's contents include its padding under the last line
    /// ([`REVEAL_MARGIN`]): left in, every line read a little tall and a
    /// click a few hundred lines down landed on the line above.
    fn line_h(&self) -> f32 {
        let contents = self
            .scroll
            .0
            .borrow()
            .last_item_size
            .map(|s| f32::from(s.contents.height));
        line_height(contents, self.row_count())
    }

    /// Up and down: (how far scrolled, the furthest it goes, the view's
    /// height), in pixels.
    fn v_extent(&self) -> (f32, f32, f32) {
        let h = self.scroll.0.borrow().base_handle.clone();
        (
            -f32::from(h.offset().y),
            f32::from(h.max_offset().height),
            f32::from(h.bounds().size.height),
        )
    }

    /// The scroll bars' tracks: (start on screen, length). The vertical one
    /// runs down the right edge, the horizontal one along the bottom under
    /// the text (not under the line numbers).
    fn track(&self, vertical: bool) -> (f32, f32) {
        let Some(a) = self.area.get() else {
            return (0.0, 0.0);
        };
        if vertical {
            let corner = if self.hmax.get() > 0.0 { BAR } else { 0.0 };
            (f32::from(a.top()), f32::from(a.size.height) - corner)
        } else {
            (
                f32::from(a.left()) + self.gutter(),
                f32::from(a.size.width) - self.gutter() - BAR - self.minimap_w(),
            )
        }
    }

    /// A thumb's (length, start along the track) for scroll position `at`
    /// of `max`, with `view` pixels showing.
    fn thumb(at: f32, max: f32, view: f32, track: f32) -> (f32, f32) {
        let len = (track * view / (view + max).max(1.0)).clamp(track.min(28.0), track);
        let start = if max > 0.0 {
            (track - len) * (at / max).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (len, start)
    }

    /// Scroll so a dragged thumb sits under the pointer.
    fn bar_to(&mut self, drag: BarDrag, p: Point<Pixels>) {
        let (start, track) = self.track(drag.vertical);
        let (at, max, view) = if drag.vertical {
            self.v_extent()
        } else {
            (self.hscroll.get(), self.hmax.get(), self.text_width())
        };
        let (len, _) = Self::thumb(at, max, view, track);
        let along = f32::from(if drag.vertical { p.y } else { p.x }) - start - drag.grab;
        let to = (along / (track - len).max(1.0)).clamp(0.0, 1.0) * max;
        if drag.vertical {
            let h = self.scroll.0.borrow().base_handle.clone();
            h.set_offset(point(h.offset().x, px(-to)));
        } else {
            self.hscroll.set(to);
        }
    }

    /// Bring the caret's line into view by the least scrolling: a line below
    /// the view comes up to its bottom edge, one above it down to its top
    /// (always to the top, moving down past the last visible line jumped a
    /// whole screen).
    fn reveal(&self, line: usize) {
        // Folded lines above count once: work in rows.
        let line = self.row_of_line(line);
        let h = self.scroll.0.borrow().base_handle.clone();
        let lh = self.line_h();
        let top = -f32::from(h.offset().y);
        let line_top = line as f32 * lh;
        if line_top < top {
            self.scroll.scroll_to_item(line, ScrollStrategy::Top);
            return;
        }
        let Some(view) = self.area.get().map(|b| f32::from(b.size.height)) else {
            self.scroll.scroll_to_item(line, ScrollStrategy::Bottom);
            return;
        };
        // Below the view: up to just above the sideways scroll bar, never
        // under it (the list has room below its last line for that).
        let room = view - REVEAL_MARGIN;
        let bottom = line_top + lh;
        if bottom > top + room {
            // Not capped at the last frame's end: a line just added (Enter
            // on the last line) is past it. The list keeps it in range.
            let to = (bottom - room).max(0.0);
            h.set_offset(gpui::point(h.offset().x, px(-to)));
        }
    }

    /// Bumped by every edit.
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    /// The line with the most characters (the editor's font is monospaced),
    /// found again only after an edit.
    fn widest_line(&self) -> usize {
        if let Some((generation, line)) = self.widest.get()
            && generation == self.generation
            && line < self.buf.line_count()
        {
            return line;
        }
        let line = (0..self.buf.line_count())
            .max_by_key(|&i| self.buf.line(i).chars().count())
            .unwrap_or(0);
        self.widest.set(Some((self.generation, line)));
        line
    }
}

/// Where source line `line` (fractional: 2.5 is halfway down the third
/// line) falls in the preview: the block it belongs to and how far through
/// that block's lines, 0 to 1. `lines` holds each block's first source line,
/// in order; `total` is the number of source lines.
fn block_at_line(lines: &[usize], total: usize, line: f32) -> (usize, f32) {
    let Some(&first) = lines.first() else {
        return (0, 0.0);
    };
    if line <= first as f32 {
        return (0, 0.0);
    }
    let ix = lines
        .partition_point(|&l| l as f32 <= line)
        .saturating_sub(1);
    let start = lines[ix] as f32;
    let end = lines
        .get(ix + 1)
        .copied()
        .unwrap_or(total.max(lines[ix] + 1)) as f32;
    let frac = if end > start {
        ((line - start) / (end - start)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (ix, frac)
}

/// The other way: the source line `frac` (0 to 1) of the way through block
/// `ix`'s lines.
fn line_at_block(lines: &[usize], total: usize, ix: usize, frac: f32) -> f32 {
    let Some(&start) = lines.get(ix) else {
        return lines.last().copied().unwrap_or(0) as f32;
    };
    let end = lines.get(ix + 1).copied().unwrap_or(total.max(start + 1));
    start as f32 + end.saturating_sub(start) as f32 * frac.clamp(0.0, 1.0)
}

/// The block the source line `line` belongs to.
fn block_of_line(lines: &[usize], line: usize) -> usize {
    lines.partition_point(|&l| l <= line).saturating_sub(1)
}

/// One line's height from the list's laid-out contents (`None` before the
/// first layout): its lines plus the [`REVEAL_MARGIN`] padding under them.
fn line_height(contents: Option<f32>, lines: usize) -> f32 {
    let count = lines.max(1) as f32;
    contents
        .map(|h| (h - REVEAL_MARGIN) / count)
        .filter(|h| *h > 1.0)
        .unwrap_or(line_px())
}

#[cfg(test)]
mod line_height_tests {
    use super::*;

    #[test]
    fn the_padding_under_the_last_line_is_not_shared_out_to_the_lines() {
        // 400 lines of 22.4 px (snapped rows) and the padding.
        let h = line_height(Some(400.0 * 22.4 + REVEAL_MARGIN), 400);
        assert!((h - 22.4).abs() < 1e-3, "{h}");
        // A click on line 320's middle lands on line 320.
        let y = 320.5 * 22.4;
        assert_eq!((y / h).floor() as usize, 320);
        // Before the first layout: the nominal height.
        assert_eq!(line_height(None, 400), line_px());
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;

    #[test]
    fn each_side_keeps_its_least_width() {
        // 1000 px: 240 each side at least.
        assert_eq!(split_share(0.5, 1000.0), 0.5);
        assert!((split_share(0.05, 1000.0) - 0.24).abs() < 1e-6);
        assert!((split_share(0.99, 1000.0) - 0.76).abs() < 1e-6);
        // Too narrow for both: half each. Before the first layout too.
        assert_eq!(split_share(0.8, 400.0), 0.5);
        assert_eq!(split_share(0.8, 0.0), 0.5);
    }
}

#[cfg(test)]
mod sync_tests {
    use super::*;

    // Blocks start on lines 0, 4 and 10 of a 20-line file.
    const LINES: [usize; 3] = [0, 4, 10];

    #[test]
    fn a_source_line_finds_its_block() {
        assert_eq!(block_at_line(&LINES, 20, 0.0), (0, 0.0));
        assert_eq!(block_at_line(&LINES, 20, 2.0), (0, 0.5));
        assert_eq!(block_at_line(&LINES, 20, 4.0), (1, 0.0));
        assert_eq!(block_at_line(&LINES, 20, 7.0), (1, 0.5));
        assert_eq!(block_at_line(&LINES, 20, 15.0), (2, 0.5));
        assert_eq!(block_at_line(&LINES, 20, 99.0), (2, 1.0));
        // Text before the first block (front matter) is the first block's top.
        assert_eq!(block_at_line(&[3, 8], 10, 1.0), (0, 0.0));
        assert_eq!(block_at_line(&[], 10, 5.0), (0, 0.0));
    }

    #[test]
    fn a_block_finds_its_source_line() {
        assert_eq!(line_at_block(&LINES, 20, 0, 0.5), 2.0);
        assert_eq!(line_at_block(&LINES, 20, 1, 0.5), 7.0);
        assert_eq!(line_at_block(&LINES, 20, 2, 1.0), 20.0);
        assert_eq!(line_at_block(&LINES, 20, 9, 0.0), 10.0);
        // There and back again.
        let (ix, frac) = block_at_line(&LINES, 20, 12.5);
        assert_eq!(line_at_block(&LINES, 20, ix, frac), 12.5);
    }

    #[test]
    fn the_caret_line_finds_its_block() {
        assert_eq!(block_of_line(&LINES, 0), 0);
        assert_eq!(block_of_line(&LINES, 9), 1);
        assert_eq!(block_of_line(&LINES, 10), 2);
        assert_eq!(block_of_line(&LINES, 50), 2);
    }
}

thread_local! {
    /// The editor's share of the width beside the preview: dragged by the
    /// line between them, kept for every tab until Kitab closes.
    static EDIT_SPLIT: Cell<f32> = const { Cell::new(0.5) };
    /// The editor's font, noted each time it draws (Settings can change it),
    /// for measuring lines between draws.
    static EDITOR_FONT: std::cell::RefCell<gpui::SharedString> =
        std::cell::RefCell::new(crate::style::default_code_font().into());
    /// The editor's text size, noted the same way.
    static EDITOR_SIZE: Cell<f32> = const { Cell::new(FONT_SIZE) };
}

/// The editor's text size now, in pixels.
fn font_size() -> f32 {
    EDITOR_SIZE.with(Cell::get)
}

/// A line's height for that size: Markdown's 22 px at 14, in proportion.
fn line_px() -> f32 {
    (font_size() * LINE_H / FONT_SIZE).round()
}

/// Note the font and size the editor draws in: a text or data file's own
/// (Settings › its typography panel), Markdown's the code font at 14.
fn set_editor_type(st: &Style, code: bool) {
    EDITOR_FONT.with(|f| *f.borrow_mut() = if code { st.text_font() } else { st.code_font() });
    let size = if code {
        st.text_size.clamp(
            crate::settings::TEXT_SIZE_MIN,
            crate::settings::TEXT_SIZE_MAX,
        )
    } else {
        FONT_SIZE
    };
    EDITOR_SIZE.with(|c| c.set(size));
}

/// A data file's line in its colours: one run per token, plain between.
fn colour_runs(lang: Lang, text: &str, st: &Style) -> Vec<TextRun> {
    let plain = st.c(|c| c.text);
    let mut out = Vec::new();
    let mut at = 0;
    for t in lang.tokens(text) {
        if t.start < at || t.end > text.len() || t.start >= t.end {
            continue;
        }
        if t.start > at {
            out.push(run(t.start - at, plain));
        }
        out.push(run(
            t.end - t.start,
            super::markdown::token_color(st, t.kind),
        ));
        at = t.end;
    }
    if at < text.len() || out.is_empty() {
        out.push(run(text.len() - at, plain));
    }
    out
}

fn run(len: usize, color: gpui::Hsla) -> TextRun {
    TextRun {
        len,
        font: gpui::font(EDITOR_FONT.with(|f| f.borrow().clone())),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// Tabs show as one space so byte offsets stay put.
fn display(line: &str) -> SharedString {
    SharedString::from(line.replace('\t', " "))
}

/// One save of `text`, the editor's revision `rev`.
async fn run_save(
    this: gpui::WeakEntity<Reader>,
    text: String,
    rev: u64,
    cx: &mut AsyncWindowContext,
) -> bool {
    let mut overwrite = false;
    loop {
        let Ok(Some((path, source))) = this.read_with(cx, |r, _| {
            r.md.as_ref().map(|m| (r.path.clone(), m.source.clone()))
        }) else {
            return false;
        };
        let new = text.clone();
        let outcome = cx
            .background_spawn(async move { write_text(&path, &source, &new, overwrite) })
            .await;
        let result = match outcome {
            Ok(Some(written)) => Ok(written),
            Err(e) => Err(e),
            Ok(None) => {
                let Ok(answer) = this.update_in(cx, |r, window, cx| {
                    let name = r.title().to_string();
                    window.prompt(
                        gpui::PromptLevel::Warning,
                        crate::i18n::tr("This file changed on disk. Save over it?"),
                        Some(&crate::i18n::trf(
                            "{name} was changed by another program. Saving replaces that version.",
                            &[("name", &name)],
                        )),
                        &[
                            crate::i18n::tr("Overwrite"),
                            crate::i18n::tr("Keep editing"),
                        ],
                        cx,
                    )
                }) else {
                    return false;
                };
                if answer.await.ok() != Some(0) {
                    return false;
                }
                overwrite = true;
                continue;
            }
        };
        return this
            .update(cx, |r, cx| r.save_done(rev, result, cx))
            .unwrap_or(false);
    }
}

/// The file's new text (`None`: it already held it) and its time.
type Written = (Option<String>, Option<SystemTime>);

/// Write `new` over the file at `path` (see [`save_text`]). `Ok(None)`: it
/// isn't what was loaded or last saved, and `overwrite` wasn't given.
fn write_text(
    path: &Path,
    source: &str,
    new: &str,
    overwrite: bool,
) -> Result<Option<Written>, String> {
    // An unreadable or missing file is written as before.
    let disk = std::fs::read(path).ok();
    if !overwrite
        && disk
            .as_deref()
            .is_some_and(|d| String::from_utf8_lossy(d) != source)
    {
        return Ok(None);
    }
    let written = match save_text(disk.as_deref(), source, new) {
        None => None,
        Some(_)
            if disk
                .as_deref()
                .is_some_and(|d| std::str::from_utf8(d).is_err()) =>
        {
            return Err(
                crate::i18n::tr("the file isn't UTF-8 text, so saving would damage it").into(),
            );
        }
        Some(out) => {
            let tmp = path.with_extension("kitab-saving");
            if let Err(e) =
                std::fs::write(&tmp, out.as_bytes()).and_then(|_| std::fs::rename(&tmp, path))
            {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.to_string());
            }
            Some(out.into_owned())
        }
    };
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    Ok(Some((written, mtime)))
}

/// What Enter puts in with the caret `col` bytes into `line`: a new line
/// keeping its indent. Markdown continues a list; a data file only its
/// indent, one step deeper after an opening bracket (JSON).
fn enter_text(line: &str, col: usize, code: Option<Lang>) -> String {
    let indent: String = line
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let rest = &line[indent.len()..];
    let marker = ["- [ ] ", "- [x] ", "- ", "* ", "+ "]
        .into_iter()
        .filter(|_| code.is_none())
        .find(|p| rest.starts_with(p));
    let before_caret = &line[..col.min(line.len())];
    let opens = code == Some(Lang::Json) && before_caret.trim_end().ends_with(['{', '[']);
    match marker {
        // Before the item: a plain new line, or its bullet would double.
        Some(p) if col < indent.len() + p.len() => "\n".into(),
        Some(p) if rest.trim() != p.trim() => {
            let p = if p.starts_with("- [") { "- [ ] " } else { p };
            format!("\n{indent}{p}")
        }
        _ if opens => format!("\n{indent}  "),
        _ => format!("\n{indent}"),
    }
}

impl Reader {
    pub fn is_editing(&self) -> bool {
        self.md.as_ref().is_some_and(|m| m.edit.is_some())
    }

    /// Unsaved Markdown edits, form fields filled in, or the PDF's own
    /// annotations taken out or given new text: they live only in the open document until
    /// Save, so closing asks first. (New marks are kept in the library as
    /// they're drawn, so closing doesn't lose them.)
    pub fn has_unsaved_edits(&self) -> bool {
        self.md
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .is_some_and(|e| e.buf.dirty)
            || self.unsaved_fields() > 0
            || self.form.typing.is_some()
            || (self.is_pdf()
                && (!self.markup.deleted.is_empty() || !self.markup.retexted.is_empty()))
            // Private reading keeps new marks only on screen: Save writes
            // them into the PDF, so closing asks.
            || (self.is_pdf()
                && crate::library::private()
                && self.markup.marks.iter().any(|p| p.id.is_none()))
    }

    /// Save what the close prompt asked about: the Markdown, or the PDF's
    /// marks and form. True when it is safe to close.
    pub fn save_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        if self.is_pdf() {
            // The PDF's save runs on; the window waits on `markup_saving`.
            self.save_marks(cx);
            Task::ready(true)
        } else {
            self.save_markdown(window, cx)
        }
    }

    /// Ctrl+E: open the editor beside the preview, or close it.
    pub fn toggle_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_text_book() {
            self.start_text_edit(cx);
            return;
        }
        let Some(md) = self.md.as_mut() else { return };
        if md.edit.as_ref().is_some_and(|e| e.lang.is_some()) {
            if md.from_book {
                self.done_editing(window, cx);
            }
            return;
        }
        if md.edit.is_some() {
            self.done_editing(window, cx);
            return;
        }
        let mut editor = Editor::new(to_lf(&md.source), cx);
        // Start at the block on screen.
        let block = self.list.logical_scroll_top().item_ix;
        if let Some(line) = md.block_lines.get(block) {
            let at = editor.buf.offset_at(*line, 0);
            editor.buf.click(at, false);
            editor.scroll.scroll_to_item(*line, ScrollStrategy::Top);
        }
        window.focus(&editor.focus);
        md.edit = Some(editor);
        cx.notify();
    }

    /// Done: close the editor. Unsaved changes stay in the preview until the
    /// tab closes (which asks); Save keeps them.
    fn done_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_unsaved_edits() {
            let answer = window.prompt(
                gpui::PromptLevel::Warning,
                crate::i18n::tr("Save your changes?"),
                Some(crate::i18n::tr(
                    "Your edits to this file are not saved yet.",
                )),
                &[
                    crate::i18n::tr("Save"),
                    crate::i18n::tr("Don't save"),
                    crate::i18n::tr("Keep editing"),
                ],
                cx,
            );
            cx.spawn_in(window, async move |this, cx| {
                let choice = answer.await.ok();
                let _ = this.update_in(cx, |r, window, cx| match choice {
                    Some(0) => {
                        // Closed only once the file holds the text.
                        let saved = r.save_markdown(window, cx);
                        cx.spawn_in(window, async move |this, cx| {
                            if saved.await {
                                let _ = this.update_in(cx, |r, window, cx| {
                                    r.close_editor(window, cx);
                                });
                            }
                        })
                        .detach();
                    }
                    Some(1) => {
                        r.revert_edits(cx);
                        r.close_editor(window, cx);
                    }
                    _ => {}
                });
            })
            .detach();
            return;
        }
        self.close_editor(window, cx);
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.md.as_ref().is_some_and(|m| m.from_book) {
            // A text file opened as a book: back to the book.
            self.back_to_book(cx);
            window.focus(&self.focus);
            return;
        }
        if let Some(md) = self.md.as_mut() {
            md.edit = None;
        }
        window.focus(&self.focus);
        cx.notify();
    }

    /// Throw the edits away: re-parse the text as it was loaded or last saved.
    fn revert_edits(&mut self, cx: &mut Context<Self>) {
        let Some(md) = self.md.as_ref() else { return };
        let source = to_lf(&md.source);
        self.reparse(source, cx);
    }

    /// Ctrl+S: write the file off the UI thread (temp file, then rename),
    /// asking first when it changed on disk.
    /// True when the file holds all of the editor's text.
    pub fn save_markdown(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return Task::ready(true);
        };
        let text = edit.buf.text().to_string();
        let rev = edit.buf.revision();
        let saving = edit.saving.clone();
        cx.spawn_in(window, async move |this, cx| {
            while saving.get() {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            saving.set(true);
            let saved = run_save(this, text, rev, cx).await;
            saving.set(false);
            saved
        })
    }

    /// A save finished: say so, or why not.
    fn save_done(
        &mut self,
        rev: u64,
        result: Result<Written, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(md) = self.md.as_mut() else {
            return result.is_ok();
        };
        let failed = result.is_err();
        let mut safe = !failed;
        let note = match result {
            Ok((written, mtime)) => {
                if let Some(written) = written {
                    self.file_size = Some(written.len() as u64);
                    md.source = written.into();
                }
                // A live-reload read from before the save is now out of date.
                md.mtime = mtime;
                if let Some(e) = md.edit.as_mut() {
                    e.buf.mark_saved(rev);
                    safe = !e.buf.dirty;
                }
                crate::i18n::tr("Saved").to_string()
            }
            Err(e) => crate::i18n::trf("Couldn't save: {error}", &[("error", &e)]),
        };
        if let Some(e) = md.edit.as_mut() {
            e.saved_note = Some(note.into());
            e.save_failed = failed;
        }
        cx.emit(ReaderEvent::PageChanged);
        cx.notify();
        // The note fades after a few seconds.
        let timer = cx.background_executor().timer(Duration::from_secs(3));
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |r, cx| {
                if let Some(e) = r.md.as_mut().and_then(|m| m.edit.as_mut())
                    && !e.save_failed
                {
                    e.saved_note = None;
                    cx.notify();
                }
            });
        })
        .detach();
        safe
    }

    /// Select all: the editor's text when there is an editor (focusing it),
    /// else the whole document's text as the view selects it.
    pub fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) {
            window.focus(&edit.focus);
            edit.buf.select_all();
            cx.notify();
            return;
        }
        if self.md.is_some() {
            self.md_select_all(cx);
        } else {
            self.pages_select_all(cx);
        }
    }

    /// Whether the right click at `p` was in the editor: anywhere in a data
    /// file's tab, or over the source while editing Markdown.
    pub fn editor_menu_at(&self, p: Point<Pixels>) -> bool {
        let Some(edit) = self.md.as_ref().and_then(|m| m.edit.as_ref()) else {
            return false;
        };
        edit.lang.is_some() || edit.area.get().is_some_and(|a| a.contains(&p))
    }

    /// The editor's Copy (its menu): the selected text.
    pub fn editor_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        window.focus(&edit.focus);
        if edit.buf.has_selection() {
            let text = edit.buf.selected_text().to_string();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    /// The editor's Undo and Redo (its menu).
    pub fn editor_undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        window.focus(&edit.focus);
        let changed = if redo {
            edit.buf.redo()
        } else {
            edit.buf.undo()
        };
        if changed {
            self.edited(cx);
        }
    }

    /// Fold or unfold everything (JSON, from the editor's menu).
    pub fn editor_fold_all(&mut self, fold: bool, cx: &mut Context<Self>) {
        if let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) {
            if fold {
                edit.fold_all();
            } else {
                edit.unfold_all();
            }
            let line = edit.buf.line_of(edit.buf.head);
            edit.reveal(line);
            cx.notify();
        }
    }

    /// Back to book, from the editor's menu.
    pub fn editor_back_to_book(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.md.as_ref().is_some_and(|m| m.from_book) {
            self.done_editing(window, cx);
        }
    }

    /// Ctrl+X with the focus outside the editor: the editor's selection.
    pub fn editor_cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        window.focus(&edit.focus);
        if edit.buf.has_selection() {
            let text = edit.buf.selected_text().to_string();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            edit.buf.replace(None, "", false);
            self.edited(cx);
        }
    }

    /// Ctrl+V with the focus outside the editor: into the editor at its caret.
    pub fn editor_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        window.focus(&edit.focus);
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            edit.buf.replace(None, &text.replace("\r\n", "\n"), false);
            self.edited(cx);
        }
    }

    /// After an edit: keep the caret in view and re-parse the preview soon.
    pub(super) fn edited(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let line = edit.buf.line_of(edit.buf.head);
        if edit.buf.line_count() != edit.line_total {
            edit.line_total = edit.buf.line_count();
            if !edit.folded.is_empty() {
                edit.folded.clear();
                edit.fold_version += 1;
            }
        }
        edit.show_line(line);
        edit.reveal(line);
        if edit.save_failed {
            edit.save_failed = false;
            edit.saved_note = None;
        }
        edit.generation += 1;
        let generation = edit.generation;
        cx.emit(ReaderEvent::PageChanged);
        cx.notify();
        let timer = cx.background_executor().timer(REPARSE_AFTER);
        cx.spawn(async move |this, cx| {
            timer.await;
            // The text is copied once typing pauses, not on every key.
            let _ = this.update(cx, |r, cx| {
                let text =
                    r.md.as_ref()
                        .and_then(|m| m.edit.as_ref())
                        .filter(|e| e.generation == generation)
                        .map(|e| e.buf.text().to_string());
                if let Some(text) = text {
                    r.reparse(text, cx);
                }
            });
        })
        .detach();
    }

    /// Parse `text` off the UI thread and show it in the preview.
    fn reparse(&mut self, text: String, cx: &mut Context<Self>) {
        let syntax = kitab_md::Syntax::from_path(&self.path);
        let code = self
            .md
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .and_then(|e| e.lang);
        let dir = self.path.parent().map(std::path::Path::to_path_buf);
        cx.spawn(async move |this, cx| {
            let parsed = cx
                .background_spawn(async move {
                    let doc = match code {
                        Some(lang) => super::markdown::code_doc(lang, &text),
                        None => {
                            let mut doc = syntax.parse(&text);
                            if let Some(dir) = &dir {
                                super::vault::resolve(&mut doc, dir);
                            }
                            doc
                        }
                    };
                    let lines = super::markdown::block_lines(&text, &doc);
                    (doc, lines)
                })
                .await;
            let _ = this.update(cx, |r, cx| r.show_parsed(parsed.0, parsed.1, cx));
        })
        .detach();
    }

    /// Keyboard: movement, deletion, Enter and Tab, and the Ctrl shortcuts.
    /// Printable text arrives through the input handler (IMEs too).
    fn on_editor_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let k = &e.keystroke;
        let m = &k.modifiers;
        let (shift, word) = (m.shift, m.control || m.alt);
        // The command key: Cmd on a Mac, Ctrl elsewhere.
        let cmd = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        let page = (f32::from(edit.area.get().map_or(px(600.0), |b| b.size.height)) / edit.line_h())
            as isize;
        let code = edit.lang;
        let from_book = self.md.as_ref().is_some_and(|m| m.from_book);
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let b = &mut edit.buf;
        let mut changed = false;
        // Up and down step over folded lines.
        let mut step: isize = 0;
        let handled = match k.key.as_str() {
            "left" => {
                b.left(word, shift);
                true
            }
            "right" => {
                b.right(word, shift);
                true
            }
            "up" => {
                b.vertical(-1, shift);
                step = -1;
                true
            }
            "down" => {
                b.vertical(1, shift);
                step = 1;
                true
            }
            "pageup" => {
                b.vertical(-page, shift);
                step = -1;
                true
            }
            "pagedown" => {
                b.vertical(page, shift);
                step = 1;
                true
            }
            "home" => {
                b.home(m.control, shift);
                true
            }
            "end" => {
                b.end(m.control, shift);
                true
            }
            "backspace" => {
                b.backspace(word);
                changed = true;
                true
            }
            "delete" => {
                b.delete(word);
                changed = true;
                true
            }
            "enter" => {
                let line = b.line_of(b.head);
                let col = b.head - b.line_range(line).start;
                let continued = enter_text(b.line(line), col, code);
                b.replace(None, &continued, false);
                changed = true;
                true
            }
            "tab" => {
                let unit = if code == Some(Lang::Json) {
                    "  "
                } else {
                    "    "
                };
                b.replace(None, unit, false);
                changed = true;
                true
            }
            "a" if cmd => {
                b.select_all();
                true
            }
            "c" | "x" if cmd => {
                if b.has_selection() {
                    let text = b.selected_text().to_string();
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    if k.key == "x" {
                        b.replace(None, "", false);
                        changed = true;
                    }
                }
                true
            }
            "v" if cmd => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    b.replace(None, &text.replace("\r\n", "\n"), false);
                    changed = true;
                }
                true
            }
            "z" if cmd && !shift => {
                changed = b.undo();
                true
            }
            "y" if cmd => {
                changed = b.redo();
                true
            }
            "z" if cmd && shift => {
                changed = b.redo();
                true
            }
            "s" if cmd => {
                self.save_markdown(window, cx).detach();
                cx.stop_propagation();
                return;
            }
            // A data file stays open in its editor; a text book goes back.
            "escape" if code.is_some() && !from_book => false,
            "escape" => {
                self.done_editing(window, cx);
                cx.stop_propagation();
                return;
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
            if changed {
                self.edited(cx);
            } else if let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) {
                if step != 0 {
                    edit.skip_folded(step, shift);
                }
                let line = edit.buf.line_of(edit.buf.head);
                edit.show_line(line);
                edit.reveal(line);
                cx.notify();
            }
        }
    }

    /// The offset under a window point (clicks and drags).
    fn offset_at_point(&self, p: Point<Pixels>, window: &mut Window) -> Option<usize> {
        let edit = self.md.as_ref()?.edit.as_ref()?;
        let area = edit.area.get()?;
        let scroll_y = f32::from(edit.scroll.0.borrow().base_handle.offset().y);
        let y = f32::from(p.y - area.origin.y) - scroll_y;
        let row =
            ((y / edit.line_h()).floor().max(0.0) as usize).min(edit.row_count().saturating_sub(1));
        let line = edit.line_at_row(row).min(edit.buf.line_count() - 1);
        // Long lines scroll sideways: count the scroll in.
        let x = f32::from(p.x - area.origin.x) - edit.gutter() - PAD + edit.hscroll.get();
        let text = edit.buf.line(line);
        let shaped = window.text_system().shape_line(
            display(text),
            px(font_size()),
            &[run(text.len(), gpui::black())],
            None,
        );
        let col_byte = shaped.closest_index_for_x(px(x.max(0.0)));
        Some(edit.buf.line_range(line).start + col_byte.min(text.len()))
    }

    fn editor_mouse_down(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.offset_at_point(e.position, window) else {
            return;
        };
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        window.focus(&edit.focus);
        let unit = match e.click_count {
            2 => Some(super::select::SelectUnit::Word),
            n if n >= 3 => Some(super::select::SelectUnit::Line),
            _ => None,
        };
        match unit {
            Some(unit) => {
                let r = edit.unit_range(unit, at);
                edit.buf.click(r.start, false);
                edit.buf.click(r.end, true);
                // Held and dragged, it grows by words or lines.
                edit.unit_drag = Some((unit, (r.start, r.end)));
            }
            None => {
                edit.buf.click(at, e.modifiers.shift);
                edit.unit_drag = None;
            }
        }
        edit.dragging = true;
        cx.notify();
    }

    /// The left button comes up: a drag (selection or scroll bar) ends.
    pub(super) fn editor_mouse_up(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.md.as_mut().and_then(|m| m.edit.as_mut()) {
            e.dragging = false;
            e.mini_drag = false;
            if e.bar_drag.take().is_some() {
                cx.notify();
            }
        }
    }

    /// The pointer moves anywhere over the tab: extend a drag selection, or
    /// move a scroll bar thumb. Called from the reader, so a drag keeps
    /// going when the pointer leaves the editor.
    pub(super) fn editor_mouse_move(
        &mut self,
        e: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        if !edit.dragging && edit.bar_drag.is_none() && !edit.mini_drag {
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            edit.dragging = false;
            edit.bar_drag = None;
            edit.mini_drag = false;
            cx.notify();
            return;
        }
        if edit.mini_drag {
            if let Some(area) = edit.area.get() {
                edit.mini_jump(f32::from(e.position.y - area.origin.y));
            }
            cx.notify();
            return;
        }
        if let Some(drag) = edit.bar_drag {
            edit.bar_to(drag, e.position);
            cx.notify();
            return;
        }
        if let Some(at) = self.offset_at_point(e.position, window)
            && let Some(edit) = self.md.as_mut().and_then(|m| m.edit.as_mut())
        {
            match edit.unit_drag {
                Some((unit, first)) => {
                    let r = edit.unit_range(unit, at);
                    let (a, h) = super::select::grow_by_unit(first, (r.start, r.end));
                    edit.buf.click(a, false);
                    edit.buf.click(h, true);
                }
                None => edit.buf.click(at, true),
            }
            cx.notify();
        }
    }

    /// Keep the preview level with the source, and the source with the
    /// preview: whichever scrolled since the last frame leads, and the other
    /// shows the same place, matched by source line through the blocks'
    /// first lines. At either end both are at that end. Runs as the tab
    /// draws, before either list lays out, so both move in the same frame.
    fn sync_panes(&self, edit: &Editor) {
        let Some(md) = self.md.as_ref() else { return };
        let lines = &md.block_lines;
        let count = md.doc.blocks.len();
        let (eo, emax, eview) = edit.v_extent();
        if lines.is_empty() || count == 0 || eview < 1.0 {
            return;
        }
        let total = edit.buf.line_count();
        let line_h = edit.line_h();
        let top = self.list.logical_scroll_top();
        let now = Synced {
            editor: eo,
            block: top.item_ix,
            offset: f32::from(top.offset_in_item),
            next: Next::Watch,
        };
        let Some(last) = edit.synced.get() else {
            edit.synced.set(Some(now));
            return;
        };
        let editor_moved = (eo - last.editor).abs() > 0.5;
        let preview_moved = now.block != last.block || (now.offset - last.offset).abs() > 0.5;
        if editor_moved || last.next == Next::Again {
            // The source leads.
            let (block, offset, exact) = if emax > 0.0 && eo >= emax - 0.5 {
                // At its end: the preview's end too.
                (count, 0.0, true)
            } else {
                let (b, frac) = block_at_line(lines, total, eo / line_h);
                match self.list.bounds_for_item(b) {
                    Some(bounds) => (b, frac * f32::from(bounds.size.height), true),
                    None => (b, 0.0, frac == 0.0),
                }
            };
            self.list.scroll_to(ListOffset {
                item_ix: block,
                offset_in_item: px(offset),
            });
            edit.synced.set(Some(Synced {
                editor: eo,
                block,
                offset,
                next: if exact { Next::Settle } else { Next::Again },
            }));
        } else if preview_moved && last.next != Next::Settle {
            // The preview leads.
            let at_end = {
                let max = f32::from(self.list.max_offset_for_scrollbar().height);
                max > 0.0 && -f32::from(self.list.scroll_px_offset_for_scrollbar().y) >= max - 0.5
            };
            let to = if at_end {
                emax
            } else {
                let frac = self
                    .list
                    .bounds_for_item(now.block)
                    .map(|b| f32::from(b.size.height))
                    .filter(|h| *h > 1.0)
                    .map_or(0.0, |h| now.offset / h);
                line_at_block(lines, total, now.block, frac) * line_h
            }
            .clamp(0.0, emax.max(0.0));
            let h = edit.scroll.0.borrow().base_handle.clone();
            h.set_offset(point(h.offset().x, px(-to)));
            edit.synced.set(Some(Synced { editor: to, ..now }));
        } else {
            edit.synced.set(Some(now));
        }
    }

    /// A click on block `ix` of the preview: the source's caret goes to the
    /// block's first line, and the source scrolls it to the middle if it's
    /// out of view. The preview stays where it was clicked.
    pub(super) fn caret_to_block(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(md) = self.md.as_mut() else { return };
        let Some(&line) = md.block_lines.get(ix) else {
            return;
        };
        let Some(edit) = md.edit.as_mut() else { return };
        let line = line.min(edit.buf.line_count().saturating_sub(1));
        let at = edit.buf.offset_at(line, 0);
        edit.buf.click(at, false);
        let (top, max, view) = edit.v_extent();
        let h = edit.line_h();
        let y = line as f32 * h;
        if y < top || y + h > top + view {
            let to = (y - (view - h) / 2.0).clamp(0.0, max.max(0.0));
            let handle = edit.scroll.0.borrow().base_handle.clone();
            handle.set_offset(point(handle.offset().x, px(-to)));
        }
        // The source moved because of the preview: note where both are,
        // without the preview following it back.
        edit.preview_changed();
        cx.notify();
    }

    /// The preview block holding the caret's line, while editing: the
    /// preview shades it as the editor shades the line.
    pub(super) fn caret_block(&self) -> Option<usize> {
        let md = self.md.as_ref()?;
        let edit = md.edit.as_ref()?;
        let line = edit.buf.line_of(edit.buf.head);
        Some(block_of_line(&md.block_lines, line))
    }

    /// Lines `range` of the editor, with the selection and the caret.
    /// The rows `range` of the editor (rows, not lines: folded lines don't
    /// draw). A data file's lines are coloured, and JSON's folds get arrows.
    fn editor_rows(
        &self,
        range: Range<usize>,
        this: gpui::Entity<Reader>,
        window: &mut Window,
        cx: &App,
    ) -> Vec<AnyElement> {
        let st = Style::get(cx);
        let code = self
            .md
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .is_some_and(|e| e.lang.is_some());
        set_editor_type(st, code);
        let Some(edit) = self.md.as_ref().and_then(|m| m.edit.as_ref()) else {
            return Vec::new();
        };
        let focused = edit.focus.is_focused(window);
        let sel = edit.buf.selection();
        let caret_line = edit.buf.line_of(edit.buf.head);
        let text_color = st.c(|c| c.text);
        let folds = edit.folds();
        let gutter = edit.gutter();
        let json = edit.lang == Some(Lang::Json);
        // Where the JSON breaks: that line is tinted and the spot underlined.
        let bad = edit.json_error();
        let bad_color = st.c(|c| c.bad);
        range
            .map(|row| {
                let ix = edit.line_at_row(row);
                let r = edit.buf.line_range(ix);
                let text = edit.buf.line(ix);
                let runs = match edit.lang {
                    Some(lang) if lang != Lang::Plain => colour_runs(lang, text, st),
                    _ => vec![run(text.len(), text_color)],
                };
                let shaped = window.text_system().shape_line(
                    display(text),
                    px(font_size()),
                    &[run(text.len(), text_color)],
                    None,
                );
                // Text positions, less the sideways scroll.
                let hs = edit.hscroll.get();
                let x_of = |byte: usize| f32::from(shaped.x_for_index(byte.min(text.len()))) - hs;
                let folded = edit.folded.contains(&ix);
                // Selection on this line (and on the lines a fold hides).
                let last = if folded {
                    super::folding::starting_at(&folds, ix)
                        .map_or(r.end, |f| edit.buf.line_range(f.end).end)
                } else {
                    r.end
                };
                let sel_box = (sel.start < last + 1 && sel.end > r.start && sel.start != sel.end)
                    .then(|| {
                        let a = sel.start.max(r.start) - r.start;
                        let b = sel.end.min(r.end) - r.start;
                        let (x0, mut x1) = (x_of(a), x_of(b));
                        if sel.end > r.end {
                            x1 += 6.0; // the newline is selected too
                        }
                        div()
                            .absolute()
                            .top_0()
                            .left(px(PAD + x0))
                            .w(px((x1 - x0).max(2.0)))
                            .h(px(line_px()))
                            .bg(st.c(|c| c.accent).opacity(0.28))
                    });
                let caret = (ix == caret_line && focused).then(|| {
                    let x = x_of(edit.buf.head - r.start);
                    div()
                        .absolute()
                        .top(px(3.0))
                        .left(px(PAD + x))
                        .w(px(2.0))
                        .h(px(line_px() - 6.0))
                        .bg(st.c(|c| c.accent))
                });
                let marked = edit
                    .buf
                    .marked
                    .clone()
                    .filter(|m| m.start >= r.start && m.end <= r.end)
                    .map(|m| {
                        let (x0, x1) = (x_of(m.start - r.start), x_of(m.end - r.start));
                        div()
                            .absolute()
                            .bottom(px(3.0))
                            .left(px(PAD + x0))
                            .w(px((x1 - x0).max(2.0)))
                            .h(px(1.0))
                            .bg(st.c(|c| c.accent))
                    });
                let on_bad = bad.is_some_and(|(l, _, _)| l == ix + 1);
                let squiggle = bad.filter(|_| on_bad).map(|(_, col, _)| {
                    let at = text
                        .char_indices()
                        .nth(col.saturating_sub(1))
                        .map_or(text.len(), |(b, _)| b);
                    let end = at
                        + text[at..]
                            .find(|c: char| c.is_whitespace() || ",:{}[]".contains(c))
                            .map_or(text.len() - at, |n| n.max(1));
                    let (x0, x1) = (x_of(at), x_of(end));
                    div()
                        .absolute()
                        .bottom(px(2.0))
                        .left(px(PAD + x0))
                        .w(px((x1 - x0).max(8.0)))
                        .h(px(2.0))
                        .rounded_full()
                        .bg(bad_color)
                });
                // A closed fold: "…" after its first line; a click opens it.
                let ellipsis = folded.then(|| {
                    let this = this.clone();
                    div()
                        .id(("fold-more", ix))
                        .absolute()
                        .top(px(4.0))
                        .left(px(PAD + x_of(text.len()) + 6.0))
                        .h(px(line_px() - 8.0))
                        .px(px(6.0))
                        .flex()
                        .items_center()
                        .rounded(px(4.0))
                        .bg(st.c(|c| c.raised))
                        .text_size(px(11.0))
                        .text_color(st.c(|c| c.muted))
                        .cursor_pointer()
                        .child("\u{2026}")
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            this.update(cx, |r, cx| r.toggle_fold_at(ix, cx));
                        })
                });
                // The arrow beside a line that opens a fold.
                let arrow =
                    (json && super::folding::starting_at(&folds, ix).is_some()).then(|| {
                        let this = this.clone();
                        div()
                            .id(("fold", ix))
                            .size(px(FOLD_W))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .cursor_pointer()
                            .hover(|d| d.bg(st.c(|c| c.hover)))
                            .tip(if folded {
                                crate::i18n::tr("Expand")
                            } else {
                                crate::i18n::tr("Collapse")
                            })
                            .child(
                                svg()
                                    .path(icon(if folded {
                                        "chevron-right"
                                    } else {
                                        "chevron-down"
                                    }))
                                    .size(px(12.0))
                                    .text_color(st.c(|c| c.muted)),
                            )
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                this.update(cx, |r, cx| r.toggle_fold_at(ix, cx));
                            })
                    });
                div()
                    .h(px(line_px()))
                    .w_full()
                    .flex()
                    // Room on the right for the scroll bar, which is drawn over
                    // the lines, and the minimap (text and data files): the
                    // text column ends where `text_width` says it does.
                    .pr(px(edit.minimap_w() + BAR))
                    .when(ix == caret_line && focused, |d| {
                        d.bg(st.c(|c| c.hover).opacity(0.6))
                    })
                    .when(on_bad, |d| d.bg(bad_color.opacity(0.12)))
                    // The line number stays put while the text scrolls sideways.
                    .child(
                        div()
                            .w(px(gutter))
                            .h_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .w(px(GUTTER))
                                    .flex_none()
                                    .flex()
                                    .justify_end()
                                    .pr(px(if json { 4.0 } else { 10.0 }))
                                    .text_size(px(12.0))
                                    .text_color(if on_bad {
                                        bad_color
                                    } else if ix == caret_line {
                                        st.c(|c| c.muted)
                                    } else {
                                        st.c(|c| c.ring)
                                    })
                                    .child(format!("{}", ix + 1)),
                            )
                            .children(arrow),
                    )
                    // The text, clipped to its column and moved by the scroll.
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .children(sel_box)
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(px(PAD - hs))
                                    .h(px(line_px()))
                                    .flex()
                                    .items_center()
                                    .whitespace_nowrap()
                                    .font_family(EDITOR_FONT.with(|f| f.borrow().clone()))
                                    .text_size(px(font_size()))
                                    .text_color(text_color)
                                    .child(gpui::StyledText::new(display(text)).with_runs(runs)),
                            )
                            .children(ellipsis)
                            .children(marked)
                            .children(squiggle)
                            .children(caret),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// The editor's scroll bars, where there is somewhere to scroll: down
    /// the right edge, and along the bottom under the text. Drag a thumb, or
    /// click the track to bring the thumb there.
    fn editor_bars(&self, edit: &Editor, st: &Style, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut bars = Vec::new();
        for vertical in [true, false] {
            let (at, max, view) = if vertical {
                edit.v_extent()
            } else {
                (edit.hscroll.get(), edit.hmax.get(), edit.text_width())
            };
            let (_, track) = edit.track(vertical);
            if max < 1.0 || view < 1.0 || track < 1.0 {
                continue;
            }
            let (len, start) = Editor::thumb(at, max, view, track);
            let held = edit.bar_drag.is_some_and(|d| d.vertical == vertical);
            let group: SharedString = if vertical { "md-vbar" } else { "md-hbar" }.into();
            let hover = st.ca(|c| c.text, 0.38);
            let thumb = div()
                .absolute()
                .rounded_full()
                .bg(st.ca(|c| c.text, if held { 0.45 } else { 0.22 }))
                .when(!held, |d| {
                    d.group_hover(group.clone(), move |d| d.bg(hover))
                })
                .map(|d| {
                    if vertical {
                        d.right(px(3.0)).w(px(6.0)).top(px(start)).h(px(len))
                    } else {
                        d.bottom(px(3.0)).h(px(6.0)).left(px(start)).w(px(len))
                    }
                });
            let bar = div()
                .id(if vertical {
                    "md-editor-vbar"
                } else {
                    "md-editor-hbar"
                })
                .group(group)
                .absolute()
                .cursor_default()
                .map(|d| {
                    if vertical {
                        d.top_0().right_0().w(px(BAR)).h(px(track))
                    } else {
                        d.bottom_0().left(px(GUTTER)).h(px(BAR)).w(px(track))
                    }
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |r, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let Some(edit) = r.md.as_mut().and_then(|m| m.edit.as_mut()) else {
                            return;
                        };
                        let (origin, _) = edit.track(vertical);
                        let along =
                            f32::from(if vertical { e.position.y } else { e.position.x }) - origin;
                        // On the thumb: hold it where it was grabbed. Beside
                        // it: the thumb's middle comes to the pointer.
                        let on_thumb = along >= start && along <= start + len;
                        let drag = BarDrag {
                            vertical,
                            grab: if on_thumb { along - start } else { len / 2.0 },
                        };
                        edit.bar_drag = Some(drag);
                        edit.bar_to(drag, e.position);
                        cx.notify();
                    }),
                )
                .child(thumb);
            bars.push(bar.into_any_element());
        }
        bars
    }

    /// The editor pane: a toolbar, then the lines.
    pub(super) fn editor_view(
        &self,
        st: &Style,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let md = self.md.as_ref()?;
        let edit = md.edit.as_ref()?;
        let from_book = md.from_book;
        let code = edit.lang;
        // A data file has no preview to keep level with.
        if code.is_none() {
            self.sync_panes(edit);
        }
        if edit.want_focus.take() {
            window.focus(&edit.focus);
        }
        set_editor_type(st, code.is_some());
        let count = edit.row_count();
        let json_error = edit.json_error();
        let kind_label = match code {
            Some(lang) => crate::i18n::tr_any(
                super::kinds::file_kind(&self.path).map_or(lang.label(), |k| k.label),
            ),
            None => "",
        };
        let this = cx.entity();
        let list_this = this.clone();
        let area = edit.area.clone();
        let focus = edit.focus.clone();
        let dirty = edit.buf.dirty;
        let note = edit.saved_note.clone();
        let failed = edit.save_failed;
        let (line, col) = {
            let l = edit.buf.line_of(edit.buf.head);
            (
                l + 1,
                edit.buf.text()[edit.buf.line_range(l).start..edit.buf.head]
                    .chars()
                    .count()
                    + 1,
            )
        };
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .h(px(26.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .rounded(px(7.0))
                .text_size(px(12.5))
                .cursor_pointer()
                .when(primary, |b| {
                    b.bg(st.c(|c| c.text)).text_color(st.c(|c| c.bg))
                })
                .when(!primary, |b| {
                    b.bg(st.c(|c| c.raised))
                        .text_color(st.c(|c| c.text))
                        .hover(|b| b.bg(st.hover_bg()))
                })
                .child(label)
        };
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .h(px(40.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(st.c(|c| c.line))
            .bg(st.c(|c| c.panel))
            .child(
                svg()
                    .path(icon(if code.is_some() { "code" } else { "edit" }))
                    .size(px(15.0))
                    .text_color(st.c(|c| c.accent)),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.muted))
                    .child(match (code, dirty) {
                        (Some(_), true) => {
                            crate::i18n::trf("{kind} · unsaved", &[("kind", kind_label)])
                        }
                        (Some(_), false) => kind_label.to_string(),
                        (None, true) => crate::i18n::tr("Editing · unsaved").to_string(),
                        (None, false) => crate::i18n::tr("Editing").to_string(),
                    }),
            )
            // JSON that won't parse: where, so it can be put right (saving
            // still works).
            .children(json_error.map(|(l, c, why)| {
                div()
                    .id("editor-json-error")
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.bad))
                    .tip(crate::i18n::tr("Kitab still saves it as written"))
                    .child(crate::i18n::trf(
                        "Not valid JSON at Ln {line}, Col {col}: {why}",
                        &[
                            ("line", &l.to_string()),
                            ("col", &c.to_string()),
                            ("why", why),
                        ],
                    ))
            }))
            .children(note.map(|n| {
                div()
                    .id("editor-save-note")
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(if failed {
                        st.c(|c| c.bad)
                    } else {
                        st.c(|c| c.ok)
                    })
                    .when(failed, |d| d.tip(n.clone()))
                    .child(n)
            }))
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(st.c(|c| c.faint))
                    .child(crate::i18n::trf(
                        "Ln {line}, Col {col}",
                        &[("line", &line.to_string()), ("col", &col.to_string())],
                    )),
            )
            .child(
                button("md-save", crate::i18n::tr("Save"), false)
                    .tip(crate::i18n::tr("Save  Ctrl+S"))
                    .on_click(cx.listener(|r, _, window, cx| {
                        r.save_markdown(window, cx).detach();
                    })),
            )
            // Markdown goes back to its preview; a text file opened as a book
            // back to the book. A data file has nothing to go back to.
            .when(code.is_none() || from_book, |t| {
                t.child(
                    button(
                        "md-done",
                        if from_book {
                            crate::i18n::tr("Back to book")
                        } else {
                            crate::i18n::tr("Done")
                        },
                        true,
                    )
                    .tip(crate::i18n::tr("Back to reading  Ctrl+E"))
                    .on_click(cx.listener(|r, _, window, cx| r.done_editing(window, cx))),
                )
            });
        // Long lines scroll sideways, up to where the widest one just fits.
        let text_w = edit.text_width();
        let widest = edit.widest_line();
        let widest_w = {
            let text = edit.buf.line(widest);
            f32::from(
                window
                    .text_system()
                    .shape_line(
                        display(text),
                        px(font_size()),
                        &[run(text.len(), gpui::black())],
                        None,
                    )
                    .width,
            )
        };
        let hmax = if edit.area.get().is_some() {
            (widest_w + PAD + 24.0 - text_w).max(0.0)
        } else {
            0.0
        };
        edit.hmax.set(hmax);
        // The view follows the caret sideways when it moves past either
        // edge, once per move (scrolling by hand doesn't pull it back).
        let head = edit.buf.head;
        if edit.followed.get() != head && text_w > 0.0 {
            edit.followed.set(head);
            let l = edit.buf.line_of(head);
            let text = edit.buf.line(l);
            let x = f32::from(
                window
                    .text_system()
                    .shape_line(
                        display(text),
                        px(font_size()),
                        &[run(text.len(), gpui::black())],
                        None,
                    )
                    .x_for_index((head - edit.buf.line_range(l).start).min(text.len())),
            );
            let hs = edit.hscroll.get();
            if x < hs {
                edit.hscroll.set((x - 32.0).max(0.0));
            } else if x > hs + text_w - PAD - 16.0 {
                edit.hscroll.set(x - text_w + PAD + 48.0);
            }
        }
        edit.hscroll.set(edit.hscroll.get().clamp(0.0, hmax));
        let rows_this = list_this.clone();
        let lines = uniform_list("md-editor-lines", count, move |range, window, cx| {
            rows_this
                .read(cx)
                .editor_rows(range, list_this.clone(), window, cx)
        })
        .track_scroll(edit.scroll.clone())
        // Room under the last line, so it can sit above the sideways bar.
        .pb(px(REVEAL_MARGIN))
        // Sideways wheel turns (Shift+wheel) scroll the text sideways (below),
        // never the lines up and down.
        .map(|mut el| {
            el.style().restrict_scroll_to_axis = Some(true);
            el
        })
        .size_full();
        let input_this = this.clone();
        let (hscroll, hmax_cell) = (edit.hscroll.clone(), edit.hmax.clone());
        let bars = self.editor_bars(edit, st, cx);
        let minimap = code.map(|lang| self.minimap_view(edit, lang, st, cx));
        Some(
            div()
                .flex()
                .flex_col()
                .size_full()
                .bg(st.c(|c| c.bg))
                .border_r_1()
                .border_color(st.c(|c| c.line))
                .child(toolbar)
                .child(
                    div()
                        .id("md-editor")
                        .key_context(MD_EDITOR)
                        .track_focus(&focus)
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .cursor_text()
                        .on_key_down(cx.listener(Self::on_editor_key))
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::editor_mouse_down))
                        .on_scroll_wheel(move |e: &gpui::ScrollWheelEvent, window, cx| {
                            let d = e.delta.pixel_delta(px(line_px()));
                            let dx = if d.x != px(0.0) {
                                d.x
                            } else if e.modifiers.shift {
                                d.y
                            } else {
                                return;
                            };
                            let max = hmax_cell.get();
                            if max <= 0.0 {
                                return;
                            }
                            hscroll.set((hscroll.get() - f32::from(dx)).clamp(0.0, max));
                            cx.stop_propagation();
                            window.refresh();
                        })
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|r, _, _, cx| r.editor_mouse_up(cx)),
                        )
                        .child(lines)
                        // Bounds for clicks, and the IME's text input hook.
                        // Pinned to the top left: an absolute box without an
                        // inset sits below the lines, and every click would
                        // land a whole editor height off.
                        .child(
                            canvas(
                                move |bounds, _, _| area.set(Some(bounds)),
                                move |bounds, _, window, cx| {
                                    window.handle_input(
                                        &focus,
                                        ElementInputHandler::new(bounds, input_this.clone()),
                                        cx,
                                    )
                                },
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        )
                        .children(minimap)
                        .children(bars),
                )
                .into_any_element(),
        )
    }
}

impl Reader {
    /// The minimap down the editor's right edge (left of its scroll bar):
    /// the file's lines as bars in their colours and a box around what's in
    /// view. A press or drag there brings that part of the file into view.
    fn minimap_view(
        &self,
        edit: &Editor,
        lang: Lang,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use super::minimap::{self, Bar};
        let view = edit.area.get().map_or(600.0, |a| f32::from(a.size.height));
        let bands = Editor::mini_bands(view);
        let bars: Rc<Vec<Bar>> = edit.mini_bars(bands);
        let rows = edit.row_count();
        let lh = edit.line_h().max(1.0);
        let (scrolled, _, shown) = edit.v_extent();
        let (box_top, box_h) = minimap::view_box(rows, bands, scrolled / lh, shown / lh);
        // Colours now (the theme may change between edits).
        let plain = st.c(|c| c.muted).opacity(0.55);
        let colour = {
            let st = st.clone();
            move |kind: Option<kitab_md::TokenKind>| match kind {
                Some(k) if lang != Lang::Plain => {
                    super::markdown::token_color(&st, k).opacity(0.75)
                }
                _ => plain,
            }
        };
        let colours: Vec<gpui::Hsla> = bars.iter().map(|b| colour(b.kind)).collect();
        let view_fill = st.c(|c| c.text).opacity(0.08);
        let view_edge = st.c(|c| c.line);
        let hbar = if edit.hmax.get() > 0.0 { BAR } else { 0.0 };
        div()
            .id("editor-minimap")
            .absolute()
            .top_0()
            .right(px(BAR))
            .bottom(px(hbar))
            .w(px(minimap::WIDTH))
            .border_l_1()
            .border_color(st.c(|c| c.line))
            .bg(st.c(|c| c.bg))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|r, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(edit) = r.md.as_mut().and_then(|m| m.edit.as_mut())
                        && let Some(area) = edit.area.get()
                    {
                        edit.mini_drag = true;
                        edit.mini_jump(f32::from(e.position.y - area.origin.y));
                        cx.notify();
                    }
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let o = bounds.origin;
                        let w = f32::from(bounds.size.width);
                        window.paint_quad(gpui::fill(
                            Bounds::new(point(o.x, o.y + px(box_top)), size(px(w), px(box_h))),
                            view_fill,
                        ));
                        for (b, c) in bars.iter().zip(colours.iter()) {
                            let x = 6.0 + b.col as f32 * minimap::CHAR;
                            if x >= w {
                                continue;
                            }
                            let len = (b.len as f32 * minimap::CHAR).min(w - x);
                            window.paint_quad(gpui::fill(
                                Bounds::new(
                                    point(o.x + px(x), o.y + px(b.band as f32 * minimap::ROW)),
                                    size(px(len), px(minimap::ROW - 1.0)),
                                ),
                                *c,
                            ));
                        }
                        // The box's top and bottom edges.
                        for y in [box_top, box_top + box_h - 1.0] {
                            window.paint_quad(gpui::fill(
                                Bounds::new(point(o.x, o.y + px(y)), size(px(w), px(1.0))),
                                view_edge,
                            ));
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

/// Neither the editor nor the preview gets narrower than this when the line
/// between them is dragged.
const PANE_MIN: f32 = 240.0;

/// The editor's share of `total` pixels for share `want`: each side keeps at
/// least [`PANE_MIN`] (both get half when there isn't room for that).
fn split_share(want: f32, total: f32) -> f32 {
    if total < PANE_MIN * 2.0 {
        return 0.5;
    }
    let min = PANE_MIN / total;
    want.clamp(min, 1.0 - min)
}

impl Reader {
    /// The editor beside the preview, with the line between them to drag:
    /// the resize cursor over it (and all the way while it's held), a
    /// double-click puts it back in the middle.
    pub(super) fn split_view(
        &self,
        editor: AnyElement,
        preview: AnyElement,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let total = self.split_w.get();
        let share = split_share(EDIT_SPLIT.with(Cell::get), total);
        let held = self.split_drag.is_some();
        let accent = st.c(|c| c.accent);
        let width = self.split_w.clone();
        div()
            .relative()
            .flex()
            .size_full()
            .when(held, |d| d.cursor(gpui::CursorStyle::ResizeColumn))
            .child(
                canvas(
                    move |b, _, _| width.set(f32::from(b.size.width)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                div()
                    .w(gpui::relative(share))
                    .flex_none()
                    .h_full()
                    .child(editor),
            )
            .child(div().flex_1().min_w_0().h_full().relative().child(preview))
            // The handle sits just right of the editor's border, over the
            // preview's margin, so it never covers the editor's scroll bar.
            .child(
                div()
                    .id("editor-split")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::relative(share))
                    .ml(px(-1.0))
                    .w(px(6.0))
                    .cursor(gpui::CursorStyle::ResizeColumn)
                    .when(held, |d| d.bg(accent.opacity(0.6)))
                    .when(!held, |d| d.hover(|h| h.bg(accent.opacity(0.35))))
                    .tip(crate::i18n::tr(
                        "Drag to resize. Double-click to split evenly",
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|r, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if e.click_count >= 2 {
                                r.split_drag = None;
                                EDIT_SPLIT.with(|s| s.set(0.5));
                            } else {
                                let from = split_share(EDIT_SPLIT.with(Cell::get), r.split_w.get());
                                r.split_drag = Some(super::SplitDrag {
                                    from_x: f32::from(e.position.x),
                                    from,
                                });
                            }
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }

    /// The line between the editor and the preview dragged to pointer x `x`.
    pub(super) fn split_drag_to(&mut self, g: super::SplitDrag, x: f32, cx: &mut Context<Self>) {
        let total = self.split_w.get();
        if total <= 0.0 {
            return;
        }
        let share = split_share(g.from + (x - g.from_x) / total, total);
        if (share - EDIT_SPLIT.with(Cell::get)).abs() > f32::EPSILON {
            EDIT_SPLIT.with(|s| s.set(share));
            cx.notify();
        }
    }
}

impl EntityInputHandler for Reader {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let b = &self.md.as_ref()?.edit.as_ref()?.buf;
        let r = b.range_from_utf16(&range);
        *adjusted = Some(b.range_to_utf16(&r));
        Some(b.text()[r].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let b = &self.md.as_ref()?.edit.as_ref()?.buf;
        Some(UTF16Selection {
            range: b.range_to_utf16(&b.selection()),
            reversed: b.head < b.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let b = &self.md.as_ref()?.edit.as_ref()?.buf;
        b.marked.as_ref().map(|m| b.range_to_utf16(m))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        if let Some(e) = self.md.as_mut().and_then(|m| m.edit.as_mut()) {
            e.buf.marked = None;
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Control characters arrive as keys (Enter, Tab, Backspace) instead.
        if text.chars().any(|c| c.is_control()) {
            return;
        }
        let Some(e) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let b = &mut e.buf;
        let range = range
            .map(|r| b.range_from_utf16(&r))
            .or_else(|| b.marked.clone());
        b.replace(range, text, true);
        b.marked = None;
        self.edited(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = self.md.as_mut().and_then(|m| m.edit.as_mut()) else {
            return;
        };
        let b = &mut e.buf;
        let range = range
            .map(|r| b.range_from_utf16(&r))
            .or_else(|| b.marked.clone())
            .unwrap_or_else(|| b.selection());
        let start = range.start;
        b.replace(Some(range), new_text, false);
        b.marked = (!new_text.is_empty()).then(|| start..start + new_text.len());
        if let Some(sel) = new_selected {
            // Relative to the composition, in UTF-16.
            let base = b.to_utf16(start);
            let s = b.from_utf16(base + sel.start);
            let t = b.from_utf16(base + sel.end);
            b.click(s, false);
            b.click(t, true);
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let e = self.md.as_ref()?.edit.as_ref()?;
        let b = &e.buf;
        let start = b.from_utf16(range.start);
        let line = b.line_of(start);
        let text = b.line(line);
        let shaped = window.text_system().shape_line(
            display(text),
            px(font_size()),
            &[run(text.len(), gpui::black())],
            None,
        );
        let x = f32::from(shaped.x_for_index((start - b.line_range(line).start).min(text.len())));
        let scroll_y = f32::from(e.scroll.0.borrow().base_handle.offset().y);
        Some(Bounds::new(
            point(
                element_bounds.origin.x + px(GUTTER + PAD + x),
                element_bounds.origin.y + px(line as f32 * e.line_h() + scroll_y),
            ),
            size(px(2.0), px(line_px())),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_does_not_replace_a_newer_file_unasked() {
        let path = std::env::temp_dir().join(format!("kitab-newer-{}.md", std::process::id()));
        std::fs::write(&path, "newer\n").unwrap();
        assert_eq!(write_text(&path, "old\n", "mine\n", false), Ok(None));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "newer\n");
        assert!(matches!(
            write_text(&path, "old\n", "mine\n", true),
            Ok(Some(_))
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine\n");
        // Its own save is not a change.
        assert!(matches!(
            write_text(&path, "mine\n", "more\n", false),
            Ok(Some(_))
        ));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn saving_keeps_a_file_that_is_not_utf8() {
        let path = std::env::temp_dir().join(format!("kitab-latin1-{}.txt", std::process::id()));
        let latin1: &[u8] = b"caf\xe9\n";
        std::fs::write(&path, latin1).unwrap();
        let source = String::from_utf8_lossy(latin1);
        for overwrite in [false, true] {
            assert!(write_text(&path, &source, "more\n", overwrite).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), latin1);
        }
        assert!(matches!(
            write_text(&path, &source, &source, false),
            Ok(Some((None, _)))
        ));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn enter_continues_a_list_only_past_its_marker() {
        assert_eq!(enter_text("- item", 6, None), "\n- ");
        assert_eq!(enter_text("  - [x] done", 12, None), "\n  - [ ] ");
        for col in [0, 1] {
            assert_eq!(enter_text("- item", col, None), "\n", "{col}");
        }
        assert_eq!(enter_text("  - item", 2, None), "\n");
        assert_eq!(enter_text("- ", 2, None), "\n");
        assert_eq!(enter_text("    code", 8, None), "\n    ");
        assert_eq!(enter_text("{", 1, Some(Lang::Json)), "\n  ");
    }
}
