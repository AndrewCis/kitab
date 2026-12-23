// SPDX-License-Identifier: AGPL-3.0-or-later

//! Text selection on fixed-layout pages: drag to select (across pages too),
//! double-click a word, triple-click a line, Ctrl+C or the page menu copies.
//! A selection end is a character boundary on a page: `(page, index)` where
//! index is 0..=number of characters. Selection never animates (DESIGN.md §
//! Motion).

use super::Reader;
use super::geom::{rect_to_view, view_to_point};
use crate::style::Style;
use gpui::{
    AnyElement, AppContext, Context, IntoElement, MouseDownEvent, Pixels, Point, Styled, Window,
    div, px,
};
use kitab_core::{RectPt, TextChar};

/// Pages a copy may span (a drag from page 1 to 900 copies the first 300).
const MAX_COPY_PAGES: u32 = 300;
/// Pages Select all copies (read off the UI thread).
const MAX_COPY_ALL_PAGES: u32 = 5000;

/// A selection end past the last character of its page: Select all's.
pub(super) const PAGE_END: usize = usize::MAX;

pub(super) type End = (u32, usize);

#[derive(Default)]
pub(super) struct SelectState {
    pub anchor: Option<End>,
    pub head: Option<End>,
    pub dragging: bool,
    /// A double- or triple-click being dragged: by words or lines, and the
    /// one first clicked ([`grow_by_unit`]).
    pub unit: Option<(SelectUnit, (End, End))>,
}

/// What a held double- or triple-click selects as it's dragged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SelectUnit {
    Word,
    Line,
}

/// A double- or triple-click held and dragged (GitHub #89): the word (or
/// line) first clicked stays selected and the selection grows a whole word
/// (or line) at a time, either way, to `under`, the one under the pointer.
/// Gives (anchor, head).
pub(super) fn grow_by_unit<E: Ord + Copy>(first: (E, E), under: (E, E)) -> (E, E) {
    if under.0 < first.0 {
        (first.1, under.0)
    } else if under.1 > first.1 {
        (first.0, under.1)
    } else {
        first
    }
}

impl SelectState {
    /// Whether the selection is Select all's (it runs to the end of the last
    /// page).
    pub fn is_all(&self) -> bool {
        self.range()
            .is_some_and(|((p, i), (_, end))| p == 0 && i == 0 && end == PAGE_END)
    }

    /// (start, end) in document order, or `None` when nothing is selected.
    pub fn range(&self) -> Option<(End, End)> {
        let (a, h) = (self.anchor?, self.head?);
        if a == h {
            return None;
        }
        Some(if a <= h { (a, h) } else { (h, a) })
    }
}

/// Lines whose left or right edges are this close (points) line up in one
/// column.
const COLUMN_EDGE: f32 = 2.0;
/// How far (in line heights) a line's column reaches up and down.
const COLUMN_REACH: f32 = 6.0;
/// Lines of one column differ in height by at most this share.
const COLUMN_HEIGHTS: f32 = 0.3;
#[cfg(test)]
fn boundary_at(chars: &[TextChar], x: f32, y: f32) -> usize {
    hit_at(chars, x, y).1
}

/// The character nearest to (`x`, `y`) in page points, and the boundary
/// beside it: the line under the pointer (the nearest one across when several
/// are level, as the cells of a table row are, unless the pointer is in
/// another column), else the line nearest by distance down plus distance
/// across to its column; then the gap between characters closest
/// horizontally.
fn hit_at(chars: &[TextChar], x: f32, y: f32) -> (usize, usize) {
    if chars.is_empty() {
        return (0, 0);
    }
    let off = |v: f32, lo: f32, hi: f32| {
        if v < lo {
            lo - v
        } else if v > hi {
            v - hi
        } else {
            0.0
        }
    };
    // Lines as runs of characters, with their extent.
    struct Line {
        start: usize,
        end: usize,
        top: f32,
        bottom: f32,
        left: f32,
        right: f32,
        dy: f32,
        dx: f32,
        /// Across to the line's column: its own extent widened by the lines
        /// near it that share its left or right edge (a paragraph's short
        /// last line is in the column of the long lines above it).
        col_dx: f32,
    }
    let mut runs = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let line = chars[start].line;
        let mut end = start;
        let (mut top, mut bottom) = (f32::MAX, f32::MIN);
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        while end < chars.len() && chars[end].line == line {
            let r = chars[end].rect;
            top = top.min(r.y);
            bottom = bottom.max(r.y + r.h);
            left = left.min(r.x);
            right = right.max(r.x + r.w);
            end += 1;
        }
        runs.push(Line {
            start,
            end,
            top,
            bottom,
            left,
            right,
            dy: off(y, top, bottom),
            dx: off(x, left, right),
            col_dx: 0.0,
        });
        start = end;
    }
    for i in 0..runs.len() {
        let l = &runs[i];
        let h = l.bottom - l.top;
        // The lines near it, up and down.
        let near: Vec<&Line> = runs
            .iter()
            .filter(|o| {
                let gap = (o.top - l.bottom).max(l.top - o.bottom);
                gap <= COLUMN_REACH * h.max(o.bottom - o.top)
            })
            .collect();
        let (mut lo, mut hi) = (l.left, l.right);
        for o in &near {
            let oh = o.bottom - o.top;
            let aligned =
                (o.left - l.left).abs() <= COLUMN_EDGE || (o.right - l.right).abs() <= COLUMN_EDGE;
            // Body text, not a heading in larger type above it that starts
            // at the same margin and may run across both columns.
            let alike = (oh - h).abs() <= COLUMN_HEIGHTS * h.max(oh);
            // Nor a line across the whole page (a caption, a footnote) that
            // ends at the column's margin: it runs over the next column's
            // lines.
            let spans = || {
                near.iter().any(|p| {
                    (p.right < l.left || p.left > l.right) && p.left < o.right && p.right > o.left
                })
            };
            if aligned && alike && !spans() {
                lo = lo.min(o.left);
                hi = hi.max(o.right);
            }
        }
        runs[i].col_dx = off(x, lo, hi);
    }
    // A line level with the pointer but off to one side counts as under it
    // (a table row's other cells, the end of a short last line) unless the
    // pointer is in another column, nearer across and about as near down:
    // between two of its lines, or just past its ragged edge. Columns'
    // lines don't line up, so most such gaps have a line of the next column
    // level with them.
    let beside_nearer_column = |l: &Line| {
        runs.iter().any(|o| {
            o.col_dx < l.col_dx
                && o.dy <= o.bottom - o.top
                && (o.right < l.left || o.left > l.right)
        })
    };
    // Score: (not level with the pointer, distance, distance across); off
    // the line, the distance is down plus across to the line's column.
    let mut best: Option<((bool, f32, f32), usize, usize)> = None;
    for l in &runs {
        let level = l.dy == 0.0 && (l.col_dx == 0.0 || !beside_nearer_column(l));
        let score = if level {
            (false, l.dx, 0.0)
        } else {
            (true, l.dy + l.col_dx, l.dx)
        };
        if best.is_none_or(|(bs, ..)| score < bs) {
            best = Some((score, l.start, l.end));
        }
    }
    let Some((_, start, end)) = best else {
        return (0, 0);
    };
    // Along the line: across the page, or down it for text set vertically
    // (a rotated label or heading).
    let line = &chars[start..end];
    let (left, right, top, bottom) = line.iter().fold(
        (f32::MAX, f32::MIN, f32::MAX, f32::MIN),
        |(l, r, t, b), c| {
            (
                l.min(c.rect.x),
                r.max(c.rect.x + c.rect.w),
                t.min(c.rect.y),
                b.max(c.rect.y + c.rect.h),
            )
        },
    );
    let vertical = line.len() > 1 && bottom - top > 2.0 * (right - left);
    let along = |c: &TextChar| {
        if vertical {
            (c.rect.y, c.rect.h)
        } else {
            (c.rect.x, c.rect.w)
        }
    };
    let pos = if vertical { y } else { x };
    // The character nearest along it (the wider one where a mark sits over
    // its letter), then the side of it the pointer is on: in right-to-left
    // text (or text running up the page) the far half comes first.
    let mut near = 0;
    let mut near_d = f32::MAX;
    for (i, c) in line.iter().enumerate() {
        let (lo, len) = along(c);
        let d = off(pos, lo, lo + len);
        if d < near_d || (d == near_d && len > along(&line[near]).1) {
            (near, near_d) = (i, d);
        }
    }
    let (lo, len) = along(&line[near]);
    let far_half = pos >= lo + len / 2.0;
    let after = far_half != runs_backward(line, near, &along);
    let near = start + near;
    let mut k = near + usize::from(after);
    // Never between a letter and its marks (accents, vowel signs, harakat).
    while k > start && k < end && is_mark(chars[k].ch) {
        k += 1;
    }
    (near, k)
}

/// The character a double or triple click takes its word or line from,
/// given the character under the pointer (`near`) and the boundary beside it:
/// the right half of a last letter puts the boundary past it, on a space or
/// the next line.
fn unit_index(chars: &[TextChar], (near, boundary): (usize, usize)) -> usize {
    let Some(c) = chars.get(near) else {
        return boundary;
    };
    if is_word(c.ch) || chars.get(boundary).is_none_or(|b| b.line != c.line) {
        near
    } else {
        boundary
    }
}

/// A character of a word: letters, digits, joiners and the marks on them
/// (an accent stored apart from its letter).
fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || is_mark(ch) || matches!(ch, '\'' | '’' | '-' | '_')
}

/// Whether character `i` of a line is laid out backwards along it (right to
/// left, or up the page): the next character in reading order sits before
/// it (or the one before after it). Marks drawn over a letter say nothing;
/// then the script decides.
fn runs_backward(line: &[TextChar], i: usize, along: &impl Fn(&TextChar) -> (f32, f32)) -> bool {
    let centre = |c: &TextChar| {
        let (lo, len) = along(c);
        lo + len / 2.0
    };
    let here = centre(&line[i]);
    let apart = |c: &&TextChar| !is_mark(c.ch) && (centre(c) - here).abs() > 0.5;
    if let Some(next) = line[i + 1..].iter().find(apart) {
        return centre(next) < here;
    }
    if let Some(prev) = line[..i].iter().rev().find(apart) {
        return centre(prev) > here;
    }
    matches!(line[i].ch as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// A combining mark or joiner that belongs with the character before it.
fn is_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F // combining accents
            | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7 // Hebrew points
            | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8 | 0x06EA..=0x06ED // Arabic harakat
            | 0x0900..=0x0903 | 0x093A..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963 // Devanagari signs
            | 0x0981..=0x0983 | 0x09BC | 0x09BE..=0x09CD | 0x09D7 | 0x09E2..=0x09E3 // Bengali signs
            | 0x200C..=0x200D // joiners
            | 0xFE00..=0xFE0F // variation selectors
            | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

/// The word around boundary `i` (letters, digits and joiners).
pub(super) fn word_at(chars: &[TextChar], i: usize) -> (usize, usize) {
    let is_word = |c: &TextChar| is_word(c.ch);
    let i = i.min(chars.len().saturating_sub(1));
    if chars.get(i).is_none_or(|c| !is_word(c)) {
        return (i, (i + 1).min(chars.len()));
    }
    let mut a = i;
    while a > 0 && is_word(&chars[a - 1]) && chars[a - 1].line == chars[i].line {
        a -= 1;
    }
    let mut b = i;
    while b < chars.len() && is_word(&chars[b]) && chars[b].line == chars[i].line {
        b += 1;
    }
    (a, b)
}

/// The word or line around boundary `i`.
fn unit_span(unit: SelectUnit, chars: &[TextChar], i: usize) -> (usize, usize) {
    match unit {
        SelectUnit::Word => word_at(chars, i),
        SelectUnit::Line => line_at(chars, i),
    }
}

/// The line around boundary `i`.
pub(super) fn line_at(chars: &[TextChar], i: usize) -> (usize, usize) {
    let i = i.min(chars.len().saturating_sub(1));
    let Some(line) = chars.get(i).map(|c| c.line) else {
        return (0, 0);
    };
    let a = chars[..i]
        .iter()
        .rposition(|c| c.line != line)
        .map_or(0, |p| p + 1);
    let b = chars[i..]
        .iter()
        .position(|c| c.line != line)
        .map_or(chars.len(), |p| i + p);
    (a, b)
}

/// Characters `a..b` as text, a newline where the line changes.
pub(super) fn text_of(chars: &[TextChar], a: usize, b: usize, out: &mut String) {
    let mut line = None;
    for c in &chars[a.min(chars.len())..b.min(chars.len())] {
        if line.is_some_and(|l| l != c.line) {
            // Keep a hyphen that ends a line, drop trailing spaces.
            while out.ends_with(' ') {
                out.pop();
            }
            out.push('\n');
        }
        line = Some(c.line);
        out.push(c.ch);
    }
}

impl Reader {
    pub fn has_selection(&self) -> bool {
        if self.md.is_some() {
            return self.md_sel.range().is_some();
        }
        self.select.range().is_some()
    }

    /// Whether window point `p` is on a picture and on none of the page's
    /// characters (text set over a picture still selects). Only a picture
    /// of some size: a chart's bars and dots select as the page around them.
    fn on_picture_not_text(&self, p: Point<Pixels>) -> bool {
        const MIN_SIDE: f32 = 32.0;
        let Some((page, index)) = self.picture_at(p) else {
            return false;
        };
        let big = self
            .layers
            .pictures
            .get(&page)
            .and_then(|all| all.get(index))
            .is_some_and(|r| r.w >= MIN_SIDE && r.h >= MIN_SIDE);
        if !big {
            return false;
        }
        let Some(at) = self.page_point(page as usize, p) else {
            return false;
        };
        let Some(chars) = self.layers.chars.get(&page) else {
            return false;
        };
        !chars.iter().any(|c| {
            let r = c.rect;
            at.x >= r.x && at.x <= r.x + r.w && at.y >= r.y && at.y <= r.y + r.h
        })
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.md_sel.anchor.take().is_some() {
            self.md_sel.head = None;
            cx.notify();
        }
        if self.select.anchor.take().is_some() {
            self.select.head = None;
            cx.notify();
        }
    }

    /// The page and boundary under window point `p`, if the page's characters are in.
    pub(super) fn end_at(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> Option<End> {
        self.spot_under(p, false, cx)
    }

    /// As [`Self::end_at`]; with `unit`, where to take a word or line from
    /// instead (see [`unit_index`]).
    fn spot_under(&mut self, p: Point<Pixels>, unit: bool, cx: &mut Context<Self>) -> Option<End> {
        let top = self.list.logical_scroll_top().item_ix;
        let last = self.page_count().saturating_sub(1);
        // The visible page whose sheet is nearest vertically.
        let mut best: Option<(f32, usize, gpui::Bounds<Pixels>)> = None;
        for ix in top..=(top + 8).min(last) {
            let Some(b) = self.sheet_bounds(ix) else {
                continue;
            };
            let (y, t, bt) = (f32::from(p.y), f32::from(b.top()), f32::from(b.bottom()));
            let (x, l, r) = (f32::from(p.x), f32::from(b.left()), f32::from(b.right()));
            let off = |v: f32, lo: f32, hi: f32| {
                if v < lo {
                    lo - v
                } else if v > hi {
                    v - hi
                } else {
                    0.0
                }
            };
            // Pages side by side are level: the one across settles it.
            let d = off(y, t, bt) + off(x, l, r);
            if best.is_none_or(|(bd, ..)| d < bd) {
                best = Some((d, ix, b));
            }
        }
        let (_, ix, b) = best?;
        let page = ix as u32;
        let Some(chars) = self.layers.chars.get(&page).cloned() else {
            self.ensure_chars(page, cx);
            return None;
        };
        let (x, y) = view_to_point(
            f32::from(p.x - b.origin.x),
            f32::from(p.y - b.origin.y),
            self.raw_page_size(ix),
            self.rotation,
            self.px_per_pt(ix),
        );
        let hit = hit_at(&chars, x, y);
        let i = if unit { unit_index(&chars, hit) } else { hit.1 };
        Some((page, i))
    }

    /// Left button down on page `ix`: start a selection (or a word or line).
    pub(super) fn select_down(
        &mut self,
        ix: usize,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        self.ensure_chars(ix as u32, cx);
        // A press on a picture, off any text set over it, selects no text:
        // the nearest would be the line above it or its caption.
        if !e.modifiers.shift && self.on_picture_not_text(e.position) {
            self.clear_selection(cx);
            self.select.dragging = false;
            return;
        }
        let by_unit = e.click_count >= 2 && !e.modifiers.shift;
        let Some(end) = self.spot_under(e.position, by_unit, cx) else {
            self.clear_selection(cx);
            return;
        };
        if e.modifiers.shift && self.select.anchor.is_some() {
            self.select.head = Some(end);
            self.select.dragging = true;
            self.select.unit = None;
            cx.notify();
            return;
        }
        let chars = self.layers.chars.get(&end.0).cloned().unwrap_or_default();
        let unit = match e.click_count {
            2 => Some(SelectUnit::Word),
            n if n >= 3 => Some(SelectUnit::Line),
            _ => None,
        };
        match unit {
            Some(unit) => {
                let (a, b) = unit_span(unit, &chars, end.1);
                let first = ((end.0, a), (end.0, b));
                self.select.anchor = Some(first.0);
                self.select.head = Some(first.1);
                // Held and dragged, it grows by words or lines.
                self.select.dragging = true;
                self.select.unit = Some((unit, first));
            }
            None => {
                self.select.anchor = Some(end);
                self.select.head = Some(end);
                self.select.dragging = true;
                self.select.unit = None;
            }
        }
        cx.notify();
    }

    /// The pointer moved with the button down: extend, and scroll near the edges.
    pub(super) fn select_move(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.select.dragging {
            return;
        }
        let vb = self.list.viewport_bounds();
        if p.y < vb.top() + px(24.0) {
            self.list.scroll_by(px(-24.0));
        } else if p.y > vb.bottom() - px(24.0) {
            self.list.scroll_by(px(24.0));
        }
        let by_unit = self.select.unit.is_some();
        let Some(end) = self.spot_under(p, by_unit, cx) else {
            return;
        };
        let (anchor, head) = match self.select.unit {
            Some((unit, first)) => {
                let chars = self.layers.chars.get(&end.0).map_or(&[][..], |c| &c[..]);
                let (a, b) = unit_span(unit, chars, end.1);
                let (anchor, head) = grow_by_unit(first, ((end.0, a), (end.0, b)));
                (Some(anchor), head)
            }
            None => (self.select.anchor, end),
        };
        if self.select.head != Some(head) || self.select.anchor != anchor {
            self.select.anchor = anchor;
            self.select.head = Some(head);
            cx.notify();
        }
    }

    pub(super) fn select_up(&mut self) {
        self.select.dragging = false;
    }

    /// The selected text, from pages whose characters are in (all of them,
    /// after a drag over each).
    fn selected_text_cached(&self) -> Option<String> {
        if let Some(md) = self.md.as_ref() {
            // Select all: the whole document, drawn yet or not.
            if self.md_sel.is_all() {
                let text = md
                    .doc
                    .blocks
                    .iter()
                    .map(kitab_md::plain_text)
                    .filter(|t| !t.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                return Some(text).filter(|t| !t.trim().is_empty());
            }
            return self.md_sel.text();
        }
        let ((p0, i0), (p1, i1)) = self.select.range()?;
        let cap = if self.select.is_all() {
            MAX_COPY_ALL_PAGES
        } else {
            MAX_COPY_PAGES
        };
        let mut out = String::new();
        for page in p0..=p1.min(p0 + cap) {
            let chars = self.layers.chars.get(&page)?;
            let a = if page == p0 { i0 } else { 0 };
            let b = if page == p1 { i1 } else { chars.len() };
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            text_of(chars, a, b, &mut out);
        }
        Some(kitab_core::join_soft_breaks(out.trim())).filter(|t| !t.is_empty())
    }

    /// Select all in Markdown: every block, shown as selected and copied whole.
    pub(super) fn md_select_all(&mut self, cx: &mut Context<Self>) {
        let blocks = self.md.as_ref().map_or(0, |m| m.doc.blocks.len());
        self.md_sel.select_all(blocks);
        cx.notify();
    }

    /// Select all: every page's text, first character to last.
    pub(super) fn pages_select_all(&mut self, cx: &mut Context<Self>) {
        let pages = self.page_count();
        if self.doc.is_none() || pages == 0 {
            return;
        }
        self.select.anchor = Some((0, 0));
        self.select.head = Some(((pages - 1) as u32, PAGE_END));
        self.select.dragging = false;
        cx.notify();
    }

    /// Ctrl+C: copy the selection. Pages the drag skipped over are read off
    /// the UI thread first. Not allowed when the document forbids copying.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        self.copy_selection_as(None, cx);
    }

    /// Copy with source: the selection, then "— Title, p. 4" (the pages as
    /// shown, labels where the document has them).
    pub fn copy_selection_cited(&mut self, cx: &mut Context<Self>) {
        let title = self.doc_title().unwrap_or_else(|| self.title().to_string());
        let pages = match (self.md.is_some(), self.select.range()) {
            (false, Some(((p0, _), (p1, _)))) => {
                let st = Style::get(cx);
                Some((
                    self.page_label(p0 as usize, st),
                    self.page_label(p1 as usize, st),
                ))
            }
            _ => None,
        };
        let source = crate::cite::source_line(
            &title,
            pages.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
        );
        self.copy_selection_as(Some(source), cx);
    }

    /// Copy as Markdown: the selection with its headings, lists, and bold,
    /// italic and code words, read from the fonts (`kitab_core::md_copy`).
    /// Not in Markdown documents, whose menu leaves it out.
    pub fn copy_selection_markdown(&mut self, cx: &mut Context<Self>) {
        if !self.may_copy() || self.md.is_some() {
            return;
        }
        let (Some(((p0, i0), (p1, i1))), Some(doc)) = (self.select.range(), self.doc) else {
            return;
        };
        let cap = if self.select.is_all() {
            MAX_COPY_ALL_PAGES
        } else {
            MAX_COPY_PAGES
        };
        let engine = self.engine.clone();
        cx.spawn(async move |_, cx| {
            let text = cx
                .background_spawn(async move {
                    let mut parts: Vec<String> = Vec::new();
                    for page in p0..=p1.min(p0 + cap) {
                        let chars = engine.page_chars(doc, page);
                        let styles = engine.page_styles(doc, page);
                        let b = if page == p1 { i1 } else { chars.len() }.min(chars.len());
                        let a = if page == p0 { i0 } else { 0 }.min(b);
                        let body = kitab_core::md_copy::body_size(&styles);
                        let styles = if styles.len() == chars.len() {
                            &styles[a..b]
                        } else {
                            &[]
                        };
                        let md = kitab_core::md_copy::to_markdown(&chars[a..b], styles, body);
                        if !md.trim().is_empty() {
                            parts.push(md);
                        }
                    }
                    parts.join("\n\n")
                })
                .await;
            if !text.is_empty() {
                let _ =
                    cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)));
            }
        })
        .detach();
    }

    /// Copy the selection, with `source` under it when given.
    fn copy_selection_as(&mut self, source: Option<String>, cx: &mut Context<Self>) {
        if !self.may_copy() {
            return;
        }
        let finish = move |text: String| match &source {
            Some(s) => crate::cite::with_source(&text, s),
            None => text,
        };
        if let Some(text) = self.selected_text_cached() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(finish(text)));
            return;
        }
        if self.md.is_some() {
            return;
        }
        let (Some(((p0, i0), (p1, i1))), Some(doc)) = (self.select.range(), self.doc) else {
            return;
        };
        let cap = if self.select.is_all() {
            MAX_COPY_ALL_PAGES
        } else {
            MAX_COPY_PAGES
        };
        let engine = self.engine.clone();
        cx.spawn(async move |_, cx| {
            let text = cx
                .background_spawn(async move {
                    let mut out = String::new();
                    for page in p0..=p1.min(p0 + cap) {
                        let chars = engine.page_chars(doc, page);
                        let a = if page == p0 { i0 } else { 0 };
                        let b = if page == p1 { i1 } else { chars.len() };
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        text_of(&chars, a, b, &mut out);
                    }
                    kitab_core::join_soft_breaks(out.trim())
                })
                .await;
            if !text.is_empty() {
                let text = finish(text);
                let _ =
                    cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)));
            }
        })
        .detach();
    }

    /// Whether the document's owner allows copying text (PLAN.md §3.12).
    pub fn may_copy(&self) -> bool {
        self.info.as_ref().is_none_or(|i| i.permissions.copy)
    }

    /// "Find" for the selection: put the selected words in the find bar.
    pub fn find_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.selected_text_cached() else {
            return;
        };
        let query: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.find.query = query.chars().take(256).collect();
        let text = self.find.query.clone();
        self.find.field.update(cx, |f, cx| f.set_text(&text, cx));
        self.open_find(window, cx);
        self.search(cx);
    }

    /// The selected text, as far as it has been read (Look up in the page
    /// menu).
    pub fn selection_text(&self) -> Option<String> {
        self.selected_text_cached()
    }

    /// Characters selected (0 with nothing selected, or text not read yet).
    pub fn selected_text_len(&self) -> usize {
        self.selected_text_cached().map_or(0, |t| t.chars().count())
    }

    /// A short preview of the selection for menus ("Find “lantern”").
    pub fn selection_preview(&self) -> Option<String> {
        let text = self.selected_text_cached()?;
        let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(if one.chars().count() > 24 {
            format!("{}…", one.chars().take(23).collect::<String>().trim_end())
        } else {
            one
        })
    }

    /// Selection boxes on page `ix`, one per line run.
    pub(super) fn selection_marks(&self, ix: usize, ppt: f32, st: &Style) -> Vec<AnyElement> {
        let Some(((p0, i0), (p1, i1))) = self.select.range() else {
            return Vec::new();
        };
        let page = ix as u32;
        if page < p0 || page > p1 {
            return Vec::new();
        }
        let Some(chars) = self.layers.chars.get(&page) else {
            return Vec::new();
        };
        let a = if page == p0 { i0 } else { 0 };
        let b = if page == p1 { i1 } else { chars.len() };
        let size = self.raw_page_size(ix);
        let color = st.c(|c| c.accent).opacity(0.3);
        let mut out = Vec::new();
        let mut run: Option<(u32, RectPt)> = None;
        let flush = |r: RectPt, out: &mut Vec<AnyElement>| {
            let v = rect_to_view(r, size, self.rotation, ppt);
            out.push(
                div()
                    .absolute()
                    .left(px(v.x))
                    .top(px(v.y))
                    .w(px(v.w))
                    .h(px(v.h))
                    .bg(color)
                    .into_any_element(),
            );
        };
        for c in &chars[a.min(chars.len())..b.min(chars.len())] {
            run = match run {
                Some((line, r)) if line == c.line => Some((line, union(r, c.rect))),
                Some((_, r)) => {
                    flush(r, &mut out);
                    Some((c.line, c.rect))
                }
                None => Some((c.line, c.rect)),
            };
        }
        if let Some((_, r)) = run {
            flush(r, &mut out);
        }
        out
    }
}

pub(super) fn union(a: RectPt, b: RectPt) -> RectPt {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (a.x + a.w).max(b.x + b.w);
    let y1 = (a.y + a.h).max(b.y + b.h);
    RectPt {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_all_runs_to_the_last_page_end() {
        let s = SelectState {
            anchor: Some((0, 0)),
            head: Some((41, PAGE_END)),
            dragging: false,
            unit: None,
        };
        assert!(s.is_all());
        // Copy clamps the end to the page's characters.
        let mut out = String::new();
        text_of(&sample(), 0, PAGE_END, &mut out);
        assert_eq!(out, "ab cd\nef");
        // A drag from the top to part-way down isn't Select all.
        let s = SelectState {
            anchor: Some((0, 0)),
            head: Some((41, 3)),
            dragging: false,
            unit: None,
        };
        assert!(!s.is_all());
        assert!(!SelectState::default().is_all());
    }

    #[test]
    fn a_held_double_click_grows_a_word_at_a_time_either_way() {
        // Words as (start, end) on one page: "ab" 0..2, "cd" 3..5, "ef" 6..8.
        let first = ((0, 3), (0, 5));
        // Still over the first word: just it.
        assert_eq!(grow_by_unit(first, ((0, 3), (0, 5))), first);
        // On to a later word: from the first word's start to its end.
        assert_eq!(grow_by_unit(first, ((0, 6), (0, 8))), ((0, 3), (0, 8)));
        // Back to an earlier one: from the first word's end to its start.
        assert_eq!(grow_by_unit(first, ((0, 0), (0, 2))), ((0, 5), (0, 0)));
        // Across pages too.
        assert_eq!(grow_by_unit(first, ((2, 4), (2, 9))), ((0, 3), (2, 9)));
    }

    #[test]
    fn the_right_half_of_a_last_letter_takes_its_own_word() {
        let c = sample();
        let word = |x, y| word_at(&c, unit_index(&c, hit_at(&c, x, y)));
        // "d" ends line 0: its right half put the boundary on line 1.
        assert_eq!(word(48.0, 5.0), (3, 5));
        // "b" is before a space: its right half took the space.
        assert_eq!(word(18.0, 5.0), (0, 2));
        // And the line, on a triple click.
        assert_eq!(line_at(&c, unit_index(&c, hit_at(&c, 48.0, 5.0))), (0, 5));
    }

    #[test]
    fn a_word_keeps_its_accents_stored_apart() {
        let c: Vec<TextChar> = "Cafe\u{301}ine x"
            .chars()
            .map(|ch| TextChar {
                ch,
                rect: RectPt {
                    x: 0.0,
                    y: 0.0,
                    w: 10.0,
                    h: 10.0,
                },
                line: 0,
            })
            .collect();
        for i in [0, 4, 6] {
            assert_eq!(word_at(&c, i), (0, 8), "from {i}");
        }
    }

    #[test]
    fn a_drag_from_a_word_lands_on_whole_words() {
        let c = sample();
        let first = word_at(&c, 4);
        // The pointer in the middle of "ab" takes all of "ab".
        let (a, h) = grow_by_unit(first, word_at(&c, 1));
        assert_eq!((a, h), (5, 0));
    }

    /// "ab cd" on line 0 and "ef" on line 1, 10 pt wide characters.
    fn sample() -> Vec<TextChar> {
        let mut v = Vec::new();
        for (i, ch) in "ab cd".chars().enumerate() {
            v.push(TextChar {
                ch,
                rect: RectPt {
                    x: i as f32 * 10.0,
                    y: 0.0,
                    w: 10.0,
                    h: 12.0,
                },
                line: 0,
            });
        }
        for (i, ch) in "ef".chars().enumerate() {
            v.push(TextChar {
                ch,
                rect: RectPt {
                    x: i as f32 * 10.0,
                    y: 20.0,
                    w: 10.0,
                    h: 12.0,
                },
                line: 1,
            });
        }
        v
    }

    #[test]
    fn boundary_picks_the_nearest_gap() {
        let c = sample();
        assert_eq!(boundary_at(&c, 2.0, 5.0), 0);
        assert_eq!(boundary_at(&c, 8.0, 5.0), 1);
        assert_eq!(boundary_at(&c, 500.0, 5.0), 5, "past the end of line 0");
        assert_eq!(boundary_at(&c, 12.0, 25.0), 6, "on line 1");
        assert_eq!(
            boundary_at(&c, 0.0, 300.0),
            5,
            "below everything: line 1, start"
        );
    }

    /// Lines of `text` at (`x`, `y`), 10 pt wide characters, 12 pt high.
    fn lines(rows: &[(&str, f32, f32)]) -> Vec<TextChar> {
        let mut v = Vec::new();
        for (line, (text, x, y)) in rows.iter().enumerate() {
            for (i, ch) in text.chars().enumerate() {
                v.push(TextChar {
                    ch,
                    rect: RectPt {
                        x: x + i as f32 * 10.0,
                        y: *y,
                        w: 10.0,
                        h: 12.0,
                    },
                    line: line as u32,
                });
            }
        }
        v
    }

    #[test]
    fn a_table_row_selects_in_the_cell_under_the_pointer() {
        // A table row read cell by cell: the work's two lines, the amount,
        // then the firm's two lines, level with the work's.
        let c = lines(&[
            ("work", 0.0, 0.0),
            ("more", 0.0, 14.0),
            ("6,00", 100.0, 0.0),
            ("firm", 200.0, 0.0),
            ("index", 200.0, 14.0),
        ]);
        // On the firm cell's first line, after "fi": not the end of "work".
        assert_eq!(boundary_at(&c, 222.0, 5.0), 12 + 2);
        // On the firm cell's second line, at its start: not the end of "more".
        assert_eq!(boundary_at(&c, 199.0, 19.0), 16);
        // On the amount, between two digits.
        assert_eq!(boundary_at(&c, 112.0, 5.0), 8 + 1);
        // In the gap between the work's lines, under "w": still the work.
        assert_eq!(boundary_at(&c, 2.0, 13.0), 0);
        // Between columns, level with a line: the nearer cell.
        assert_eq!(boundary_at(&c, 160.0, 5.0), 12, "the end of 6,00");
    }

    #[test]
    fn right_to_left_lines_select_from_the_right() {
        // "שלום" in reading order, laid out from the right: ש at 30..40,
        // ל at 20..30, ו at 10..20, ם at 0..10.
        let c: Vec<TextChar> = "שלום"
            .chars()
            .enumerate()
            .map(|(i, ch)| TextChar {
                ch,
                rect: RectPt {
                    x: 30.0 - i as f32 * 10.0,
                    y: 0.0,
                    w: 10.0,
                    h: 12.0,
                },
                line: 0,
            })
            .collect();
        assert_eq!(
            boundary_at(&c, 45.0, 5.0),
            0,
            "right of the line: its start"
        );
        assert_eq!(
            boundary_at(&c, 37.0, 5.0),
            0,
            "right half of the first letter"
        );
        assert_eq!(
            boundary_at(&c, 32.0, 5.0),
            1,
            "left half of the first letter"
        );
        assert_eq!(boundary_at(&c, 12.0, 5.0), 3, "left half of the third");
        assert_eq!(boundary_at(&c, -5.0, 5.0), 4, "left of the line: its end");
    }

    #[test]
    fn a_mark_stays_with_its_letter() {
        // "e" + a combining acute drawn over it, then "x".
        let mut c = lines(&[("e\u{301}x", 0.0, 0.0)]);
        c[1].rect.x = 0.0;
        c[1].rect.w = 0.0;
        c[2].rect.x = 10.0;
        assert_eq!(
            boundary_at(&c, 8.0, 5.0),
            2,
            "after the e: after its accent too"
        );
        assert_eq!(boundary_at(&c, 2.0, 5.0), 0);
    }

    #[test]
    fn vertical_text_selects_along_the_line() {
        // A label set down the page, then one set up it.
        let at = |ch, y| TextChar {
            ch,
            rect: RectPt {
                x: 0.0,
                y,
                w: 8.0,
                h: 6.0,
            },
            line: 0,
        };
        let down = vec![at('a', 0.0), at('b', 6.0), at('c', 12.0)];
        assert_eq!(boundary_at(&down, 4.0, 8.0), 1, "before b");
        assert_eq!(boundary_at(&down, 4.0, 10.0), 2, "after b");
        let up = vec![at('a', 12.0), at('b', 6.0), at('c', 0.0)];
        assert_eq!(boundary_at(&up, 4.0, 8.0), 2, "after b, above its middle");
        assert_eq!(boundary_at(&up, 4.0, 17.0), 0, "before a, at the bottom");
    }

    #[test]
    fn between_lines_of_a_column_stays_in_it() {
        // Two columns whose lines don't line up: the right one's sit half a
        // line lower.
        let c = lines(&[
            ("left one", 0.0, 0.0),
            ("left two", 0.0, 14.0),
            ("left end", 0.0, 28.0),
            ("right a", 200.0, 7.0),
            ("right b", 200.0, 21.0),
            ("right c", 200.0, 35.0),
        ]);
        // In the right column, in the gap after "right a" and level with
        // "left two": the end of "right a", not the end of "left two".
        assert_eq!(boundary_at(&c, 230.0, 20.0), 24 + 3);
        assert!(boundary_at(&c, 270.0, 19.5) >= 24);
        // Right of the right column, level with "left end": still the
        // right column.
        assert!(boundary_at(&c, 230.0, 34.0) >= 24);
    }

    #[test]
    fn past_a_short_last_line_stays_on_it() {
        let c = lines(&[("a long line", 0.0, 0.0), ("end.", 0.0, 14.0)]);
        assert_eq!(boundary_at(&c, 300.0, 20.0), 15, "end of the short line");
    }

    #[test]
    fn words_and_lines() {
        let c = sample();
        assert_eq!(word_at(&c, 4), (3, 5));
        assert_eq!(word_at(&c, 0), (0, 2));
        assert_eq!(line_at(&c, 1), (0, 5));
        assert_eq!(line_at(&c, 6), (5, 7));
    }

    #[test]
    fn text_breaks_lines() {
        let c = sample();
        let mut s = String::new();
        text_of(&c, 3, 7, &mut s);
        assert_eq!(s, "cd\nef");
    }
}
