// SPDX-License-Identifier: AGPL-3.0-or-later

//! Drawing on pages (PLAN.md Phase 6, after Edge's PDF viewer): pen,
//! highlighter, line, arrow, rectangle, ellipse and eraser, with colours,
//! three widths, undo and redo.
//!
//! Every mark is kept in the library the moment it is drawn, so nothing is
//! lost. In a PDF, Save (Ctrl+S) writes the marks into the file as standard
//! annotations and the library forgets them; MuPDF draws them from then on.
//! Comics, XPS and fixed-layout books keep their marks in the library.
//! Re-flowing books and Markdown have no fixed pages to draw on.

use super::geom::{point_to_view, rect_to_view, view_to_point};
use super::*;
use gpui::{PathBuilder, PathStyle, canvas};
use kitab_core::{Mark, MarkShape, PointPt, RectPt, Rgb8, TextChar, rect_between};
use kitab_theme::markup as ink;
use lyon_tessellation::{LineCap, LineJoin, StrokeOptions};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Pick a mark to move it (drag) or delete it (Delete).
    Select,
    Pen,
    Highlighter,
    Line,
    Arrow,
    Rect,
    /// A filled box, to cover something up.
    Cover,
    Ellipse,
    /// Text written on the page.
    Text,
    /// A note pinned to the page.
    Note,
    Eraser,
}

impl Tool {
    pub const ALL: [Tool; 11] = [
        Tool::Select,
        Tool::Pen,
        Tool::Highlighter,
        Tool::Line,
        Tool::Arrow,
        Tool::Rect,
        Tool::Cover,
        Tool::Ellipse,
        Tool::Text,
        Tool::Note,
        Tool::Eraser,
    ];

    fn icon(self) -> &'static str {
        match self {
            Tool::Select => "pointer",
            Tool::Pen => "pen",
            Tool::Highlighter => "highlight",
            Tool::Line => "line",
            Tool::Arrow => "arrow-diagonal",
            Tool::Rect => "square",
            Tool::Cover => "cover",
            Tool::Ellipse => "circle",
            Tool::Text => "text",
            Tool::Note => "note",
            Tool::Eraser => "eraser",
        }
    }

    fn label(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Tool::Select => tr("Select  drag a mark to move it, Delete removes it"),
            Tool::Pen => tr("Pen"),
            Tool::Highlighter => tr("Highlighter"),
            Tool::Line => tr("Line  Shift keeps it at 45°"),
            Tool::Arrow => tr("Arrow  Shift keeps it at 45°"),
            Tool::Rect => tr("Rectangle  Shift for a square"),
            Tool::Cover => {
                tr("Cover  a filled box over what you hide (the text under it stays in the file)")
            }
            Tool::Ellipse => tr("Ellipse  Shift for a circle"),
            Tool::Text => tr("Text  click where it goes"),
            Tool::Note => tr("Note  click to pin one"),
            Tool::Eraser => tr("Eraser  click a mark"),
        }
    }
}

/// A mark on the page, with its library id once the library has kept it.
pub(super) struct Placed {
    pub local: u64,
    pub id: Option<i64>,
    /// Shared: the overlay hands each frame's marks to its canvas without
    /// copying them (a pen stroke's points included).
    pub mark: std::sync::Arc<Mark>,
}

/// A note or text box being written, at a page point.
pub(super) struct Writing {
    pub page: u32,
    pub at: PointPt,
    pub note: bool,
    pub field: Entity<crate::text_field::TextField>,
    /// The mark this replaces (editing an existing note or text).
    pub replaces: Option<u64>,
    /// The annotation already in the PDF whose text this edits: (page, index).
    pub file: Option<(u32, u32)>,
    pub colour: (u8, u8, u8),
    pub size: f32,
    /// Bold, italic and alignment, for a text box.
    pub style: kitab_core::TextStyle,
    _sub: gpui::Subscription,
}

/// Text sizes for the Text tool by width setting, in points.
const TEXT_SIZES: [f32; 5] = [12.0, 16.0, 22.0, 30.0, 40.0];
/// The bar's thicknesses (pen, highlighter and text sizes have as many).
const SIZES: usize = ink::PEN_WIDTHS.len();
const TEXT_LINE: f32 = 1.3;

/// The most pages one highlight, underline or strike marks: each is a mark
/// to keep, draw and save.
const MAX_MARK_PAGES: u32 = 500;

/// `range` of a page's characters as a mark: one box per line.
fn text_mark(
    kind: &str,
    colour: Rgb8,
    page: u32,
    chars: &[TextChar],
    range: std::ops::Range<usize>,
) -> Option<Mark> {
    let mut lines: Vec<(u32, RectPt)> = Vec::new();
    for c in chars
        .iter()
        .take(range.end.min(chars.len()))
        .skip(range.start)
    {
        if c.ch.is_whitespace() && lines.last().is_none_or(|(l, _)| *l != c.line) {
            continue;
        }
        match lines.last_mut() {
            Some((l, r)) if *l == c.line => {
                let (x1, y1) = (
                    (r.x + r.w).max(c.rect.x + c.rect.w),
                    (r.y + r.h).max(c.rect.y + c.rect.h),
                );
                r.x = r.x.min(c.rect.x);
                r.y = r.y.min(c.rect.y);
                r.w = x1 - r.x;
                r.h = y1 - r.y;
            }
            _ => lines.push((c.line, c.rect)),
        }
    }
    let rects: Vec<RectPt> = lines
        .into_iter()
        .map(|(_, r)| r)
        .filter(|r| r.w > 0.0)
        .collect();
    if rects.is_empty() {
        return None;
    }
    let (shape, opacity) = match kind {
        "underline" => (MarkShape::Underline { rects }, 1.0),
        "strike" => (MarkShape::Strike { rects }, 1.0),
        _ => (MarkShape::Highlight { rects }, ink::HIGHLIGHTER_OPACITY),
    };
    let mark = Mark {
        page,
        shape,
        color: colour,
        width: 1.5,
        opacity,
    };
    mark.is_valid().then_some(mark)
}

/// One step of undo history.
#[derive(Debug, Clone)]
pub(super) enum Edit {
    Added(Mark),
    /// One selection marked across several pages.
    AddedPages(Vec<Mark>),
    Removed(Mark),
    /// Moved or restyled: the mark before, and after.
    Moved(Mark, Mark),
    /// A form field filled in: what undo puts back, and what redo sets
    /// again (a radio's two edits are on different buttons).
    Field {
        before: kitab_core::FieldEdit,
        after: kitab_core::FieldEdit,
    },
    /// One of the PDF's own annotations taken out (`gone`) or kept after all.
    FileDeleted {
        page: u32,
        index: u32,
        gone: bool,
    },
    /// New text for one of the PDF's own annotations (`None`: its own).
    FileText {
        page: u32,
        index: u32,
        before: Option<String>,
        after: Option<String>,
    },
}

/// Strokes tessellated once, by a hash of their page-local points, width
/// and closure; painted each frame moved to where the page is.
pub(super) type StrokeCache =
    std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u64, gpui::Path<Pixels>>>>;

/// Strokes kept before the cache starts afresh (marks across many pages
/// and zoom levels).
const STROKES_KEPT: usize = 4096;

#[derive(Default)]
pub(super) struct MarkupState {
    /// Tessellated strokes of the marks shown (see [`StrokeCache`]).
    pub strokes: StrokeCache,
    /// The bar is showing.
    pub open: bool,
    pub tool: Option<Tool>,
    pub pen_colour: usize,
    pub highlighter_colour: usize,
    pub size: usize,
    /// How see-through the pen, lines and shapes are (`ink::INK_OPACITIES`).
    pub see_through: usize,
    /// Bold, italic and alignment for the next text box (and the picked
    /// one, with Select).
    pub text_style: kitab_core::TextStyle,
    pub marks: Vec<Placed>,
    /// A mark being drawn, and the page point the drag started at.
    pub drawing: Option<(Mark, PointPt)>,
    pub undo: Vec<Edit>,
    pub redo: Vec<Edit>,
    pub loaded: bool,
    pub saving: bool,
    /// How many times the unsaved changes were thrown away.
    discards: u32,
    /// The last save's outcome, shown in the bar.
    pub note: Option<SharedString>,
    /// Colours chosen in the picker, for the pen (and shapes) and the
    /// highlighter, and whether each is the one in use.
    pub custom_pen: Option<(u8, u8, u8)>,
    pub custom_highlighter: Option<(u8, u8, u8)>,
    pub use_custom_pen: bool,
    pub use_custom_highlighter: bool,
    /// The colour picker is open.
    pub picker: bool,
    /// A note or text box being written.
    pub writing: Option<Writing>,
    /// The mark Select picked (its local id), outlined on the page.
    pub selected: Option<u64>,
    /// A mark being dragged: its local id, where the drag started and the
    /// mark as it was.
    pub moving: Option<(u64, PointPt, Mark)>,
    /// The hex digits being typed in the picker (without '#'), while editing.
    pub hex: Option<String>,
    pub hex_focus: Option<FocusHandle>,
    /// Annotations already in the PDF, deleted here: (page, index), written
    /// out on save.
    pub deleted: Vec<(u32, u32)>,
    /// Annotations already in the PDF given new text here: (page, index,
    /// text), written into them on save.
    pub retexted: Vec<(u32, u32, String)>,
    /// Rows of the Marks panel showing all of their text.
    pub expanded: std::collections::HashSet<super::MarkSource>,
    next_local: u64,
}

impl MarkupState {
    /// The colour the pen (or the highlighter) draws with now.
    pub fn colour(&self, highlighter: bool) -> (u8, u8, u8) {
        if highlighter {
            match self
                .custom_highlighter
                .filter(|_| self.use_custom_highlighter)
            {
                Some(c) => c,
                None => {
                    ink::HIGHLIGHTER_COLOURS
                        [self.highlighter_colour % ink::HIGHLIGHTER_COLOURS.len()]
                    .1
                }
            }
        } else {
            match self.custom_pen.filter(|_| self.use_custom_pen) {
                Some(c) => c,
                None => ink::PEN_COLOURS[self.pen_colour % ink::PEN_COLOURS.len()].1,
            }
        }
    }
}

impl MarkupState {
    /// A new step: what was undone can't be redone after it.
    fn record(&mut self, edit: Edit) {
        self.undo.push(edit);
        self.redo.clear();
    }

    fn set_deleted(&mut self, page: u32, index: u32, gone: bool) {
        self.deleted.retain(|d| *d != (page, index));
        if gone {
            self.deleted.push((page, index));
        }
    }

    fn set_retext(&mut self, page: u32, index: u32, text: Option<String>) {
        self.retexted.retain(|t| (t.0, t.1) != (page, index));
        if let Some(text) = text {
            self.retexted.push((page, index, text));
        }
    }

    /// Take out one of the PDF's annotations, or keep it after all, as an
    /// undo step. False when it already is so.
    fn delete_annot(&mut self, page: u32, index: u32, gone: bool) -> bool {
        if self.deleted.contains(&(page, index)) == gone {
            return false;
        }
        self.set_deleted(page, index, gone);
        self.record(Edit::FileDeleted { page, index, gone });
        true
    }

    /// Give one of the PDF's annotations new text (`None`: its own again),
    /// as an undo step. False when that changes nothing.
    fn retext_annot(&mut self, page: u32, index: u32, after: Option<String>) -> bool {
        let before = self
            .retexted
            .iter()
            .find(|t| (t.0, t.1) == (page, index))
            .map(|t| t.2.clone());
        if before == after {
            return false;
        }
        self.set_retext(page, index, after.clone());
        self.record(Edit::FileText {
            page,
            index,
            before,
            after,
        });
        true
    }

    /// Undo (or, with `again`, redo) a step on the PDF's own annotations.
    fn step_file(&mut self, edit: &Edit, again: bool) {
        match edit {
            Edit::FileDeleted { page, index, gone } => {
                self.set_deleted(*page, *index, *gone == again);
            }
            Edit::FileText {
                page,
                index,
                before,
                after,
            } => {
                let text = if again { after } else { before };
                self.set_retext(*page, *index, text.clone());
            }
            _ => {}
        }
    }

    /// With no change to the PDF's own annotations waiting, the file may be
    /// read anew from disk: steps that name them by place no longer apply.
    pub(super) fn forget_file_steps(&mut self) {
        if self.deleted.is_empty() && self.retexted.is_empty() {
            let keep = |e: &Edit| !matches!(e, Edit::FileDeleted { .. } | Edit::FileText { .. });
            self.undo.retain(keep);
            self.redo.retain(keep);
        }
    }
}

/// Named ink colours, as kitab-theme lists them.
type Palette = &'static [(&'static str, (u8, u8, u8))];

fn rgb((r, g, b): (u8, u8, u8)) -> Rgb8 {
    Rgb8 { r, g, b }
}

use kitab_theme::markup::{hex_of, parse_hex};

/// A swatch fill for an ink colour.
fn rgba((r, g, b): (u8, u8, u8)) -> gpui::Rgba {
    gpui::Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
}

/// The one undo step for what was written: `old` is the note or text box
/// being edited, `new` what it says now (`None`: emptied). `None` when
/// nothing changed.
fn writing_step(old: Option<Mark>, new: Option<Mark>) -> Option<Edit> {
    match (old, new) {
        (Some(old), Some(new)) => (old != new).then_some(Edit::Moved(old, new)),
        (Some(old), None) => Some(Edit::Removed(old)),
        (None, new) => new.map(Edit::Added),
    }
}

/// The colour, text size and style the writer keeps: those of the note or
/// text box being edited, else the drawing tool's.
fn writing_look(
    old: Option<&Mark>,
    tool: ((u8, u8, u8), f32, kitab_core::TextStyle),
) -> ((u8, u8, u8), f32, kitab_core::TextStyle) {
    let (colour, size, style) = tool;
    let Some(old) = old else {
        return (colour, size, style);
    };
    let c = old.color;
    match old.shape {
        MarkShape::Text { size, style, .. } => ((c.r, c.g, c.b), size, style),
        _ => ((c.r, c.g, c.b), size, style),
    }
}

/// Snap `to` so the line from `from` runs at a multiple of 45°.
fn snap_45(from: PointPt, to: PointPt) -> PointPt {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let len = (dx * dx + dy * dy).sqrt();
    let step = std::f32::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    PointPt {
        x: from.x + len * angle.cos(),
        y: from.y + len * angle.sin(),
    }
}

/// A pen or highlighter stroke with Shift held: one straight line from
/// where it started to `to`, level, upright or at 45°.
fn straighten(stroke: &mut Vec<PointPt>, to: PointPt) {
    if let Some(&first) = stroke.first() {
        *stroke = vec![first, snap_45(first, to)];
    }
}

/// Make the box from `a` to `b` square (same width and height), keeping `a`.
fn square_from(a: PointPt, b: PointPt) -> PointPt {
    let side = (b.x - a.x).abs().max((b.y - a.y).abs());
    PointPt {
        x: a.x + side * (b.x - a.x).signum(),
        y: a.y + side * (b.y - a.y).signum(),
    }
}

/// Whether a finished mark is worth keeping (a click without a drag isn't a
/// line or a box).
fn worth_keeping(m: &Mark) -> bool {
    match &m.shape {
        MarkShape::Line { from, to, .. } => (to.x - from.x).hypot(to.y - from.y) >= 2.0,
        MarkShape::Rect { rect } | MarkShape::Ellipse { rect } | MarkShape::Cover { rect } => {
            rect.w >= 2.0 && rect.h >= 2.0
        }
        _ => m.is_valid(),
    }
}

impl Reader {
    /// Drawing is possible here: a document with fixed pages, and the
    /// setting is on.
    pub fn can_markup(&self, cx: &App) -> bool {
        Style::get(cx).markup
            && self.status == Status::Open
            && !self.is_markdown()
            && !self.is_book()
    }

    /// The markup tools are out (the dock's or title bar's pen is lit).
    pub fn markup_on(&self) -> bool {
        self.markup.open
    }

    /// Show or hide the markup bar (Ctrl+Shift+D, or the dock's pen).
    pub fn toggle_markup(&mut self, cx: &mut Context<Self>) {
        if !Style::get(cx).markup {
            return;
        }
        // The eraser can take out the file's own annotations too.
        self.load_file_annots(cx);
        let m = &mut self.markup;
        m.open = !m.open;
        if m.open {
            if m.tool.is_none() {
                m.tool = Some(Tool::Pen);
            }
            self.clear_selection(cx);
        } else {
            m.tool = None;
            m.drawing = None;
        }
        cx.notify();
    }

    /// Load the marks the library keeps for this file (once, after opening).
    pub(super) fn load_marks(&mut self, cx: &mut Context<Self>) {
        if self.markup.loaded || self.is_markdown() || self.is_book() {
            return;
        }
        self.markup.loaded = true;
        let (library, path) = (self.library.clone(), self.path.clone());
        cx.spawn(async move |this, cx| {
            let marks = cx
                .background_spawn(async move { library.marks(&path) })
                .await;
            if marks.is_empty() {
                return;
            }
            let _ = this.update(cx, |r, cx| {
                let pages = r.page_count() as u32;
                for (id, mark) in marks.into_iter().filter(|(_, m)| m.page < pages) {
                    let local = r.next_local();
                    r.markup.marks.push(Placed {
                        local,
                        id: Some(id),
                        mark: std::sync::Arc::new(mark),
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn next_local(&mut self) -> u64 {
        self.markup.next_local += 1;
        self.markup.next_local
    }

    /// Keep a mark: on the page now, in the library in the background.
    fn place(&mut self, mark: Mark, cx: &mut Context<Self>) -> u64 {
        let local = self.next_local();
        self.markup.marks.push(Placed {
            local,
            id: None,
            mark: std::sync::Arc::new(mark.clone()),
        });
        let (library, path) = (self.library.clone(), self.path.clone());
        cx.spawn(async move |this, cx| {
            let id = cx
                .background_spawn(async move { library.add_mark(&path, mark) })
                .await;
            let _ = this.update(cx, |r, cx| {
                let Some(id) = id else { return };
                match r.markup.marks.iter_mut().find(|p| p.local == local) {
                    Some(p) => p.id = Some(id),
                    // Erased or undone before the library answered.
                    None => {
                        let library = r.library.clone();
                        cx.background_spawn(async move { library.delete_mark(id) })
                            .detach();
                    }
                }
            });
        })
        .detach();
        self.markup.note = None;
        cx.notify();
        local
    }

    /// Take a mark off the page and out of the library.
    fn unplace(&mut self, local: u64, cx: &mut Context<Self>) -> Option<Mark> {
        let at = self.markup.marks.iter().position(|p| p.local == local)?;
        let placed = self.markup.marks.remove(at);
        if let Some(id) = placed.id {
            let library = self.library.clone();
            cx.background_spawn(async move { library.delete_mark(id) })
                .detach();
        }
        cx.notify();
        Some(std::sync::Arc::unwrap_or_clone(placed.mark))
    }

    /// Take a mark away (the Marks panel's delete).
    pub(super) fn unplace_mark(&mut self, local: u64, cx: &mut Context<Self>) -> Option<Mark> {
        self.unplace(local, cx)
    }

    /// Remember a removal for undo.
    pub(super) fn push_removed(&mut self, mark: Mark) {
        self.markup.record(Edit::Removed(mark));
    }

    /// The newest placed mark equal to `mark`.
    fn find_placed(&self, mark: &Mark) -> Option<u64> {
        self.markup
            .marks
            .iter()
            .rev()
            .find(|p| *p.mark == *mark)
            .map(|p| p.local)
    }

    pub fn markup_undo(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.markup.undo.pop() else {
            return;
        };
        match edit {
            Edit::Added(mark) => {
                if let Some(local) = self.find_placed(&mark) {
                    self.unplace(local, cx);
                }
                self.markup.redo.push(Edit::Added(mark));
            }
            Edit::AddedPages(marks) => {
                for mark in &marks {
                    if let Some(local) = self.find_placed(mark) {
                        self.unplace(local, cx);
                    }
                }
                self.markup.redo.push(Edit::AddedPages(marks));
            }
            Edit::Removed(mark) => {
                self.place(mark.clone(), cx);
                self.markup.redo.push(Edit::Removed(mark));
            }
            Edit::Moved(from, to) => {
                self.replace_mark(&to, from.clone(), cx);
                self.markup.redo.push(Edit::Moved(from, to));
            }
            Edit::Field { before, after } => {
                self.put_field(before.clone(), cx);
                self.markup.redo.push(Edit::Field { before, after });
            }
            edit @ (Edit::FileDeleted { .. } | Edit::FileText { .. }) => {
                self.markup.step_file(&edit, false);
                self.markup.redo.push(edit);
                self.work_serial += 1;
                cx.notify();
            }
        }
    }

    /// Put `with` where the placed mark equal to `old` is (a move, undone
    /// or redone), keeping it selected if it was.
    fn replace_mark(&mut self, old: &Mark, with: Mark, cx: &mut Context<Self>) {
        let Some(local) = self.find_placed(old) else {
            return;
        };
        let was = self.markup.selected == Some(local);
        self.unplace(local, cx);
        let new = self.place(with, cx);
        if was {
            self.markup.selected = Some(new);
        }
    }

    /// Select: the marks on page `ix` can be grabbed (an open hand over
    /// them), and the picked one is outlined.
    pub(super) fn select_layer(
        &self,
        ix: usize,
        ppt: f32,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.markup.open || self.markup.tool != Some(Tool::Select) {
            return Vec::new();
        }
        let page = ix as u32;
        let size = self.raw_page_size(ix);
        let accent = st.c(|c| c.accent);
        let grabbing = self.markup.moving.is_some();
        // Larger marks first, so a smaller one on top of a bigger one wins.
        let mut on_page: Vec<&Placed> = self
            .markup
            .marks
            .iter()
            .filter(|p| p.mark.page == page)
            .collect();
        on_page.sort_by(|a, b| {
            let area = |p: &Placed| {
                let r = p.mark.bounds();
                r.w * r.h
            };
            area(b).total_cmp(&area(a))
        });
        on_page
            .into_iter()
            .map(|p| {
                let r = rect_to_view(p.mark.bounds(), size, self.rotation, ppt);
                let local = p.local;
                let selected = self.markup.selected == Some(local);
                div()
                    .id(("mark-grab", local as usize))
                    .absolute()
                    .left(px(r.x - 4.0))
                    .top(px(r.y - 4.0))
                    .w(px(r.w + 8.0))
                    .h(px(r.h + 8.0))
                    .rounded(px(4.0))
                    .cursor(if grabbing {
                        gpui::CursorStyle::ClosedHand
                    } else {
                        gpui::CursorStyle::OpenHand
                    })
                    .when(selected, |d| {
                        d.border_1().border_color(accent).bg(accent.opacity(0.06))
                    })
                    .when(!selected, |d| {
                        d.hover(move |d| d.border_1().border_color(accent.opacity(0.5)))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |r, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            r.grab_mark(ix, local, e.position, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// Pick a mark and start dragging it.
    fn grab_mark(&mut self, ix: usize, local: u64, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(at) = self.page_point(ix, at) else {
            return;
        };
        let Some(mark) = self
            .markup
            .marks
            .iter()
            .find(|p| p.local == local)
            .map(|p| (*p.mark).clone())
        else {
            return;
        };
        self.markup.picker = false;
        self.markup.selected = Some(local);
        self.markup.moving = Some((local, at, mark));
        cx.notify();
    }

    /// The text box picked with Select, if one is.
    fn selected_text(&self) -> Option<Mark> {
        if self.markup.tool != Some(Tool::Select) {
            return None;
        }
        let local = self.markup.selected?;
        self.markup
            .marks
            .iter()
            .find(|p| p.local == local)
            .map(|p| (*p.mark).clone())
            .filter(|m| matches!(m.shape, MarkShape::Text { .. }))
    }

    /// Bold, italic or alignment chosen in the bar: for the next text box,
    /// the one being written, and the one picked with Select (one undo step).
    pub(super) fn set_text_style(
        &mut self,
        change: impl Fn(&mut kitab_core::TextStyle),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.markup.text_style);
        if let Some(w) = self.markup.writing.as_mut() {
            change(&mut w.style);
        }
        if let Some(old) = self.selected_text() {
            let mut new = old.clone();
            if let MarkShape::Text { style, .. } = &mut new.shape {
                change(style);
            }
            if new != old && new.is_valid() {
                self.replace_mark(&old, new.clone(), cx);
                self.markup.undo.push(Edit::Moved(old, new));
                self.markup.redo.clear();
            }
        }
        cx.notify();
    }

    /// The style the bar shows: the picked text box's, the one being
    /// written, or the next one's.
    fn shown_text_style(&self) -> kitab_core::TextStyle {
        if let Some(MarkShape::Text { style, .. }) = self.selected_text().map(|m| m.shape) {
            return style;
        }
        self.markup
            .writing
            .as_ref()
            .map_or(self.markup.text_style, |w| w.style)
    }

    /// Bold, italic, underline, strikethrough and the alignments across and
    /// down the box, while the Text tool is on, a
    /// text box is being written, or one is picked with Select.
    fn text_style_buttons(&self, st: &Style, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let writing_text = self.markup.writing.as_ref().is_some_and(|w| !w.note);
        if !(self.markup.tool == Some(Tool::Text) || writing_text || self.selected_text().is_some())
        {
            return Vec::new();
        }
        let s = self.shown_text_style();
        let letter = |id: &'static str, label: &'static str, on: bool, tip: &'static str| {
            div()
                .id(id)
                .size(px(28.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.0))
                .text_size(px(14.0))
                .text_color(st.c(|c| c.text))
                .when(on, |d| d.bg(st.selected_bg()))
                .hover(|d| d.bg(st.hover_bg()))
                .tip(tip)
                .child(label)
        };
        let mut out: Vec<gpui::AnyElement> = vec![
            letter("text-bold", "B", s.bold, crate::i18n::tr("Bold"))
                .font_weight(gpui::FontWeight::BOLD)
                .on_click(cx.listener(|r, _, _, cx| r.set_text_style(|s| s.bold = !s.bold, cx)))
                .into_any_element(),
            letter("text-italic", "I", s.italic, crate::i18n::tr("Italic"))
                .italic()
                .on_click(cx.listener(|r, _, _, cx| r.set_text_style(|s| s.italic = !s.italic, cx)))
                .into_any_element(),
            letter(
                "text-underline",
                "U",
                s.underline,
                crate::i18n::tr("Underline"),
            )
            .underline()
            .on_click(
                cx.listener(|r, _, _, cx| r.set_text_style(|s| s.underline = !s.underline, cx)),
            )
            .into_any_element(),
            letter(
                "text-strike",
                "S",
                s.strike,
                crate::i18n::tr("Strikethrough"),
            )
            .line_through()
            .on_click(cx.listener(|r, _, _, cx| r.set_text_style(|s| s.strike = !s.strike, cx)))
            .into_any_element(),
        ];
        // One button for the alignment: it shows the current one and goes
        // on to the next (left, centre, right), so the bar stays short.
        use kitab_core::TextAlign;
        let (icon, tip, next) = match s.align {
            TextAlign::Left => (
                "align-left",
                crate::i18n::tr("Aligned left (click: centre)"),
                TextAlign::Centre,
            ),
            TextAlign::Centre => (
                "align-centre",
                crate::i18n::tr("Centred (click: right)"),
                TextAlign::Right,
            ),
            TextAlign::Right => (
                "align-right",
                crate::i18n::tr("Aligned right (click: left)"),
                TextAlign::Left,
            ),
        };
        out.push(
            div()
                .flex_none()
                .child(
                    dock::dock_button("text-align", icon, false, st)
                        .tip(tip)
                        .on_click(
                            cx.listener(move |r, _, _, cx| {
                                r.set_text_style(|s| s.align = next, cx)
                            }),
                        ),
                )
                .into_any_element(),
        );
        // Down the box, the same way: top, middle, bottom.
        use kitab_core::TextVAlign;
        let (icon, tip, next) = match s.valign {
            TextVAlign::Top => (
                "valign-top",
                crate::i18n::tr("At the top (click: middle)"),
                TextVAlign::Middle,
            ),
            TextVAlign::Middle => (
                "valign-middle",
                crate::i18n::tr("In the middle (click: bottom)"),
                TextVAlign::Bottom,
            ),
            TextVAlign::Bottom => (
                "valign-bottom",
                crate::i18n::tr("At the bottom (click: top)"),
                TextVAlign::Top,
            ),
        };
        out.push(
            div()
                .flex_none()
                .child(
                    dock::dock_button("text-valign", icon, false, st)
                        .tip(tip)
                        .on_click(cx.listener(move |r, _, _, cx| {
                            r.set_text_style(|s| s.valign = next, cx)
                        })),
                )
                .into_any_element(),
        );
        out
    }

    /// Select is on with a mark picked: a colour, a thickness or how
    /// see-through it is, chosen in the bar, changes that mark (one undo
    /// step), as well as what comes next.
    pub(super) fn restyle_selected(
        &mut self,
        colour: Option<(u8, u8, u8)>,
        size: Option<usize>,
        see_through: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.markup.tool != Some(Tool::Select) {
            return;
        }
        let Some(local) = self.markup.selected else {
            return;
        };
        let Some(old) = self
            .markup
            .marks
            .iter()
            .find(|p| p.local == local)
            .map(|p| (*p.mark).clone())
        else {
            return;
        };
        let mut new = old.clone();
        if let Some(c) = colour {
            new.color = rgb(c);
        }
        if let Some(i) = size {
            let i = i % SIZES;
            match &mut new.shape {
                MarkShape::Text { size, .. } => *size = TEXT_SIZES[i],
                // Text markup has no stroke to thicken.
                MarkShape::Highlight { .. }
                | MarkShape::Underline { .. }
                | MarkShape::Strike { .. }
                | MarkShape::Note { .. }
                | MarkShape::Cover { .. } => {}
                MarkShape::Ink { .. } if ink::is_highlighter_opacity(old.opacity) => {
                    new.width = ink::HIGHLIGHTER_WIDTHS[i];
                }
                _ => new.width = ink::PEN_WIDTHS[i],
            }
        }
        if let Some(k) = see_through {
            match &new.shape {
                // The highlighter keeps its own; a cover stays solid.
                MarkShape::Ink { .. } if ink::is_highlighter_opacity(old.opacity) => {}
                MarkShape::Ink { .. }
                | MarkShape::Line { .. }
                | MarkShape::Rect { .. }
                | MarkShape::Ellipse { .. } => {
                    new.opacity = ink::INK_OPACITIES[k % ink::INK_OPACITIES.len()];
                }
                _ => {}
            }
        }
        if new == old || !new.is_valid() {
            return;
        }
        self.replace_mark(&old, new.clone(), cx);
        self.markup.undo.push(Edit::Moved(old, new));
        self.markup.redo.clear();
        cx.notify();
    }

    /// Throw away everything not saved yet: marks, deletions of the file's
    /// own annotations and form values. The file on disk stays as it is.
    pub fn discard_changes(&mut self, cx: &mut Context<Self>) {
        if self.markup.saving {
            return;
        }
        let n = self.unsaved_marks();
        let locals: Vec<u64> = self.markup.marks.iter().map(|p| p.local).collect();
        for l in locals {
            self.unplace(l, cx);
        }
        self.markup.deleted.clear();
        self.markup.discards += 1;
        self.work_serial += 1;
        self.markup.retexted.clear();
        self.markup.undo.clear();
        self.markup.redo.clear();
        self.markup.selected = None;
        self.markup.moving = None;
        self.markup.writing = None;
        // Field values live in the open document: open the file afresh.
        let fields = !self.form.edits.is_empty() || self.form.typing.is_some();
        self.form.edits.clear();
        self.form.typing = None;
        self.form.choosing = None;
        if fields {
            if let Some(doc) = self.doc.take() {
                let engine = self.engine.clone();
                cx.background_spawn(async move { engine.close(doc) })
                    .detach();
            }
            self.form.fields.clear();
            self.cache.clear();
            self.layers = layer::Layers::default();
            let password = self.unlock.clone();
            self.open(password, cx);
        }
        if n > 0 {
            self.markup.note = Some(if n == 1 {
                crate::i18n::tr("Discarded 1 change").into()
            } else {
                crate::i18n::trf("Discarded {n} changes", &[("n", &n.to_string())]).into()
            });
        }
        cx.notify();
    }

    /// Delete the selected mark (Delete or Backspace with Select).
    pub(super) fn delete_selected_mark(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(local) = self.markup.selected.take() else {
            return false;
        };
        if let Some(mark) = self.unplace(local, cx) {
            self.push_removed(mark);
        }
        cx.notify();
        true
    }

    pub fn markup_redo(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.markup.redo.pop() else {
            return;
        };
        match edit {
            Edit::Added(mark) => {
                self.place(mark.clone(), cx);
                self.markup.undo.push(Edit::Added(mark));
            }
            Edit::AddedPages(marks) => {
                for mark in &marks {
                    self.place(mark.clone(), cx);
                }
                self.markup.undo.push(Edit::AddedPages(marks));
            }
            Edit::Removed(mark) => {
                if let Some(local) = self.find_placed(&mark) {
                    self.unplace(local, cx);
                }
                self.markup.undo.push(Edit::Removed(mark));
            }
            Edit::Moved(from, to) => {
                self.replace_mark(&from, to.clone(), cx);
                self.markup.undo.push(Edit::Moved(from, to));
            }
            Edit::Field { before, after } => {
                self.put_field(after.clone(), cx);
                self.markup.undo.push(Edit::Field { before, after });
            }
            edit @ (Edit::FileDeleted { .. } | Edit::FileText { .. }) => {
                self.markup.step_file(&edit, true);
                self.markup.undo.push(edit);
                self.work_serial += 1;
                cx.notify();
            }
        }
    }

    /// The page point under window point `p` on page `ix`.
    pub(super) fn page_point(&self, ix: usize, p: Point<Pixels>) -> Option<PointPt> {
        let b = self.sheet_bounds(ix)?;
        let size = self.raw_page_size(ix);
        let (x, y) = view_to_point(
            f32::from(p.x - b.origin.x),
            f32::from(p.y - b.origin.y),
            size,
            self.rotation,
            self.px_per_pt(ix),
        );
        Some(PointPt {
            x: x.clamp(0.0, size.w),
            y: y.clamp(0.0, size.h),
        })
    }

    /// The topmost annotation the PDF already has at `at` on `page` (a few
    /// pixels of slack), as (page, index).
    fn file_annot_at(&self, page: u32, at: PointPt, ix: usize) -> Option<(u32, u32)> {
        if !self.is_pdf() {
            return None;
        }
        let slack = 5.0 / self.px_per_pt(ix).max(0.01);
        self.file_annots.as_ref().and_then(|v| {
            v.iter()
                .rev()
                .find(|a| {
                    let r = a.rect;
                    a.page == page
                        && at.x >= r.x - slack
                        && at.x <= r.x + r.w + slack
                        && at.y >= r.y - slack
                        && at.y <= r.y + r.h + slack
                })
                .map(|a| (a.page, a.index))
        })
    }

    /// Left button down on page `ix` with a tool: start drawing, or erase.
    /// Returns false when no tool is active (the click selects text).
    pub(super) fn markup_down(
        &mut self,
        ix: usize,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tool) = self.markup.tool.filter(|_| self.markup.open) else {
            return false;
        };
        // Drawing puts the colour picker away.
        self.markup.picker = false;
        self.markup.hex = None;
        let Some(at) = self.page_point(ix, e.position) else {
            return true;
        };
        let page = ix as u32;
        // Select on an empty spot: let go of the selection (a mark's own
        // grab area takes clicks on it before they get here).
        if tool == Tool::Select {
            if self.markup.selected.take().is_some() {
                cx.notify();
            } else if let Some((p, i)) = self.file_annot_at(page, at, ix) {
                // One the PDF already has (made here or in another app):
                // edit its text.
                self.edit_file_annot(p, i, false, window, cx);
            }
            return true;
        }
        if tool == Tool::Eraser {
            // A few pixels of slack, in points.
            let slack = 5.0 / self.px_per_pt(ix).max(0.01);
            let hit = self
                .markup
                .marks
                .iter()
                .rev()
                .find(|p| p.mark.page == page && p.mark.hits(at, slack))
                .map(|p| p.local);
            if let Some(mark) = hit.and_then(|local| self.unplace(local, cx)) {
                self.push_removed(mark);
            } else if let Some((p, i)) = self.file_annot_at(page, at, ix) {
                // Not one of Kitab's: an annotation the PDF already has.
                self.delete_file_annot(p, i, cx);
            }
            return true;
        }
        if matches!(tool, Tool::Text | Tool::Note) {
            self.start_writing(
                page,
                at,
                tool == Tool::Note,
                None,
                String::new(),
                window,
                cx,
            );
            return true;
        }
        let highlighter = tool == Tool::Highlighter;
        let m = &self.markup;
        let colour = m.colour(highlighter);
        let (width, opacity) = if highlighter {
            (
                ink::HIGHLIGHTER_WIDTHS[m.size % SIZES],
                ink::HIGHLIGHTER_OPACITY,
            )
        } else if tool == Tool::Cover {
            // A cover hides what's under it.
            (ink::PEN_WIDTHS[m.size % SIZES], 1.0)
        } else {
            (
                ink::PEN_WIDTHS[m.size % SIZES],
                ink::INK_OPACITIES[m.see_through % ink::INK_OPACITIES.len()],
            )
        };
        let shape = match tool {
            Tool::Pen | Tool::Highlighter => MarkShape::Ink {
                strokes: vec![vec![at]],
            },
            Tool::Line | Tool::Arrow => MarkShape::Line {
                from: at,
                to: at,
                arrow: tool == Tool::Arrow,
            },
            Tool::Rect => MarkShape::Rect {
                rect: rect_between(at, at),
            },
            Tool::Cover => MarkShape::Cover {
                rect: rect_between(at, at),
            },
            Tool::Ellipse => MarkShape::Ellipse {
                rect: rect_between(at, at),
            },
            Tool::Select | Tool::Eraser | Tool::Text | Tool::Note => return true,
        };
        self.markup.drawing = Some((
            Mark {
                page,
                shape,
                color: rgb(colour),
                width,
                opacity,
            },
            at,
        ));
        cx.notify();
        true
    }

    /// The pointer moved with a mark being drawn.
    pub(super) fn markup_move(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        // A mark being dragged follows the pointer, on its own page.
        if let Some((local, start, orig)) = self.markup.moving.clone() {
            let ix = orig.page as usize;
            let Some(at) = self.page_point(ix, p) else {
                return;
            };
            let (mut dx, mut dy) = (at.x - start.x, at.y - start.y);
            // Shift keeps it level or upright.
            if shift {
                if dx.abs() > dy.abs() {
                    dy = 0.0;
                } else {
                    dx = 0.0;
                }
            }
            let moved = orig.translated(dx, dy);
            if let Some(p) = self.markup.marks.iter_mut().find(|p| p.local == local) {
                p.mark = std::sync::Arc::new(moved);
            }
            cx.notify();
            return;
        }
        let Some((mark, start)) = self.markup.drawing.as_ref() else {
            return;
        };
        let (ix, start) = (mark.page as usize, *start);
        let Some(at) = self.page_point(ix, p) else {
            return;
        };
        // Pen points closer than half a pixel add nothing.
        let min_step = 0.5 / self.px_per_pt(ix).max(0.01);
        let Some((mark, _)) = self.markup.drawing.as_mut() else {
            return;
        };
        match &mut mark.shape {
            // Shift: a straight stroke from where it started (level, upright
            // or at 45°), as the Line tool draws.
            MarkShape::Ink { strokes } if shift => {
                if let Some(stroke) = strokes.last_mut() {
                    straighten(stroke, at);
                }
            }
            MarkShape::Ink { strokes } => {
                if let Some(stroke) = strokes.last_mut() {
                    let far = stroke
                        .last()
                        .is_none_or(|l| (at.x - l.x).hypot(at.y - l.y) >= min_step);
                    if far && stroke.len() < kitab_core::MAX_POINTS {
                        stroke.push(at);
                    }
                }
            }
            MarkShape::Line { to, .. } => *to = if shift { snap_45(start, at) } else { at },
            MarkShape::Rect { rect } | MarkShape::Ellipse { rect } | MarkShape::Cover { rect } => {
                let end = if shift { square_from(start, at) } else { at };
                *rect = rect_between(start, end);
            }
            _ => {}
        }
        cx.notify();
    }

    /// The button came up: keep the mark if it is worth keeping.
    pub(super) fn markup_up(&mut self, cx: &mut Context<Self>) {
        if let Some((local, _, orig)) = self.markup.moving.take() {
            let now = self
                .markup
                .marks
                .iter()
                .find(|p| p.local == local)
                .map(|p| (*p.mark).clone());
            // Put it back as it was; a real move is then kept as a new place,
            // in the library and in undo.
            if let Some(p) = self.markup.marks.iter_mut().find(|p| p.local == local) {
                p.mark = std::sync::Arc::new(orig.clone());
            }
            if let Some(now) = now.filter(|m| *m != orig && m.is_valid()) {
                self.replace_mark(&orig, now.clone(), cx);
                self.markup.undo.push(Edit::Moved(orig, now));
                self.markup.redo.clear();
            }
            cx.notify();
            return;
        }
        let Some((mut mark, _)) = self.markup.drawing.take() else {
            return;
        };
        // The pen's line is kept as it was seen: the curve through its
        // points, every 2 px or so, so other readers (which join the points
        // with straight lines) draw it as smooth as Kitab does.
        let step = 2.0 / self.px_per_pt(mark.page as usize).max(0.01);
        if let MarkShape::Ink { strokes } = &mut mark.shape {
            let smooth: Vec<Vec<PointPt>> =
                strokes.iter().map(|s| smooth_stroke(s, step)).collect();
            if smooth.iter().map(Vec::len).sum::<usize>() <= kitab_core::MAX_POINTS {
                *strokes = smooth;
            }
        }
        if worth_keeping(&mark) {
            self.place(mark.clone(), cx);
            self.markup.undo.push(Edit::Added(mark));
            self.markup.redo.clear();
        }
        cx.notify();
    }

    /// Open the writer for a note or a text box at `at` on `page`.
    #[allow(clippy::too_many_arguments)]
    fn start_writing(
        &mut self,
        page: u32,
        at: PointPt,
        note: bool,
        replaces: Option<u64>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = if note {
            crate::i18n::tr("Write a note")
        } else {
            crate::i18n::tr("Type on the page")
        };
        let field = cx.new(|cx| crate::text_field::TextField::new(&text, true, placeholder, cx));
        field.read(cx).focus(window);
        // The click that opened the writer is still being handled (the page
        // takes focus back on it): focus the field again once it's drawn.
        let again = field.clone();
        cx.on_next_frame(window, move |_, window, cx| again.read(cx).focus(window));
        let sub = cx.subscribe_in(
            &field,
            window,
            |r, _, ev: &crate::text_field::FieldEvent, window, cx| match ev {
                crate::text_field::FieldEvent::Submit => r.close_writer(true, window, cx),
                crate::text_field::FieldEvent::Cancel => r.close_writer(false, window, cx),
                crate::text_field::FieldEvent::Changed => cx.notify(),
            },
        );
        let m = &self.markup;
        let old = replaces.and_then(|l| m.marks.iter().find(|p| p.local == l));
        let (colour, size, style) = writing_look(
            old.map(|p| &*p.mark),
            (m.colour(false), TEXT_SIZES[m.size % SIZES], m.text_style),
        );
        self.markup.writing = Some(Writing {
            page,
            at,
            note,
            field,
            replaces,
            file: None,
            colour,
            size,
            style,
            _sub: sub,
        });
        cx.notify();
    }

    /// Keep or drop what is being written, and give the page the keyboard
    /// back: its field is gone, and Ctrl+S and Ctrl+Z are the page's keys.
    fn close_writer(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        if keep {
            self.finish_writing(cx);
        } else {
            self.markup.writing = None;
            cx.notify();
        }
        window.focus(&self.focus);
    }

    /// Keep what was written (Ctrl+Enter or Done). Empty text keeps nothing,
    /// and empties an edited note away.
    pub(super) fn finish_writing(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.markup.writing.take() else {
            return;
        };
        let text = w.field.read(cx).text().trim_end().to_string();
        if let Some((page, index)) = w.file {
            self.retext_file_annot(page, index, text, cx);
            return;
        }
        let old = w
            .replaces
            .and_then(|l| self.markup.marks.iter().find(|p| p.local == l))
            .map(|p| (*p.mark).clone());
        let blank = text.trim().is_empty();
        let shape = if w.note {
            MarkShape::Note { at: w.at, text }
        } else {
            // A box the text fits: about half an em per character.
            let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f32;
            let lines = text.lines().count().max(1) as f32;
            MarkShape::Text {
                rect: RectPt {
                    x: w.at.x,
                    y: w.at.y,
                    w: (longest * w.size * 0.55).max(w.size * 2.0),
                    h: lines * w.size * TEXT_LINE,
                },
                text,
                size: w.size,
                style: w.style,
            }
        };
        let mark = Mark {
            page: w.page,
            shape,
            color: rgb(w.colour),
            width: 1.0,
            opacity: 1.0,
        };
        let new = (!blank && mark.is_valid()).then_some(mark);
        if let Some(step) = writing_step(old, new) {
            if let Some(local) = w.replaces {
                self.unplace(local, cx);
            }
            if let Edit::Added(m) | Edit::Moved(_, m) = &step {
                self.place(m.clone(), cx);
            }
            self.markup.record(step);
        }
        cx.notify();
    }

    /// Add a note here (the page menu): a note pinned where the page was
    /// right-clicked, its writer open, as the Note tool does with a click.
    /// With text selected, the note goes at the selection's end.
    pub fn add_note_at(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_markup(cx) {
            return;
        }
        let spot = match self.select.range() {
            Some((_, (p1, i1))) => self.layers.chars.get(&p1).and_then(|chars| {
                let c = chars.get(i1.checked_sub(1)?)?;
                Some((
                    p1,
                    PointPt {
                        x: c.rect.x + c.rect.w,
                        y: c.rect.y,
                    },
                ))
            }),
            None => None,
        };
        let spot = spot.or_else(|| {
            let top = self.list.logical_scroll_top().item_ix;
            let last = self.page_count().saturating_sub(1);
            (top.saturating_sub(1)..=(top + 8).min(last))
                .find(|&ix| self.sheet_bounds(ix).is_some_and(|b| b.contains(&at)))
                .and_then(|ix| Some((ix as u32, self.page_point(ix, at)?)))
        });
        let Some((page, point)) = spot else {
            return;
        };
        self.clear_selection(cx);
        self.start_writing(page, point, true, None, String::new(), window, cx);
    }

    /// The pages with a mark on them, in order.
    #[cfg(test)]
    pub(crate) fn marked_pages(&self) -> Vec<u32> {
        let mut pages: Vec<u32> = self.markup.marks.iter().map(|p| p.mark.page).collect();
        pages.sort_unstable();
        pages
    }

    /// Highlight, underline or strike the selected text: one box per line.
    /// Pages never looked at are read first, off the UI thread (GitHub
    /// #117); the whole selection is one undo step.
    pub fn mark_selection(&mut self, kind: &str, cx: &mut Context<Self>) {
        let Some(((p0, i0), (p1, i1))) = self.select.range() else {
            return;
        };
        let highlighter = kind == "highlight";
        let colour = rgb(self.markup.colour(highlighter));
        let kind = kind.to_string();
        let last = p1.min(p0.saturating_add(MAX_MARK_PAGES - 1));
        let cut = last < p1;
        let mark_on = move |page: u32, chars: &[TextChar]| {
            let a = if page == p0 { i0 } else { 0 };
            let b = if page == p1 { i1 } else { chars.len() };
            text_mark(&kind, colour, page, chars, a..b)
        };
        self.clear_selection(cx);
        let cached: Option<Vec<_>> = (p0..=last)
            .map(|page| Some((page, self.layers.chars.get(&page)?.clone())))
            .collect();
        if let Some(pages) = cached {
            let marks = pages.iter().filter_map(|(p, c)| mark_on(*p, c)).collect();
            self.keep_marks(marks, cut, cx);
            return;
        }
        let Some(doc) = self.doc else { return };
        let engine = self.engine.clone();
        let discards = self.markup.discards;
        cx.spawn(async move |this, cx| {
            let marks = cx
                .background_spawn(async move {
                    // One page's characters at a time, so a long selection
                    // doesn't hold them all.
                    (p0..=last)
                        .filter_map(|page| mark_on(page, &engine.page_chars(doc, page)))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |r, cx| {
                // Not onto another file, or after Discard.
                if r.doc == Some(doc) && r.markup.discards == discards {
                    r.keep_marks(marks, cut, cx);
                }
            });
        })
        .detach();
    }

    /// Put a selection's marks on their pages, as one undo step. `cut`: the
    /// selection ran past [`MAX_MARK_PAGES`], which the bar says.
    fn keep_marks(&mut self, mut marks: Vec<Mark>, cut: bool, cx: &mut Context<Self>) {
        for mark in &marks {
            self.place(mark.clone(), cx);
        }
        match marks.len() {
            0 => self.markup.redo.clear(),
            1 => self.markup.record(Edit::Added(marks.remove(0))),
            _ => self.markup.record(Edit::AddedPages(marks)),
        }
        if cut {
            if !self.markup.open {
                self.toggle_markup(cx);
            }
            self.markup.note = Some(
                crate::i18n::trf(
                    "Only the first {n} selected pages were marked",
                    &[("n", &MAX_MARK_PAGES.to_string())],
                )
                .into(),
            );
        }
        cx.notify();
    }

    /// Notes on page `ix`: pins with their text as a tooltip; a click edits.
    pub(super) fn note_pins(
        &self,
        ix: usize,
        ppt: f32,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let page = ix as u32;
        let (size, rotation) = (self.raw_page_size(ix), self.rotation);
        self.markup
            .marks
            .iter()
            .filter(|p| p.mark.page == page)
            .filter_map(|p| match &p.mark.shape {
                MarkShape::Note { at, text } => Some((p.local, *at, text.clone(), p.mark.color)),
                _ => None,
            })
            .map(|(local, at, text, c)| {
                let (u, v) = point_to_view(at.x, at.y, size, rotation);
                let fill = rgba((c.r, c.g, c.b));
                div()
                    .id(("note-pin", local))
                    .absolute()
                    .left(px(u * ppt))
                    .top(px(v * ppt))
                    .size(px(20.0))
                    .rounded(px(5.0))
                    .bg(fill)
                    .shadow(st.elev())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path(icon("note"))
                            .size(px(13.0))
                            .text_color(gpui::white()),
                    )
                    .tip(SharedString::from(text.clone()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |r, _, window, cx| {
                        if r.markup.tool == Some(Tool::Eraser) && r.markup.open {
                            if let Some(mark) = r.unplace(local, cx) {
                                r.push_removed(mark);
                            }
                            return;
                        }
                        r.start_writing(page, at, true, Some(local), text.clone(), window, cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The writer for a note or text box, by where it goes on the page.
    pub(super) fn writer(&self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let w = self.markup.writing.as_ref()?;
        let ix = w.page as usize;
        let b = self.sheet_bounds(ix)?;
        let (u, v) = point_to_view(w.at.x, w.at.y, self.raw_page_size(ix), self.rotation);
        let ppt = self.px_per_pt(ix);
        let at = gpui::point(b.origin.x + px(u * ppt), b.origin.y + px(v * ppt + 22.0));
        let title = match (w.file.is_some(), w.note) {
            (true, true) => crate::i18n::tr("Edit note"),
            (true, false) => crate::i18n::tr("Edit text"),
            (false, true) => crate::i18n::tr("Note"),
            (false, false) => crate::i18n::tr("Text"),
        };
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .px(px(10.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .rounded(px(7.0))
                .text_size(px(12.0))
                .when(primary, |d| {
                    d.bg(st.c(|c| c.accent)).text_color(st.c(|c| c.bg))
                })
                .when(!primary, |d| d.hover(|d| d.bg(st.hover_bg())))
                .child(label)
        };
        let hint = crate::i18n::trf(
            "{title}  ·  Ctrl+Enter to keep, Esc to drop",
            &[("title", title)],
        );
        let hint = crate::shortcuts::for_os(&hint).into_owned();
        Some(
            gpui::deferred(
                gpui::anchored().position(at).child(crate::motion::enter(
                    div()
                        .id("markup-writer")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(px(280.0))
                        .p(px(10.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .rounded(px(12.0))
                        .bg(st.c(|c| c.raised))
                        .shadow(st.float())
                        .border_1()
                        .border_color(st.c(|c| c.line))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(st.c(|c| c.muted))
                                .child(hint),
                        )
                        .child(
                            div()
                                .min_h(px(60.0))
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(st.c(|c| c.hover))
                                .child(w.field.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(6.0))
                                .child(
                                    button("writer-cancel", crate::i18n::tr("Cancel"), false)
                                        .on_click(cx.listener(|r, _, window, cx| {
                                            r.close_writer(false, window, cx)
                                        })),
                                )
                                .child(
                                    button("writer-done", crate::i18n::tr("Done"), true).on_click(
                                        cx.listener(|r, _, window, cx| {
                                            r.close_writer(true, window, cx)
                                        }),
                                    ),
                                ),
                        ),
                    gpui::ElementId::NamedInteger(
                        "writer-in".into(),
                        u64::from(w.page) << 32 ^ (w.at.x as u64) << 16 ^ w.at.y as u64,
                    ),
                    st.animations,
                    crate::motion::From::Above(4.0),
                    crate::motion::FAST,
                    std::time::Duration::ZERO,
                )),
            )
            .into_any_element(),
        )
    }

    /// The marks on page `ix` (and the one being drawn), painted over the page.
    pub(super) fn markup_overlay(&self, ix: usize, ppt: f32) -> Option<AnyElement> {
        let page = ix as u32;
        let mut marks: Vec<std::sync::Arc<Mark>> = self
            .markup
            .marks
            .iter()
            .filter(|p| p.mark.page == page)
            .map(|p| p.mark.clone())
            .collect();
        if let Some((m, _)) = self.markup.drawing.as_ref().filter(|(m, _)| m.page == page) {
            marks.push(std::sync::Arc::new(m.clone()));
        }
        if marks.is_empty() {
            return None;
        }
        let chars = self.layers.chars.get(&page);
        let marks: Vec<_> = marks
            .into_iter()
            .map(|m| {
                let turns = line_turns(&m.shape, chars.map_or(&[], |c| c.as_slice()));
                (m, turns)
            })
            .collect();
        let (size, rotation) = (self.raw_page_size(ix), self.rotation);
        let strokes = self.markup.strokes.clone();
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    if strokes.borrow().len() > STROKES_KEPT {
                        strokes.borrow_mut().clear();
                    }
                    for (m, turns) in &marks {
                        paint_mark(m, turns, bounds, size, rotation, ppt, &strokes, window, cx);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// A save is running.
    /// The marks, field edits and deletions not yet saved into the file.
    pub fn pending_marks(&self) -> (Vec<Mark>, Vec<kitab_core::AnnotEdit>) {
        let marks = self
            .markup
            .marks
            .iter()
            .map(|p| (*p.mark).clone())
            .collect();
        let edits = kitab_core::latest_edits(&self.form.edits)
            .into_iter()
            .map(kitab_core::AnnotEdit::Field)
            .chain(
                self.markup
                    .deleted
                    .iter()
                    .map(|&(page, index)| kitab_core::AnnotEdit::Delete { page, index }),
            )
            .chain(self.markup.retexted.iter().map(|(page, index, text)| {
                kitab_core::AnnotEdit::Text {
                    page: *page,
                    index: *index,
                    text: text.clone(),
                }
            }))
            .collect();
        (marks, edits)
    }

    pub fn markup_saving(&self) -> bool {
        self.markup.saving
    }

    /// Unsaved marks in a PDF (they are kept in the library meanwhile),
    /// deletions of its own annotations and form fields filled in.
    pub fn unsaved_marks(&self) -> usize {
        if self.is_pdf() {
            self.markup.marks.len()
                + self.markup.deleted.len()
                + self.markup.retexted.len()
                + self.unsaved_fields()
        } else {
            0
        }
    }

    /// Delete an annotation the PDF already has: outlined on the page until
    /// Save (Ctrl+S) takes it out of the file.
    pub fn delete_file_annot(&mut self, page: u32, index: u32, cx: &mut Context<Self>) {
        if self.markup.delete_annot(page, index, true) {
            self.work_serial += 1;
            cx.notify();
        }
    }

    /// Keep an annotation after all (before saving).
    pub fn restore_file_annot(&mut self, page: u32, index: u32, cx: &mut Context<Self>) {
        if self.markup.delete_annot(page, index, false) {
            self.work_serial += 1;
            cx.notify();
        }
    }

    pub fn is_annot_deleted(&self, page: u32, index: u32) -> bool {
        self.markup.deleted.contains(&(page, index))
    }

    /// The new text given here to an annotation the PDF already has, if any.
    pub fn file_annot_new_text(&self, page: u32, index: u32) -> Option<&str> {
        self.markup
            .retexted
            .iter()
            .find(|t| (t.0, t.1) == (page, index))
            .map(|t| t.2.as_str())
    }

    /// Edit the text of an annotation the PDF already has (made here or in
    /// another app): the writer opens over it, and Save (Ctrl+S) writes the
    /// text into the annotation itself, keeping its author, date and replies.
    pub fn edit_file_annot(
        &mut self,
        page: u32,
        index: u32,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(a) = self
            .file_annots
            .as_ref()
            .and_then(|v| v.iter().find(|a| (a.page, a.index) == (page, index)))
            .cloned()
        else {
            return;
        };
        let text = self
            .file_annot_new_text(page, index)
            .map(str::to_string)
            .or(a.text.clone())
            .unwrap_or_default();
        if reveal {
            // From the Marks panel: bring the annotation into view, a third
            // of the way down, so the writer opens beside it.
            self.jump_to(page, cx);
            let ix = page as usize;
            let lead = self.row_lead(ix);
            let view = super::geom::rect_to_view(
                a.rect,
                self.raw_page_size(ix),
                self.rotation,
                self.px_per_pt(ix),
            );
            let offset = (self.sheet_top_pad(lead) + view.y - self.viewport.1 * 0.33).max(0.0);
            self.list.scroll_to(gpui::ListOffset {
                item_ix: lead,
                offset_in_item: px(offset),
            });
        }
        let at = PointPt {
            x: a.rect.x,
            y: a.rect.y + a.rect.h,
        };
        self.start_writing(page, at, a.kind == "Text", None, text, window, cx);
        if let Some(w) = self.markup.writing.as_mut() {
            w.file = Some((page, index));
        }
    }

    /// Keep new text for an annotation the PDF already has; its own text
    /// again drops the change.
    fn retext_file_annot(&mut self, page: u32, index: u32, text: String, cx: &mut Context<Self>) {
        let own = self
            .file_annots
            .as_ref()
            .and_then(|v| v.iter().find(|a| (a.page, a.index) == (page, index)))
            .map(|a| a.text.clone().unwrap_or_default());
        let after = own
            .is_some_and(|own| own.trim() != text.trim())
            .then_some(text);
        self.markup.retext_annot(page, index, after);
        cx.notify();
    }

    /// Drop the new text given to an annotation the PDF already has.
    pub fn revert_file_annot_text(&mut self, page: u32, index: u32, cx: &mut Context<Self>) {
        self.markup.retext_annot(page, index, None);
        cx.notify();
    }

    /// Show all of a Marks panel row's text, or only its first lines again.
    pub fn toggle_mark_expanded(&mut self, source: super::MarkSource, cx: &mut Context<Self>) {
        if !self.markup.expanded.remove(&source) {
            self.markup.expanded.insert(source);
        }
        cx.notify();
    }

    pub fn is_mark_expanded(&self, source: super::MarkSource) -> bool {
        self.markup.expanded.contains(&source)
    }

    /// Red outlines over the file's annotations deleted but not saved yet.
    pub(super) fn deleted_outlines(&self, ix: usize, ppt: f32, st: &Style) -> Vec<AnyElement> {
        let page = ix as u32;
        let Some(annots) = self.file_annots.as_ref() else {
            return Vec::new();
        };
        let size = self.raw_page_size(ix);
        annots
            .iter()
            .filter(|a| a.page == page && self.markup.deleted.contains(&(a.page, a.index)))
            .map(|a| {
                let r = super::geom::rect_to_view(a.rect, size, self.rotation, ppt);
                div()
                    .absolute()
                    .left(px(r.x - 3.0))
                    .top(px(r.y - 3.0))
                    .w(px(r.w + 6.0))
                    .h(px(r.h + 6.0))
                    .rounded(px(4.0))
                    .border_2()
                    .border_color(st.c(|c| c.bad))
                    .bg(st.c(|c| c.bad).opacity(0.12))
                    .into_any_element()
            })
            .collect()
    }

    /// Ctrl+S in a PDF: write the marks into the file as annotations. The
    /// document is closed while the file is replaced (Windows can't rename
    /// over an open file), then opened again at the same place.
    pub fn save_marks(&mut self, cx: &mut Context<Self>) {
        // A field still being typed in is part of what's saved.
        self.finish_typing(cx);
        if !self.is_pdf()
            || self.markup.saving
            || (self.markup.marks.is_empty()
                && self.markup.deleted.is_empty()
                && self.markup.retexted.is_empty()
                && self.form.edits.is_empty())
        {
            return;
        }
        let Some(doc) = self.doc else { return };
        self.markup.saving = true;
        self.markup.note = Some(crate::i18n::tr("Saving…").into());
        self.save_now(cx);
        let (marks, edits) = self.pending_marks();
        let (engine, library, path) =
            (self.engine.clone(), self.library.clone(), self.path.clone());
        let password = self.unlock.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    engine.close(doc);
                    let result =
                        engine.write_marks(&path, password.as_deref(), &marks, &edits, &path);
                    if result.is_ok() {
                        library.clear_marks(&path);
                    }
                    result
                })
                .await;
            let _ = this.update(cx, |r, cx| r.after_save(result, cx));
        })
        .detach();
    }

    fn after_save(&mut self, result: Result<usize, String>, cx: &mut Context<Self>) {
        self.markup.saving = false;
        if self.closing {
            if let Err(e) = result {
                log::warn!("saving marks failed: {e}");
            }
            return;
        }
        match result {
            Ok(n) => {
                // The file draws them now, and lists them.
                self.markup.marks.clear();
                self.markup.deleted.clear();
                self.markup.retexted.clear();
                self.form.edits.clear();
                self.work_serial += 1;
                self.file_annots = None;
                self.markup.undo.clear();
                self.markup.redo.clear();
                self.markup.note = Some(if n == 1 {
                    crate::i18n::tr("Saved 1 change into the PDF").into()
                } else {
                    crate::i18n::trf("Saved {n} changes into the PDF", &[("n", &n.to_string())])
                        .into()
                });
            }
            Err(e) => {
                // The marks stay, on the page and in the library.
                log::warn!("saving marks failed: {e}");
                self.markup.note =
                    Some(crate::i18n::trf("Couldn't save: {error}", &[("error", &e)]).into());
            }
        }
        // Open the file again (it was closed for the save), at the same place.
        self.form.fields.clear();
        self.form.typing = None;
        self.form.choosing = None;
        self.doc = None;
        self.cache.clear();
        self.layers = layer::Layers::default();
        let password = self.unlock.clone();
        self.open(password, cx);
        // The file grew by the marks.
        self.load_file_size(cx);
        cx.notify();
    }

    /// How see-through the pen, lines and shapes are: a swatch at that
    /// strength (square, so it isn't taken for a size), a click for the next
    /// (solid, 60 %, 25 %). The highlighter keeps its own.
    fn see_through_button(&self, st: &Style, cx: &mut Context<Self>) -> AnyElement {
        let n = ink::INK_OPACITIES.len();
        let k = self.markup.see_through % n;
        let pct = (ink::INK_OPACITIES[k] * 100.0).round() as u32;
        let pct = pct.to_string();
        let tip = if k == 0 {
            crate::i18n::tr("Solid ink. Click for see-through").to_string()
        } else {
            crate::i18n::trf(
                "See-through ink: {percent} %. Click for the next",
                &[("percent", &pct)],
            )
        };
        div()
            .id("markup-see-through")
            .w(px(26.0))
            .h(px(28.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .when(k != 0, |d| d.bg(st.selected_bg()))
            .hover(|d| d.bg(st.hover_bg()))
            .tip(tip)
            .child(
                div()
                    .size(px(14.0))
                    .rounded(px(3.0))
                    .border_1()
                    .border_color(st.c(|c| c.text))
                    .bg(st.c(|c| c.text).opacity(ink::INK_OPACITIES[k])),
            )
            .on_click(cx.listener(move |r, _, _, cx| {
                let next = (r.markup.see_through + 1) % n;
                r.markup.see_through = next;
                r.restyle_selected(None, None, Some(next), cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The markup bar: tools, colours, sizes, undo, redo, save.
    pub(super) fn markup_bar(
        &self,
        st: &Style,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.markup.open {
            return None;
        }
        let m = &self.markup;
        let sep = || {
            div()
                .w(px(1.0))
                .h(px(18.0))
                .flex_none()
                .bg(st.c(|c| c.line))
        };
        let mut bar = div()
            .id("markup-bar")
            .absolute()
            .top(px(self.top_inset + 10.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .p(px(5.0))
                    .rounded(px(14.0))
                    .bg(st.c(|c| c.raised))
                    .shadow(st.float())
                    .border_1()
                    .border_color(st.c(|c| c.line))
                    .text_size(px(12.0))
                    .text_color(st.c(|c| c.muted))
                    .id("markup-bar-inner")
                    // The page's drawing cross stops at the bar: it is a
                    // toolbar, with the ordinary pointer.
                    .occlude()
                    .cursor_default()
                    // Never wider than the reading area: it scrolls instead.
                    .when(self.viewport.0 > 0.0, |d| {
                        d.max_w(px((self.viewport.0 - 24.0).max(120.0)))
                            .overflow_x_scroll()
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(Tool::ALL.into_iter().map(|t| {
                        dock::dock_button(t.icon(), t.icon(), m.tool == Some(t), st)
                            .tip(t.label())
                            .on_click(cx.listener(move |r, _, _, cx| {
                                r.markup.tool = Some(t);
                                // Picking a tool puts the colour picker away.
                                r.markup.picker = false;
                                r.markup.hex = None;
                                cx.notify();
                            }))
                            .into_any_element()
                    }))
                    .child(sep())
                    .children(self.colour_swatches(st, cx))
                    .child(sep())
                    .children((0..SIZES).map(|i| {
                        let dot = 4.0 + 3.0 * i as f32;
                        // Narrower than an icon button: five of them, and
                        // the bar still fits beside the page.
                        div()
                            .id(("markup-size", i))
                            .w(px(24.0))
                            .h(px(28.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.0))
                            .when(m.size == i, |d| d.bg(st.selected_bg()))
                            .hover(|d| d.bg(st.hover_bg()))
                            .tip(
                                [
                                    crate::i18n::tr("Thin"),
                                    crate::i18n::tr("Medium"),
                                    crate::i18n::tr("Thick"),
                                    crate::i18n::tr("Thicker"),
                                    crate::i18n::tr("Thickest"),
                                ][i],
                            )
                            .child(div().size(px(dot)).rounded_full().bg(st.c(|c| c.text)))
                            .on_click(cx.listener(move |r, _, _, cx| {
                                r.markup.size = i;
                                r.restyle_selected(None, Some(i), None, cx);
                                cx.notify();
                            }))
                            .into_any_element()
                    }))
                    .child(sep())
                    .child(self.see_through_button(st, cx))
                    .child(sep())
                    .child(
                        dock::dock_button("markup-undo", "undo", false, st)
                            .tip(crate::i18n::tr("Undo  Ctrl+Z"))
                            .when(m.undo.is_empty(), |b| b.opacity(0.4))
                            .on_click(cx.listener(|r, _, _, cx| r.markup_undo(cx))),
                    )
                    .child(
                        dock::dock_button("markup-redo", "redo", false, st)
                            .tip(crate::i18n::tr("Redo  Ctrl+Y"))
                            .when(m.redo.is_empty(), |b| b.opacity(0.4))
                            .on_click(cx.listener(|r, _, _, cx| r.markup_redo(cx))),
                    ),
            );
        let picker = self.colour_picker(st, window, cx);
        // The picker takes the note's place while it is open.
        let note = m
            .note
            .clone()
            .or_else(|| {
                (!self.is_pdf() && !m.marks.is_empty())
                    .then(|| crate::i18n::tr("Kept in Kitab").into())
            })
            .filter(|_| !m.picker);
        // Bold, italic and alignment for text boxes: a small row under the
        // bar (the bar itself is full with the sidebar open).
        let text_style = self.text_style_buttons(st, cx);
        let text_style = (!text_style.is_empty() && !m.picker).then(|| {
            div()
                .id("markup-text-style")
                .flex()
                .items_center()
                .gap(px(2.0))
                .p(px(3.0))
                .rounded(px(10.0))
                .bg(st.c(|c| c.raised))
                .shadow(st.elev())
                .border_1()
                .border_color(st.c(|c| c.line))
                .occlude()
                .cursor_default()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(text_style)
        });
        bar = bar.child(
            div()
                .absolute()
                .top(px(48.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .items_center()
                .gap(px(8.0))
                .children(text_style)
                .children(note.map(|n| {
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(8.0))
                        .bg(st.c(|c| c.raised))
                        .shadow(st.elev())
                        .text_size(px(12.0))
                        .text_color(st.c(|c| c.muted))
                        .child(n)
                })),
        );
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(bar)
                .children(picker)
                .into_any_element(),
        )
    }

    fn colour_swatches(&self, st: &Style, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let m = &self.markup;
        let highlighter = m.tool == Some(Tool::Highlighter);
        let (colours, current, custom_on, custom): (Palette, usize, bool, _) = if highlighter {
            (
                &ink::HIGHLIGHTER_COLOURS,
                m.highlighter_colour,
                m.use_custom_highlighter,
                m.custom_highlighter,
            )
        } else {
            (
                &ink::PEN_COLOURS,
                m.pen_colour,
                m.use_custom_pen,
                m.custom_pen,
            )
        };
        let swatch = |id: (&'static str, usize), selected: bool, fill: Option<(u8, u8, u8)>| {
            div()
                .id(id)
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when(selected, |d| d.border_2().border_color(st.c(|c| c.accent)))
                .child(match fill {
                    // A hairline, so black ink shows on a dark bar (and white on a light one).
                    Some(c) => div()
                        .size(px(14.0))
                        .rounded_full()
                        .bg(rgba(c))
                        .border_1()
                        .border_color(st.c(|c| c.ring))
                        .into_any_element(),
                    None => svg()
                        .path(icon("plus"))
                        .size(px(14.0))
                        .text_color(st.c(|c| c.muted))
                        .into_any_element(),
                })
        };
        let mut out: Vec<AnyElement> = colours
            .iter()
            .enumerate()
            .map(|(i, (name, c))| {
                swatch(("markup-colour", i), i == current && !custom_on, Some(*c))
                    .tip(*name)
                    .on_click(cx.listener(move |r, _, _, cx| {
                        let m = &mut r.markup;
                        if m.tool == Some(Tool::Highlighter) {
                            m.highlighter_colour = i;
                            m.use_custom_highlighter = false;
                        } else {
                            m.pen_colour = i;
                            m.use_custom_pen = false;
                            if matches!(m.tool, Some(Tool::Eraser) | None) {
                                m.tool = Some(Tool::Pen);
                            }
                        }
                        m.picker = false;
                        let c = r.markup.colour(r.markup.tool == Some(Tool::Highlighter));
                        r.restyle_selected(Some(c), None, None, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        out.push(
            swatch(("markup-colour", 99), custom_on || m.picker, custom)
                .tip(crate::i18n::tr("More colours"))
                .on_click(cx.listener(|r, _, _, cx| {
                    r.markup.picker = !r.markup.picker;
                    r.markup.hex = None;
                    cx.notify();
                }))
                .into_any_element(),
        );
        out
    }

    /// Use `c` as the custom colour of the pen (or the highlighter).
    fn use_custom(&mut self, c: (u8, u8, u8), cx: &mut Context<Self>) {
        self.restyle_selected(Some(c), None, None, cx);
        let m = &mut self.markup;
        if m.tool == Some(Tool::Highlighter) {
            m.custom_highlighter = Some(c);
            m.use_custom_highlighter = true;
        } else {
            m.custom_pen = Some(c);
            m.use_custom_pen = true;
            if matches!(m.tool, Some(Tool::Eraser) | None) {
                m.tool = Some(Tool::Pen);
            }
        }
    }

    /// Start typing a hex colour (a click on the field).
    fn edit_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let highlighter = self.markup.tool == Some(Tool::Highlighter);
        let now = hex_of(self.markup.colour(highlighter));
        let focus = self
            .markup
            .hex_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        self.markup.hex = Some(now);
        window.focus(&focus);
        cx.notify();
    }

    /// Typing in the hex field: hex digits and Backspace; six digits apply at
    /// once; Enter applies three or six and closes; Esc closes.
    fn hex_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.markup.hex.as_mut() else {
            return;
        };
        let k = &e.keystroke;
        match k.key.as_str() {
            "backspace" => {
                text.pop();
            }
            "enter" => {
                if let Some(c) = parse_hex(text) {
                    self.use_custom(c, cx);
                }
                self.markup.hex = None;
                self.markup.picker = false;
                window.focus(&self.focus);
            }
            "escape" => {
                self.markup.hex = None;
                self.markup.picker = false;
                window.focus(&self.focus);
            }
            _ => {
                if let Some(ch) = k.key_char.as_ref() {
                    let ch = ch.trim_start_matches('#');
                    if !k.modifiers.control
                        && ch.chars().all(|c| c.is_ascii_hexdigit())
                        && text.len() + ch.len() <= 6
                    {
                        text.push_str(&ch.to_uppercase());
                    }
                }
            }
        }
        if let Some(c) = self
            .markup
            .hex
            .as_deref()
            .filter(|t| t.len() == 6)
            .and_then(parse_hex)
        {
            self.use_custom(c, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn hex_field(&self, st: &Style, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let highlighter = self.markup.tool == Some(Tool::Highlighter);
        let now = self.markup.colour(highlighter);
        let editing = self.markup.hex.is_some();
        let focused = self
            .markup
            .hex_focus
            .as_ref()
            .is_some_and(|f| f.is_focused(window));
        let shown = match &self.markup.hex {
            Some(t) => format!("#{t}"),
            None => format!("#{}", hex_of(now)),
        };
        let mut field = div()
            .id("markup-hex")
            .key_context(crate::actions::MARKUP_HEX)
            .on_key_down(cx.listener(|r, e: &KeyDownEvent, window, cx| r.hex_key(e, window, cx)))
            .on_click(cx.listener(|r, _, window, cx| r.edit_hex(window, cx)))
            .w(px(104.0))
            .h(px(26.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(7.0))
            .bg(st.c(|c| c.hover))
            .shadow(st.well())
            .border_1()
            .border_color(if editing && focused {
                st.c(|c| c.accent)
            } else {
                st.c(|c| c.line)
            })
            .cursor_text()
            .text_size(px(12.0))
            .text_color(st.c(|c| c.text))
            .tip(crate::i18n::tr("Type a hex colour, like #2E8B57"))
            .child(shown)
            .when(editing, |d| {
                d.child(
                    div()
                        .ml(px(1.0))
                        .w(px(1.0))
                        .h(px(13.0))
                        .bg(st.c(|c| c.accent)),
                )
            });
        if let Some(f) = self.markup.hex_focus.as_ref() {
            field = field.track_focus(f);
        }
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pt(px(8.0))
            .child(
                div()
                    .size(px(20.0))
                    .rounded(px(4.0))
                    .bg(rgba(now))
                    .border_1()
                    .border_color(st.c(|c| c.line)),
            )
            .child(field)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(st.c(|c| c.faint))
                    .child(crate::i18n::tr("Hex, e.g. #2E8B57")),
            )
            .into_any_element()
    }

    /// The colour picker: a grid of hues and shades, then greys.
    fn colour_picker(
        &self,
        st: &Style,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.markup.picker {
            return None;
        }
        let highlighter = self.markup.tool == Some(Tool::Highlighter);
        let now = self.markup.colour(highlighter);
        let cells = ink::picker_grid().into_iter().enumerate().map(|(i, c)| {
            div()
                .id(("markup-pick", i))
                .size(px(20.0))
                .rounded(px(4.0))
                .bg(rgba(c))
                // A hairline so white and the palest shades show on a light panel.
                .border_1()
                .border_color(st.c(|c| c.line))
                .when(c == now, |d| d.border_2().border_color(st.c(|c| c.text)))
                .hover(|d| d.border_color(st.c(|c| c.text)))
                .on_click(cx.listener(move |r, _, _, cx| {
                    r.use_custom(c, cx);
                    r.markup.picker = false;
                    r.markup.hex = None;
                    cx.notify();
                }))
        });
        let cells: Vec<_> = cells.collect();
        let hex = self.hex_field(st, window, cx);
        let cell = 20.0;
        let gap = 4.0;
        let width = ink::PICKER_HUES as f32 * (cell + gap) - gap;
        Some(
            div()
                .absolute()
                .top(px(self.top_inset + 62.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("markup-picker")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .p(px(10.0))
                        .rounded(px(12.0))
                        .bg(st.c(|c| c.raised))
                        .shadow(st.float())
                        .border_1()
                        .border_color(st.c(|c| c.line))
                        .child(
                            div()
                                .w(px(width))
                                .flex()
                                .flex_wrap()
                                .gap(px(gap))
                                .children(cells),
                        )
                        .child(hex),
                )
                .into_any_element(),
        )
    }
}

/// The curve a pen line is drawn as (quadratic pieces through the midpoints
/// between its points, as `paint_mark` draws them), sampled about every
/// `step` points.
fn smooth_stroke(points: &[PointPt], step: f32) -> Vec<PointPt> {
    if points.len() < 3 || step <= 0.0 {
        return points.to_vec();
    }
    let mid = |a: PointPt, b: PointPt| PointPt {
        x: (a.x + b.x) / 2.0,
        y: (a.y + b.y) / 2.0,
    };
    let dist = |a: PointPt, b: PointPt| (b.x - a.x).hypot(b.y - a.y);
    let mut out = vec![points[0]];
    let mut from = points[0];
    for w in points[1..].windows(2) {
        let (ctrl, to) = (w[0], mid(w[0], w[1]));
        let n = ((dist(from, ctrl) + dist(ctrl, to)) / step)
            .ceil()
            .clamp(1.0, 32.0) as usize;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            out.push(PointPt {
                x: u * u * from.x + 2.0 * u * t * ctrl.x + t * t * to.x,
                y: u * u * from.y + 2.0 * u * t * ctrl.y + t * t * to.y,
            });
        }
        from = to;
    }
    // From the last midpoint, straight to the end (as the screen draws it).
    if let Some(&last) = points.last() {
        let n = (dist(from, last) / step).ceil().clamp(1.0, 32.0) as usize;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            out.push(PointPt {
                x: from.x + (last.x - from.x) * t,
                y: from.y + (last.y - from.y) * t,
            });
        }
    }
    out
}

/// For an underline or strike, how the text in each of its boxes reads, in
/// quarter turns clockwise: 1 downwards, 3 upwards, else across. Told from
/// the way its letters follow one another, so one letter reads across.
fn line_turns(shape: &MarkShape, chars: &[TextChar]) -> Vec<u8> {
    let (MarkShape::Underline { rects } | MarkShape::Strike { rects }) = shape else {
        return Vec::new();
    };
    rects
        .iter()
        .map(|r| {
            let inside = |c: &TextChar| {
                let (x, y) = (c.rect.x + c.rect.w / 2.0, c.rect.y + c.rect.h / 2.0);
                x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h
            };
            let (dx, dy) = chars
                .windows(2)
                .filter(|p| p[0].line == p[1].line && inside(&p[0]) && inside(&p[1]))
                .fold((0.0, 0.0), |(dx, dy), p| {
                    (
                        dx + p[1].rect.x - p[0].rect.x,
                        dy + p[1].rect.y - p[0].rect.y,
                    )
                });
            match f32::abs(dy) > f32::abs(dx) {
                true if dy > 0.0 => 1,
                true => 3,
                false => 0,
            }
        })
        .collect()
}

/// The ends of the line drawn under (`under`) or through text in `r`.
fn line_on(r: RectPt, turn: u8, under: bool) -> [PointPt; 2] {
    let pt = |x, y| PointPt { x, y };
    match turn {
        // Reading downwards, the letters' feet are on the left.
        1 | 3 => {
            let x = match (under, turn) {
                (false, _) => r.x + r.w / 2.0,
                (true, 1) => r.x + 1.0,
                (true, _) => r.x + r.w - 1.0,
            };
            [pt(x, r.y), pt(x, r.y + r.h)]
        }
        _ => {
            let y = if under {
                r.y + r.h - 1.0
            } else {
                r.y + r.h / 2.0
            };
            [pt(r.x, y), pt(r.x + r.w, y)]
        }
    }
}

/// Paint one mark onto the page sheet whose bounds are `bounds`.
#[allow(clippy::too_many_arguments)]
fn paint_mark(
    m: &Mark,
    turns: &[u8],
    bounds: Bounds<Pixels>,
    page: SizePt,
    rotation: u16,
    ppt: f32,
    strokes: &StrokeCache,
    window: &mut Window,
    cx: &mut App,
) {
    let to_px = |p: PointPt| {
        let (u, v) = point_to_view(p.x, p.y, page, rotation);
        gpui::point(bounds.origin.x + px(u * ppt), bounds.origin.y + px(v * ppt))
    };
    let colour = gpui::Rgba {
        r: f32::from(m.color.r) / 255.0,
        g: f32::from(m.color.g) / 255.0,
        b: f32::from(m.color.b) / 255.0,
        a: m.opacity,
    };
    let width = (m.width * ppt).max(1.0);
    // `smooth`: a pen line, drawn as curves through the midpoints between its
    // points, so a fast stroke (few, far-apart points) bends instead of
    // turning sharp corners. Shapes keep their straight sides.
    let stroke =
        |points: &[gpui::Point<Pixels>], closed: bool, smooth: bool, window: &mut Window| {
            // Built at the page's corner and cached: tessellating every stroke on
            // every frame made scrolling a marked-up page much slower.
            let origin = bounds.origin;
            let key = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (width.to_bits(), closed, smooth, points.len()).hash(&mut h);
                for p in points {
                    (
                        f32::from(p.x - origin.x).to_bits(),
                        f32::from(p.y - origin.y).to_bits(),
                    )
                        .hash(&mut h);
                }
                h.finish()
            };
            if let Some(path) = strokes.borrow().get(&key) {
                window.paint_path(path.kitab_offset(origin), colour);
                return;
            }
            let points: Vec<gpui::Point<Pixels>> = points
                .iter()
                .map(|p| gpui::point(p.x - origin.x, p.y - origin.y))
                .collect();
            let [first, rest @ ..] = points.as_slice() else {
                return;
            };
            let options = StrokeOptions::default()
                .with_line_width(width)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round);
            let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
            path.move_to(*first);
            if rest.is_empty() {
                // A dot: a stroke needs some length to have round caps.
                path.line_to(gpui::point(first.x + px(0.01), first.y));
            }
            if smooth && rest.len() >= 2 {
                let mid = |a: gpui::Point<Pixels>, b: gpui::Point<Pixels>| {
                    gpui::point((a.x + b.x) / 2.0, (a.y + b.y) / 2.0)
                };
                for w in rest.windows(2) {
                    path.curve_to(mid(w[0], w[1]), w[0]);
                }
                if let Some(last) = rest.last() {
                    path.line_to(*last);
                }
            } else {
                for p in rest {
                    path.line_to(*p);
                }
            }
            if closed {
                path.close();
            }
            if let Ok(path) = path.build() {
                window.paint_path(path.kitab_offset(origin), colour);
                strokes.borrow_mut().insert(key, path);
            }
        };
    let quad = |r: RectPt, window: &mut Window| {
        let v = rect_to_view(r, page, rotation, ppt);
        window.paint_quad(gpui::fill(
            Bounds::new(
                gpui::point(bounds.origin.x + px(v.x), bounds.origin.y + px(v.y)),
                gpui::size(px(v.w), px(v.h)),
            ),
            colour,
        ));
    };
    match &m.shape {
        MarkShape::Cover { rect } => quad(*rect, window),
        MarkShape::Ink { strokes } => {
            for s in strokes {
                let pts: Vec<_> = s.iter().map(|p| to_px(*p)).collect();
                stroke(&pts, false, true, window);
            }
        }
        MarkShape::Line { from, to, arrow } => {
            stroke(&[to_px(*from), to_px(*to)], false, false, window);
            if *arrow {
                let (dx, dy) = (to.x - from.x, to.y - from.y);
                let len = dx.hypot(dy).max(0.001);
                let head = (4.0 * m.width).max(8.0).min(len * 0.6);
                let angle = dy.atan2(dx);
                for side in [-0.45f32, 0.45] {
                    let a = angle + std::f32::consts::PI + side;
                    let tip = PointPt {
                        x: to.x + head * a.cos(),
                        y: to.y + head * a.sin(),
                    };
                    stroke(&[to_px(tip), to_px(*to)], false, false, window);
                }
            }
        }
        MarkShape::Rect { rect } => {
            let c = [
                PointPt {
                    x: rect.x,
                    y: rect.y,
                },
                PointPt {
                    x: rect.x + rect.w,
                    y: rect.y,
                },
                PointPt {
                    x: rect.x + rect.w,
                    y: rect.y + rect.h,
                },
                PointPt {
                    x: rect.x,
                    y: rect.y + rect.h,
                },
            ];
            let pts: Vec<_> = c.iter().map(|p| to_px(*p)).collect();
            stroke(&pts, true, false, window);
        }
        MarkShape::Ellipse { rect } => {
            let (rx, ry) = (rect.w / 2.0, rect.h / 2.0);
            let (cx, cy) = (rect.x + rx, rect.y + ry);
            let pts: Vec<_> = (0..64)
                .map(|i| {
                    let t = i as f32 / 64.0 * std::f32::consts::TAU;
                    to_px(PointPt {
                        x: cx + rx * t.cos(),
                        y: cy + ry * t.sin(),
                    })
                })
                .collect();
            stroke(&pts, true, false, window);
        }
        MarkShape::Highlight { rects } => rects.iter().for_each(|r| quad(*r, window)),
        MarkShape::Underline { rects } | MarkShape::Strike { rects } => {
            let under = matches!(m.shape, MarkShape::Underline { .. });
            for (i, r) in rects.iter().enumerate() {
                let turn = turns.get(i).copied().unwrap_or(0);
                let ends = line_on(*r, turn, under).map(to_px);
                stroke(&ends, false, false, window);
            }
        }
        MarkShape::Text {
            rect,
            text,
            size,
            style,
        } => {
            let mut font = window.text_style().font();
            if style.bold {
                font.weight = gpui::FontWeight::BOLD;
            }
            if style.italic {
                font.style = gpui::FontStyle::Italic;
            }
            let colour: gpui::Hsla = colour.into();
            // Middle or bottom: the lines moved down into the room under them.
            let used = text.lines().count() as f32 * size * TEXT_LINE;
            let room = (rect.h - used).max(0.0);
            let down = match style.valign {
                kitab_core::TextVAlign::Top => 0.0,
                kitab_core::TextVAlign::Middle => room / 2.0,
                kitab_core::TextVAlign::Bottom => room,
            };
            let thickness = px((size * 0.06 * ppt).max(1.0));
            for (i, line) in text.lines().enumerate() {
                if line.is_empty() {
                    continue;
                }
                let mut origin = to_px(PointPt {
                    x: rect.x,
                    y: rect.y + down + i as f32 * size * TEXT_LINE,
                });
                let run = gpui::TextRun {
                    len: line.len(),
                    font: font.clone(),
                    color: colour,
                    background_color: None,
                    underline: style.underline.then_some(gpui::UnderlineStyle {
                        thickness,
                        color: Some(colour),
                        wavy: false,
                    }),
                    strikethrough: style.strike.then_some(gpui::StrikethroughStyle {
                        thickness,
                        color: Some(colour),
                    }),
                };
                let shaped = window.text_system().shape_line(
                    SharedString::from(line.to_string()),
                    px(size * ppt),
                    &[run],
                    None,
                );
                // Centred or right: within the box, as the saved PDF has it.
                let room = px(rect.w * ppt) - shaped.width;
                match style.align {
                    kitab_core::TextAlign::Left => {}
                    kitab_core::TextAlign::Centre => origin.x += room / 2.0,
                    kitab_core::TextAlign::Right => origin.x += room,
                }
                let _ = shaped.paint(origin, px(size * TEXT_LINE * ppt), window, cx);
            }
        }
        // Notes are pins with tooltips (note_pins), not paint.
        MarkShape::Note { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_underline_follows_text_that_reads_downwards() {
        let letter = |y| TextChar {
            ch: 'a',
            rect: RectPt {
                x: 10.0,
                y,
                w: 20.0,
                h: 12.0,
            },
            line: 0,
        };
        let rect = RectPt {
            x: 10.0,
            y: 0.0,
            w: 20.0,
            h: 36.0,
        };
        let shape = MarkShape::Underline { rects: vec![rect] };
        let chars = [letter(0.0), letter(12.0), letter(24.0)];
        assert_eq!(line_turns(&shape, &chars), [1]);
        assert_eq!(line_turns(&shape, &[]), [0]);
        let [a, b] = line_on(rect, 1, true);
        assert_eq!((a.x, a.y, b.x, b.y), (11.0, 0.0, 11.0, 36.0));
    }

    fn pt(x: f32, y: f32) -> PointPt {
        PointPt { x, y }
    }

    #[test]
    fn shift_makes_a_pen_stroke_one_straight_line() {
        // A wobbly stroke becomes start to end, snapped level.
        let mut s = vec![pt(10.0, 10.0), pt(14.0, 12.0), pt(19.0, 9.0)];
        straighten(&mut s, pt(60.0, 13.0));
        assert_eq!(s.len(), 2);
        assert_eq!(s[0], pt(10.0, 10.0));
        assert!((s[1].y - 10.0).abs() < 1e-3, "{:?}", s[1]);
        // Smoothing (when the stroke ends) leaves it straight.
        assert_eq!(smooth_stroke(&s, 1.0), s);
        // Steep goes upright, a diagonal stays at 45°.
        let mut s = vec![pt(0.0, 0.0)];
        straighten(&mut s, pt(2.0, 50.0));
        assert!(s[1].x.abs() < 1e-3, "{:?}", s[1]);
        straighten(&mut s, pt(30.0, 31.0));
        assert!((s[1].x - s[1].y).abs() < 1e-3, "{:?}", s[1]);
        // Nothing to straighten.
        let mut empty = Vec::new();
        straighten(&mut empty, pt(5.0, 5.0));
        assert!(empty.is_empty());
    }

    #[test]
    fn undo_and_redo_take_the_pdfs_own_annotations_in_turn() {
        let mut m = MarkupState::default();
        assert!(m.delete_annot(0, 2, true));
        assert!(!m.delete_annot(0, 2, true), "already taken out");
        assert!(m.retext_annot(0, 3, Some("new".into())));
        assert!(!m.retext_annot(0, 3, Some("new".into())), "no change");
        assert_eq!(m.undo.len(), 2);
        let text = m.undo.pop().unwrap();
        m.step_file(&text, false);
        assert!(m.retexted.is_empty());
        let gone = m.undo.pop().unwrap();
        m.step_file(&gone, false);
        assert!(m.deleted.is_empty());
        m.step_file(&gone, true);
        m.step_file(&text, true);
        assert_eq!(m.deleted, [(0, 2)]);
        assert_eq!(m.retexted, [(0, 3, "new".to_string())]);
        // A new step drops what could be redone.
        m.redo.push(gone);
        assert!(m.delete_annot(0, 2, false));
        assert!(m.redo.is_empty() && m.deleted.is_empty());
        // Steps naming annotations by place go once nothing waits.
        m.retext_annot(0, 3, None);
        m.forget_file_steps();
        assert!(m.undo.is_empty());
    }

    fn note(text: &str, colour: (u8, u8, u8)) -> Mark {
        Mark {
            page: 0,
            shape: MarkShape::Note {
                at: pt(1.0, 2.0),
                text: text.into(),
            },
            color: rgb(colour),
            width: 1.0,
            opacity: 1.0,
        }
    }

    #[test]
    fn editing_a_note_is_one_undo_step() {
        let (a, b) = (note("a", (1, 2, 3)), note("b", (1, 2, 3)));
        assert!(matches!(
            writing_step(Some(a.clone()), Some(b.clone())),
            Some(Edit::Moved(from, to)) if from == a && to == b
        ));
        assert!(writing_step(Some(a.clone()), Some(a.clone())).is_none());
        assert!(matches!(
            writing_step(Some(a.clone()), None),
            Some(Edit::Removed(_))
        ));
        assert!(matches!(writing_step(None, Some(a)), Some(Edit::Added(_))));
        assert!(writing_step(None, None).is_none());
    }

    #[test]
    fn a_new_step_drops_what_could_be_redone() {
        let mut m = MarkupState::default();
        m.redo.push(Edit::Added(note("old", (0, 0, 0))));
        m.record(Edit::Removed(note("gone", (0, 0, 0))));
        assert!(m.redo.is_empty());
        assert_eq!(m.undo.len(), 1);
    }

    #[test]
    fn editing_keeps_the_marks_own_colour_and_size() {
        let style = kitab_core::TextStyle::default();
        let tool = ((9, 9, 9), 40.0, style);
        let old = note("a", (1, 2, 3));
        assert_eq!(writing_look(Some(&old), tool).0, (1, 2, 3));
        let boxed = Mark {
            shape: MarkShape::Text {
                rect: RectPt {
                    x: 0.0,
                    y: 0.0,
                    w: 50.0,
                    h: 16.0,
                },
                text: "a".into(),
                size: 12.0,
                style,
            },
            ..old
        };
        assert_eq!(writing_look(Some(&boxed), tool), ((1, 2, 3), 12.0, style));
        assert_eq!(writing_look(None, tool), tool);
    }

    #[test]
    fn sizes_match_across_pen_highlighter_and_text() {
        assert_eq!(ink::HIGHLIGHTER_WIDTHS.len(), SIZES);
        assert_eq!(TEXT_SIZES.len(), SIZES);
        assert_eq!(SIZES, 5, "three sizes, then two broad ones for comics");
    }

    #[test]
    fn pen_lines_are_kept_as_their_curve() {
        // A sharp corner from three far-apart points rounds off.
        let corner = [pt(0.0, 0.0), pt(20.0, 0.0), pt(20.0, 20.0)];
        let s = smooth_stroke(&corner, 1.0);
        assert!(s.len() > 10, "{}", s.len());
        assert_eq!(s.first(), Some(&pt(0.0, 0.0)));
        assert_eq!(s.last(), Some(&pt(20.0, 20.0)));
        // Never further than `step` (and a bit) between points...
        for w in s.windows(2) {
            assert!((w[1].x - w[0].x).hypot(w[1].y - w[0].y) <= 1.5);
        }
        // ...and the corner itself is cut.
        assert!(!s.contains(&pt(20.0, 0.0)));
        // A dot and a straight two-point line stay as they are.
        assert_eq!(smooth_stroke(&corner[..2], 1.0), corner[..2].to_vec());
    }

    #[test]
    fn shift_snaps_lines_to_45_degrees() {
        let s = snap_45(pt(0.0, 0.0), pt(10.0, 1.0));
        assert!((s.y).abs() < 1e-4 && (s.x - 10.0499).abs() < 0.01);
        let d = snap_45(pt(0.0, 0.0), pt(10.0, 9.0));
        assert!((d.x - d.y).abs() < 1e-3);
    }

    #[test]
    fn shift_makes_squares_in_any_direction() {
        assert_eq!(square_from(pt(10.0, 10.0), pt(14.0, 30.0)), pt(30.0, 30.0));
        assert_eq!(square_from(pt(10.0, 10.0), pt(4.0, 2.0)), pt(2.0, 2.0));
    }

    #[test]
    fn clicks_without_a_drag_are_not_kept() {
        let m = |shape| Mark {
            page: 0,
            shape,
            color: Rgb8 { r: 0, g: 0, b: 0 },
            width: 2.0,
            opacity: 1.0,
        };
        assert!(!worth_keeping(&m(MarkShape::Line {
            from: pt(1.0, 1.0),
            to: pt(1.5, 1.0),
            arrow: false
        })));
        assert!(worth_keeping(&m(MarkShape::Line {
            from: pt(1.0, 1.0),
            to: pt(9.0, 1.0),
            arrow: true
        })));
        assert!(!worth_keeping(&m(MarkShape::Rect {
            rect: rect_between(pt(0.0, 0.0), pt(1.0, 40.0))
        })));
        // A pen dot is a mark.
        assert!(worth_keeping(&m(MarkShape::Ink {
            strokes: vec![vec![pt(3.0, 3.0)]]
        })));
    }
}
