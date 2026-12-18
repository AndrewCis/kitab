// SPDX-License-Identifier: AGPL-3.0-or-later

//! Markdown in the reader (PLAN.md §3.4, DESIGN.md § Reading area). A
//! document is a list of top-level blocks in the same virtualised list that
//! holds PDF pages, so tabs, the outline, the dock, history and session
//! restore work unchanged. Text reflows in a centred column on the app's own
//! surface; zoom scales the type.
//!
//! Text selection: md_select.rs.

use super::{Reader, ReaderEvent};
use crate::icons::icon;
use crate::style::Style;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, App, Context, Font, FontStyle, FontWeight, Hsla, InteractiveElement,
    InteractiveText, IntoElement, ListOffset, ParentElement, SharedString,
    StatefulInteractiveElement, StrikethroughStyle, Styled, StyledText, TextRun, UnderlineStyle,
    WeakEntity, div, img, prelude::FluentBuilder, px, relative, svg,
};
use kitab_md::{Align, Block, Inline, Item, MdDoc, SpanStyle, Token, TokenKind, plain_text};
use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Reading column width at 100 %.
pub(super) const COLUMN: f32 = 720.0;
/// Body text size at 100 %.
const BODY: f32 = 16.0;
/// Nesting drawn before deeper blocks are drawn flat.
const MAX_DRAW_DEPTH: usize = 12;

pub(super) struct MdState {
    pub doc: Arc<MdDoc>,
    /// The file's text as loaded or last saved (what Edit starts from).
    pub source: Arc<str>,
    /// Source line of each block (see `MdDoc::block_lines`).
    pub block_lines: Vec<usize>,
    /// The editor, while editing.
    pub edit: Option<super::editor::Editor>,
    pub dir: PathBuf,
    /// `<details>` the reader has opened, by block and position.
    pub open_details: HashSet<u64>,
    /// The file's modified time when last read (live reload, `live.rs`).
    pub mtime: Option<std::time::SystemTime>,
    /// Drawn Mermaid diagrams (`mermaid.rs`).
    pub diagrams: super::mermaid::Diagrams,
    /// Diagrams expanded out of the column, by their key (block << 20),
    /// with their zoom and place (`diagram_view.rs`).
    pub expanded: std::collections::HashMap<u64, super::diagram_view::Pan>,
    /// Each wide code block's sideways scroll, by block and position.
    pub code_scroll:
        std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u64, gpui::ScrollHandle>>>,
    /// Column widths the reader set by dragging a table's column edges, by
    /// table (as `code_scroll`), at 100 % (they scale with the text).
    pub col_widths: std::collections::HashMap<u64, Vec<f32>>,
    /// Each table's column widths as last drawn, in window pixels: where a
    /// drag starts from.
    pub col_seen: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u64, Vec<f32>>>>,
    /// The wide tables and code blocks drawn (their `code_scroll` keys), for
    /// the scroll bar pinned to the bottom of the window (`sticky_hbar`).
    pub hbars: std::rc::Rc<std::cell::RefCell<Vec<u64>>>,
    /// The block whose bar `sticky_hbar` is showing: its own bar hides
    /// meanwhile, so the two never show at once.
    pub pinned_hbar: std::rc::Rc<Cell<Option<u64>>>,
    /// A text file that was showing as a book: Back to book (or Esc)
    /// shows it as one again.
    pub from_book: bool,
}

/// A data or text file as a document of one code block: what print, Save as
/// PDF and the outline see (the editor draws the text itself).
pub(super) fn code_doc(lang: kitab_md::code::Lang, text: &str) -> MdDoc {
    use kitab_md::code::Lang;
    let name = match lang {
        Lang::Json | Lang::JsonLines => "json",
        Lang::Ini => "ini",
        Lang::Env => "bash",
        Lang::Log | Lang::Lines | Lang::Csv | Lang::Tsv | Lang::Plain => "",
    };
    // Syntax colours for print only while they're quick to make.
    let tokens = if text.len() <= 256 * 1024 {
        kitab_md::highlight(name, text)
    } else {
        Vec::new()
    };
    MdDoc {
        blocks: vec![kitab_md::Block::Code {
            lang: name.into(),
            text: text.to_string(),
            tokens,
        }],
        block_lines: vec![0],
        aligns: vec![kitab_md::Align::None],
        ..Default::default()
    }
}

/// What a block needs while it draws.
struct Draw<'a> {
    st: &'a Style,
    /// How HTML around the block aligns it (a README's centred top).
    align: Option<kitab_md::Align>,
    scale: f32,
    dir: &'a Path,
    reader: WeakEntity<Reader>,
    /// Find query, lower case, for highlighting.
    query: Option<String>,
    block: usize,
    seq: Cell<u64>,
    open: &'a HashSet<u64>,
    diagrams: &'a super::mermaid::Diagrams,
    expanded: &'a std::collections::HashMap<u64, super::diagram_view::Pan>,
    /// The reader's size, for an expanded diagram's frame.
    viewport: (f32, f32),
    /// The diagram being dragged.
    diagram_drag: Option<super::diagram_view::Target>,
    /// The heading a diagram block sits under (its lightbox's title).
    heading: Option<String>,
    /// Text selection: the selected range, where units report in, and the
    /// next unit's number in this block.
    sel: Option<(super::md_select::End, super::md_select::End)>,
    units: std::rc::Rc<std::cell::RefCell<Vec<super::md_select::Unit>>>,
    texts: std::rc::Rc<
        std::cell::RefCell<std::collections::BTreeMap<super::md_select::Key, SharedString>>,
    >,
    unit: Cell<u32>,
    code_scroll:
        std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u64, gpui::ScrollHandle>>>,
    /// The code block whose scroll bar is being dragged.
    hdrag: Option<u64>,
    col_widths: &'a std::collections::HashMap<u64, Vec<f32>>,
    col_seen: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u64, Vec<f32>>>>,
    /// The table column whose edge is being dragged.
    coldrag: Option<(u64, usize)>,
    hbars: std::rc::Rc<std::cell::RefCell<Vec<u64>>>,
    /// The block whose bar is pinned to the bottom of the window.
    pinned: Option<u64>,
}

impl Draw<'_> {
    /// The next text unit in this block: its key, and its selected part.
    fn unit(&self, len: usize) -> (super::md_select::Key, Option<Range<usize>>) {
        let n = self.unit.get();
        self.unit.set(n + 1);
        let key = (self.block, n);
        let part = self.sel.and_then(|((k0, o0), (k1, o1))| {
            if key < k0 || key > k1 {
                return None;
            }
            let a = if key == k0 { o0.min(len) } else { 0 };
            let b = if key == k1 { o1.min(len) } else { len };
            (a < b).then_some(a..b)
        });
        (key, part)
    }

    /// A drawn unit reports its laid-out text, for hit-testing and copying.
    fn report(&self, key: super::md_select::Key, styled: &StyledText, text: SharedString) {
        self.units.borrow_mut().push(super::md_select::Unit {
            key,
            layout: styled.layout().clone(),
        });
        self.texts.borrow_mut().insert(key, text);
    }

    fn sel_color(&self) -> Hsla {
        self.st.c(|c| c.accent).opacity(0.3)
    }

    fn id(&self, name: &'static str) -> gpui::ElementId {
        let n = self.seq.get();
        self.seq.set(n + 1);
        gpui::ElementId::NamedInteger(name.into(), ((self.block as u64) << 20) | n)
    }
    fn px(&self, v: f32) -> gpui::Pixels {
        px(v * self.scale)
    }
}

/// Base look of a run of text in a block.
#[derive(Clone, Copy)]
struct Base {
    size: f32,
    bold: bool,
    italic: bool,
    color: Hsla,
}

fn sup_char(c: char) -> char {
    match c {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        '+' => '⁺',
        '-' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'n' => 'ⁿ',
        'i' => 'ⁱ',
        c => c,
    }
}

fn sub_char(c: char) -> char {
    match c {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        '+' => '₊',
        '-' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        c => c,
    }
}

fn font(family: impl Into<SharedString>, bold: bool, italic: bool) -> Font {
    let mut f = gpui::font(family);
    if bold {
        f.weight = FontWeight::BOLD;
    }
    if italic {
        f.style = FontStyle::Italic;
    }
    f
}

/// Byte ranges of `query` in `text`, ignoring case (ASCII and simple Unicode).
fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    // Lower-casing can change lengths; only highlight when it didn't.
    if lower.len() != text.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find(query) {
        out.push(from + i..from + i + query.len());
        from += i + query.len().max(1);
    }
    out
}

impl Reader {
    /// Text scale for Markdown (zoom changes the type size). A file without
    /// a zoom of its own, or put back to the default size (Ctrl+2), reads at
    /// the Markdown text size from Settings; Actual size (Ctrl+0) is 100 %.
    /// A wide table (or code block) runs past the bottom of the window: its
    /// sideways scroll bar, pinned to the bottom of the reading area (above
    /// a dock there) while its own is out of sight. The same bar on the same
    /// scroll, so either moves the table. From where things were last frame:
    /// the list lays its blocks out after this.
    pub(super) fn sticky_hbar(&self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let md = self.md.as_ref()?;
        md.pinned_hbar.set(None);
        if md.edit.is_some() || self.status != super::Status::Open {
            md.hbars.borrow_mut().clear();
            return None;
        }
        let drawn = std::mem::take(&mut *md.hbars.borrow_mut());
        let view = self.list.viewport_bounds();
        if view.size.height < px(1.0) {
            return None;
        }
        // Above a dock along the bottom (it floats over the page there).
        let dock = st.shows_dock() && !st.dock_hidden && st.dock == crate::settings::DockAt::Bottom;
        let floor = view.bottom() - px(if dock { 84.0 } else { 14.0 });
        let scrolls = md.code_scroll.borrow();
        // The first (topmost) one that needs it.
        let (key, scroll) = drawn.iter().find_map(|k| {
            let s = scrolls.get(k)?;
            let b = s.bounds();
            let wide = s.max_offset().width > px(1.0);
            // Its top is on screen with some rows to scroll, and its own bar
            // (just under it) is below the floor.
            let pinned = b.top() < floor - px(60.0) && b.bottom() + px(14.0) > floor;
            (wide && pinned).then(|| (*k, s.clone()))
        })?;
        drop(scrolls);
        let b = scroll.bounds();
        let bar = code_hbar(
            key,
            &scroll,
            self.md_hdrag.map(|g| g.key) == Some(key),
            st,
            cx,
        )?;
        md.pinned_hbar.set(Some(key));
        Some(
            gpui::anchored()
                .position(gpui::point(b.left(), floor - px(18.0)))
                .child(
                    div()
                        .id("md-sticky-hbar")
                        // Keeps clicks off the page under it, but hides the
                        // pointer from the reader too: follow a thumb drag
                        // (and its release) here while over the bar.
                        .occlude()
                        .on_mouse_move(cx.listener(|r, e: &gpui::MouseMoveEvent, _, cx| {
                            let Some(g) = r.md_hdrag else { return };
                            if e.pressed_button == Some(gpui::MouseButton::Left) {
                                r.md_hdrag_to(g, f32::from(e.position.x), cx);
                            } else {
                                r.md_hdrag = None;
                                cx.notify();
                            }
                        }))
                        .on_mouse_up(
                            gpui::MouseButton::Left,
                            cx.listener(|r, _, _, cx| {
                                if r.md_hdrag.take().is_some() {
                                    cx.notify();
                                }
                            }),
                        )
                        .w(b.size.width)
                        .pt(px(6.0))
                        .rounded(px(9.0))
                        .bg(st.c(|c| c.raised).opacity(0.92))
                        .shadow(st.well())
                        .child(bar),
                )
                .into_any_element(),
        )
    }

    pub(super) fn md_scale(&self) -> f32 {
        match self.zoom {
            kitab_core::ZoomMode::Custom(z) => z,
            kitab_core::ZoomMode::ActualSize => 1.0,
            kitab_core::ZoomMode::FitWidth | kitab_core::ZoomMode::FitPage => self.md_base,
        }
    }

    /// Follow a link in a Markdown document.
    fn md_follow(&mut self, target: &str, cx: &mut Context<Self>) {
        let Some(md) = self.md.as_ref() else { return };
        if let Some(label) = target.strip_prefix("fn:") {
            let at = md
                .doc
                .blocks
                .iter()
                .position(|b| matches!(b, Block::Footnote { label: l, .. } if l == label));
            if let Some(at) = at {
                self.jump(at, cx);
            }
            return;
        }
        if target.starts_with('#') {
            if let Some(at) = md.doc.anchor(target) {
                self.jump(at, cx);
            }
            return;
        }
        let lower = target.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:")
        {
            cx.open_url(target);
            return;
        }
        // A relative path: open it in Kitab (another tab).
        let path = target.split('#').next().unwrap_or("").replace("%20", " ");
        if !path.is_empty() {
            cx.emit(ReaderEvent::OpenPath(md.dir.join(path)));
        }
    }

    /// Text of block `ix`, for Copy.
    pub(super) fn md_block_text(&self, ix: usize) -> Option<String> {
        let md = self.md.as_ref()?;
        md.doc.blocks.get(ix).map(plain_text)
    }

    pub(super) fn md_element(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let st = self.shared_style(cx);
        let scale = self.md_scale();
        let Some(md) = self.md.as_ref() else {
            return div().into_any_element();
        };
        let Some(block) = md.doc.blocks.get(ix) else {
            // An empty file still gets a page, saying so.
            return div()
                .w_full()
                .pt(px(120.0))
                .flex()
                .justify_center()
                .text_color(st.c(|c| c.faint))
                .child(crate::i18n::tr("This file is empty."))
                .into_any_element();
        };
        // Diagrams in this block are asked for before it draws; an expanded
        // one zoomed in, sharper.
        let mut expanded = false;
        let mut heading = None;
        if let Block::Mermaid(src) = block {
            heading = self.heading_before(ix);
            let src = src.clone();
            self.diagram(&src, &st, cx);
            let key = (ix as u64) << 20;
            if let Some(view) = self.expanded_view(key, &src, &st) {
                expanded = true;
                let want = view.zoom * self.scale_factor;
                self.want_sharp(&src, &st, want, cx);
            }
        }
        let Some(md) = self.md.as_ref() else {
            return div().into_any_element();
        };
        let Some(block) = md.doc.blocks.get(ix) else {
            return div().into_any_element();
        };
        let query = (self.find.open && !self.find.closing && !self.find.query.trim().is_empty())
            .then(|| self.find.query.trim().to_lowercase());
        let d = Draw {
            align: md.doc.aligns.get(ix).copied(),
            st: &st,
            scale,
            dir: &md.dir,
            reader: cx.weak_entity(),
            query,
            block: ix,
            seq: Cell::new(0),
            open: &md.open_details,
            diagrams: &md.diagrams,
            expanded: &md.expanded,
            viewport: self.viewport,
            diagram_drag: self.diagram_drag.map(|g| g.target),
            heading,
            sel: self.md_sel.range(),
            units: self.md_sel.units.clone(),
            texts: self.md_sel.texts.clone(),
            unit: Cell::new(0),
            code_scroll: md.code_scroll.clone(),
            hdrag: self.md_hdrag.map(|g| g.key),
            col_widths: &md.col_widths,
            col_seen: md.col_seen.clone(),
            coldrag: self.md_coldrag.as_ref().map(|g| (g.key, g.col)),
            hbars: md.hbars.clone(),
            pinned: md.pinned_hbar.get(),
        };
        let el = block_el(&d, block, 0, cx);
        // HTML around it can centre or right-align it (a README's top, as
        // GitHub shows it): its images and its text.
        let el = match md.doc.aligns.get(ix).copied() {
            Some(kitab_md::Align::Center) => div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .text_center()
                .child(el)
                .into_any_element(),
            Some(kitab_md::Align::Right) => div()
                .w_full()
                .flex()
                .flex_col()
                .items_end()
                .text_right()
                .child(el)
                .into_any_element(),
            _ => el,
        };
        let last = ix + 1 == md.doc.blocks.len();
        // Read aloud: the block being read is shaded, with a rule beside it.
        let reading = self.speech_block() == Some(ix);
        // Editing: the block with the caret's line is shaded, as the editor
        // shades the line, a little wider than the text.
        let caret = !reading && self.caret_block() == Some(ix);
        let column = div()
            .w_full()
            // An expanded diagram takes the reader's width.
            .when(!expanded, |d| d.max_w(px(COLUMN * scale.max(0.5))))
            .when(caret, |d| {
                d.relative().child(
                    div()
                        .absolute()
                        .top(px(-2.0))
                        .bottom(px(-2.0))
                        .left(px(-10.0))
                        .right(px(-10.0))
                        .rounded(px(4.0))
                        .bg(st.c(|c| c.hover).opacity(0.6)),
                )
            })
            .when(reading, |d| {
                d.bg(st.c(|c| c.accent).opacity(0.10))
                    .border_l_2()
                    .border_color(st.c(|c| c.accent))
                    .rounded(px(4.0))
                    .ml(px(-10.0))
                    .pl(px(8.0))
            })
            .child(el);
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(28.0))
            .pt(px(if ix == 0 { 40.0 + self.top_inset } else { 0.0 }))
            .pb(px(if last { 120.0 } else { 0.0 }))
            // Dragging a table's column edge: the resize cursor all the way.
            .when(self.md_coldrag.is_some(), |d| {
                d.cursor(gpui::CursorStyle::ResizeColumn)
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |r, e: &gpui::MouseDownEvent, window, cx| {
                    // Keys (Ctrl+C, Ctrl+D, …) go to this tab after a click.
                    window.focus(&r.focus);
                    // Editing: the source's caret comes to this block (#37).
                    if r.is_editing() {
                        r.caret_to_block(ix, cx);
                    }
                    r.md_select_down(e, cx)
                }),
            )
            .child(column)
            .into_any_element()
    }
}

fn block_el(d: &Draw, block: &Block, depth: usize, cx: &mut Context<Reader>) -> AnyElement {
    let st = d.st;
    let body = Base {
        size: BODY,
        bold: false,
        italic: false,
        color: st.c(|c| c.read),
    };
    match block {
        Block::Heading { level, content, .. } => {
            let (size, top) = match level {
                1 => (2.0, 28.0),
                2 => (1.55, 26.0),
                3 => (1.28, 22.0),
                4 => (1.12, 18.0),
                5 => (1.0, 16.0),
                _ => (0.92, 16.0),
            };
            let base = Base {
                size: BODY * size,
                bold: true,
                italic: false,
                color: if *level >= 6 {
                    st.c(|c| c.muted)
                } else {
                    st.c(|c| c.text)
                },
            };
            div()
                // The rule under it runs the column's width, centred or not.
                .w_full()
                .pt(d.px(top))
                .pb(d.px(10.0))
                .when(*level <= 2, |el| {
                    el.border_b_1()
                        .border_color(st.c(|c| c.line))
                        .mb(d.px(12.0))
                })
                .child(inline_el(d, content, base, cx))
                .into_any_element()
        }
        Block::Paragraph(content) => div()
            // Inside list items paragraphs sit close (tight lists).
            .pb(d.px(if depth > 0 { 4.0 } else { 14.0 }))
            .child(inline_el(d, content, body, cx))
            .into_any_element(),
        Block::List { start, items } => list_el(d, *start, items, depth, cx),
        Block::Quote(blocks) => div()
            .mb(d.px(14.0))
            .pl(d.px(16.0))
            .border_l_4()
            .border_color(st.c(|c| c.accent).opacity(0.5))
            .italic()
            .text_color(st.c(|c| c.muted))
            .children(blocks_el(d, blocks, depth + 1, cx))
            .into_any_element(),
        Block::Callout { kind, title, body } => callout_el(d, kind, title, body, depth, cx),
        Block::Video { url, title } => video_el(d, url, title),
        Block::Code { lang, text, tokens } => code_el(d, lang, text, tokens, cx),
        Block::Mermaid(src) => mermaid_el(d, src, cx),
        Block::Math(src) => match &*parsed_math(src) {
            Ok(node) => super::math_view::display(d.st, node, BODY * d.scale * 1.15),
            Err(e) => source_box(
                d,
                crate::i18n::tr("Math"),
                &crate::i18n::trf("Can't read this TeX: {error}", &[("error", e)]),
                src,
                true,
            ),
        },
        Block::Table { aligns, head, rows } => table_el(d, aligns, head, rows, cx),
        Block::Rule => div()
            .my(d.px(18.0))
            .h(px(1.0))
            .bg(st.c(|c| c.line))
            .into_any_element(),
        Block::Details {
            summary,
            body: blocks,
        } => details_el(d, summary, blocks, depth, cx),
        Block::Footnote {
            number,
            body: blocks,
            ..
        } => div()
            .flex()
            .gap(d.px(10.0))
            .mt(d.px(4.0))
            .text_size(d.px(BODY * 0.85))
            .text_color(st.c(|c| c.muted))
            .child(div().flex_none().child(format!("{number}.")))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(blocks_el(d, blocks, depth + 1, cx)),
            )
            .into_any_element(),
        Block::Frontmatter(pairs) => {
            let mut grid = div().flex().flex_col().gap(d.px(4.0)).text_size(d.px(13.0));
            for (k, v) in pairs {
                grid = grid.child(
                    div()
                        .flex()
                        .gap(d.px(16.0))
                        .child(
                            div()
                                .w(d.px(120.0))
                                .flex_none()
                                .text_color(st.c(|c| c.faint))
                                .child(k.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(st.c(|c| c.text))
                                .child(v.clone()),
                        ),
                );
            }
            div()
                .mb(d.px(20.0))
                .p(d.px(14.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(st.c(|c| c.line))
                .bg(st.c(|c| c.panel))
                .child(grid)
                .into_any_element()
        }
    }
}

fn blocks_el(
    d: &Draw,
    blocks: &[Block],
    depth: usize,
    cx: &mut Context<Reader>,
) -> Vec<AnyElement> {
    blocks
        .iter()
        .map(|b| {
            // Past the limit, nesting is drawn flat (hostile files).
            let depth = depth.min(MAX_DRAW_DEPTH);
            block_el(d, b, depth, cx)
        })
        .collect()
}

fn list_el(
    d: &Draw,
    start: Option<u64>,
    items: &[Item],
    depth: usize,
    cx: &mut Context<Reader>,
) -> AnyElement {
    let st = d.st;
    let mut col = div()
        .flex()
        .flex_col()
        .gap(d.px(2.0))
        .mb(d.px(if depth > 0 { 2.0 } else { 12.0 }));
    let indent = if depth >= MAX_DRAW_DEPTH { 0.0 } else { 26.0 };
    for (i, item) in items.iter().enumerate() {
        let marker: AnyElement = match (item.task, start) {
            (Some(done), _) => div()
                .mt(d.px(5.0))
                .size(d.px(15.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(if done {
                    st.c(|c| c.accent)
                } else {
                    st.c(|c| c.ring)
                })
                .when(done, |m| m.bg(st.c(|c| c.accent)))
                .when(done, |m| {
                    m.child(
                        svg()
                            .path(icon("check"))
                            .size(d.px(11.0))
                            .text_color(st.c(|c| c.bg)),
                    )
                })
                .into_any_element(),
            (None, Some(n)) => div()
                .text_color(st.c(|c| c.muted))
                .text_size(d.px(BODY))
                .child(format!("{}.", n + i as u64))
                .into_any_element(),
            (None, None) => div()
                .text_color(st.c(|c| c.muted))
                .text_size(d.px(BODY))
                .child(match depth % 3 {
                    0 => "•",
                    1 => "◦",
                    _ => "▪",
                })
                .into_any_element(),
        };
        col = col.child(
            div()
                .flex()
                .child(
                    div()
                        .w(d.px(indent))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .pr(d.px(8.0))
                        .child(marker),
                )
                .child(div().flex_1().min_w_0().children(blocks_el(
                    d,
                    &item.blocks,
                    depth + 1,
                    cx,
                ))),
        );
    }
    col.into_any_element()
}

/// Theme colour for a kind of code token.
pub(crate) fn token_color(st: &Style, kind: TokenKind) -> Hsla {
    if let Some(p) = st.code_palette() {
        let c = match kind {
            TokenKind::Plain => p.plain,
            TokenKind::Keyword => p.keyword,
            TokenKind::String => p.string,
            TokenKind::Comment => p.comment,
            TokenKind::Number => p.number,
            TokenKind::Function => p.function,
            TokenKind::Type => p.type_,
            TokenKind::Tag => p.tag,
            TokenKind::Punctuation => p.punctuation,
        };
        return crate::style::hsla(c);
    }
    match kind {
        TokenKind::Plain => st.c(|c| c.text),
        TokenKind::Keyword => st.c(|c| c.accent),
        TokenKind::String => st.c(|c| c.ok),
        TokenKind::Comment => st.c(|c| c.faint),
        TokenKind::Number => st.c(|c| c.warn),
        TokenKind::Function => st.c(|c| c.read),
        TokenKind::Type => st.c(|c| c.warn).opacity(0.85),
        TokenKind::Tag => st.c(|c| c.bad).opacity(0.85),
        TokenKind::Punctuation => st.c(|c| c.muted),
    }
}

/// One line of code with its colours (token offsets are into the whole block).
fn code_line(d: &Draw, line: &str, at: usize, tokens: &[Token]) -> StyledText {
    let st = d.st;
    let shown = line.replace('\t', "    ");
    let (key, part) = d.unit(shown.len());
    let finish = |runs: Vec<TextRun>| {
        let text = SharedString::from(shown.clone());
        let styled = if runs.is_empty() {
            StyledText::new(text.clone())
        } else {
            StyledText::new(text.clone()).with_runs(super::md_select::select_runs(
                runs,
                part.clone(),
                d.sel_color(),
            ))
        };
        d.report(key, &styled, text);
        styled
    };
    let plain_run = |len: usize| TextRun {
        len,
        font: font(st.code_font(), false, false),
        color: token_color(st, TokenKind::Plain),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    if tokens.is_empty() || shown.len() != line.len() {
        // No colours, or tabs moved the offsets: one plain run (a run only
        // when part of it is selected).
        return finish(if part.is_some() && !shown.is_empty() {
            vec![plain_run(shown.len())]
        } else {
            Vec::new()
        });
    }
    let end = at + line.len();
    let plain = font(st.code_font(), false, false);
    let run = |len: usize, kind: TokenKind| TextRun {
        len,
        font: match kind {
            TokenKind::Comment => font(st.code_font(), false, true),
            TokenKind::Function => font(st.code_font(), true, false),
            _ => plain.clone(),
        },
        color: token_color(st, kind),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut runs = Vec::new();
    let mut pos = at;
    for t in tokens.iter().filter(|t| t.end > at && t.start < end) {
        let (s, e) = (t.start.max(pos), t.end.min(end));
        if s > pos {
            runs.push(run(s - pos, TokenKind::Plain));
        }
        if e > s {
            runs.push(run(e - s, t.kind));
            pos = e;
        }
    }
    if end > pos {
        runs.push(run(end - pos, TokenKind::Plain));
    }
    // Runs must cover the line exactly and end on character boundaries.
    let mut b = 0;
    let ok = runs.iter().all(|r| {
        b += r.len;
        line.is_char_boundary(b)
    }) && b == line.len();
    if ok && !runs.is_empty() {
        finish(runs)
    } else if part.is_some() && !shown.is_empty() {
        finish(vec![plain_run(shown.len())])
    } else {
        finish(Vec::new())
    }
}

fn code_el(
    d: &Draw,
    lang: &str,
    text: &str,
    tokens: &[Token],
    cx: &mut Context<Reader>,
) -> AnyElement {
    let st = d.st;
    let copy_text = text.to_string();
    // Lines wider than the column scroll sideways, with a bar to show it.
    let code_key = ((d.block as u64) << 20) | d.seq.get();
    let scroll = d
        .code_scroll
        .borrow_mut()
        .entry(code_key)
        .or_default()
        .clone();
    let bar = code_hbar(code_key, &scroll, d.hdrag == Some(code_key), st, cx);
    if bar.is_some() {
        d.hbars.borrow_mut().push(code_key);
    }
    let bar = bar.map(|b| own_hbar(d, code_key, b));
    div()
        .mb(d.px(16.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(st.c(|c| c.line))
        .bg(st
            .code_palette()
            .map_or(st.c(|c| c.panel), |p| crate::style::hsla(p.background)))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(d.px(12.0))
                .h(d.px(30.0))
                .border_b_1()
                .border_color(st.c(|c| c.line))
                .text_size(d.px(12.0))
                .text_color(st.c(|c| c.faint))
                .child(div().min_w_0().truncate().child(if lang.is_empty() {
                    "text".to_string()
                } else {
                    lang.to_string()
                }))
                .child({
                    let key = copy_key(&copy_text);
                    let done = copied_recently(key);
                    div()
                        .id(d.id("md-copy"))
                        .group("md-copy")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(d.px(24.0))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .text_color(if done {
                            st.c(|c| c.accent)
                        } else {
                            st.c(|c| c.faint)
                        })
                        .hover(|b| b.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                        .tip(if done {
                            crate::i18n::tr("Copied")
                        } else {
                            crate::i18n::tr("Copy code")
                        })
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                copy_text.clone(),
                            ));
                            // A check for a moment, then back to the copy icon.
                            mark_copied(key, cx);
                        })
                        .child(
                            gpui::svg()
                                .path(crate::icons::icon(if done { "check" } else { "copy" }))
                                .size(d.px(14.0))
                                .text_color(if done {
                                    st.c(|c| c.accent)
                                } else {
                                    st.c(|c| c.faint)
                                })
                                .when(!done, |s| {
                                    s.group_hover("md-copy", |s| s.text_color(st.c(|c| c.text)))
                                }),
                        )
                }),
        )
        .child(
            div()
                .id(d.id("md-code"))
                .overflow_x_scroll()
                .track_scroll(&scroll)
                // A plain wheel scrolls the page, not the block sideways;
                // Shift+wheel (or a sideways swipe) scrolls the block.
                .map(|mut el| {
                    el.style().restrict_scroll_to_axis = Some(true);
                    el
                })
                .on_scroll_wheel({
                    let scroll = scroll.clone();
                    move |e: &gpui::ScrollWheelEvent, window, cx| {
                        if !e.modifiers.shift {
                            return;
                        }
                        let delta = e.delta.pixel_delta(window.line_height());
                        if delta.x.abs() > px(0.0) {
                            return;
                        }
                        let max = scroll.max_offset().width;
                        let mut at = scroll.offset();
                        at.x = (at.x + delta.y).clamp(-max, px(0.0));
                        scroll.set_offset(at);
                        cx.stop_propagation();
                        window.refresh();
                    }
                })
                .p(d.px(14.0))
                // The lines' box is as wide as the longest line (not the
                // column), so there is something to scroll to.
                .flex()
                .child(
                    div()
                        .flex_none()
                        .min_w_full()
                        .whitespace_nowrap()
                        .font_family(st.code_font())
                        .text_size(d.px(BODY * 0.85))
                        .line_height(relative(1.5))
                        .text_color(token_color(st, TokenKind::Plain))
                        .children({
                            let mut at = 0;
                            text.split('\n')
                                .map(|line| {
                                    let el = div()
                                        .min_h(d.px(BODY * 0.85 * 1.5))
                                        .cursor(gpui::CursorStyle::IBeam)
                                        .child(code_line(d, line, at, tokens));
                                    at += line.len() + 1;
                                    el
                                })
                                .collect::<Vec<_>>()
                        }),
                ),
        )
        .children(bar)
        .into_any_element()
}

/// A block's own scroll bar, or while the same bar is pinned to the bottom
/// of the window, an empty space its size (so nothing moves).
fn own_hbar(d: &Draw, key: u64, bar: AnyElement) -> AnyElement {
    if d.pinned == Some(key) {
        div().mx(px(12.0)).mb(px(6.0)).h(px(6.0)).into_any_element()
    } else {
        bar
    }
}

/// The sideways scroll bar under a code block or a table, when it's wider
/// than the column: drag the thumb, or click the track to jump.
fn code_hbar(
    key: u64,
    scroll: &gpui::ScrollHandle,
    held: bool,
    st: &Style,
    cx: &mut Context<Reader>,
) -> Option<AnyElement> {
    let max = f32::from(scroll.max_offset().width);
    let view = f32::from(scroll.bounds().size.width);
    if view < 1.0 {
        // Not measured yet (it just came on screen): look again next frame.
        cx.notify();
        return None;
    }
    if max < 1.0 {
        return None;
    }
    let shown = (view / (view + max)).clamp(0.08, 1.0);
    let at = (-f32::from(scroll.offset().x) / max).clamp(0.0, 1.0);
    let thumb = div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(at * (1.0 - shown)))
        .w(relative(shown))
        .rounded_full()
        .bg(st.c(|c| c.muted).opacity(if held { 0.6 } else { 0.35 }))
        .hover(|d| d.bg(st.c(|c| c.muted).opacity(0.6)));
    let track = div()
        .id(gpui::ElementId::NamedInteger("md-code-bar".into(), key))
        .relative()
        .mx(px(12.0))
        .mb(px(6.0))
        .h(px(6.0))
        .cursor_default()
        .on_mouse_down(gpui::MouseButton::Left, {
            let scroll = scroll.clone();
            cx.listener(move |r, e: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                // Off the thumb: jump so the thumb centres on the pointer.
                let b = scroll.bounds();
                let track_w = f32::from(b.size.width) - 24.0;
                let x = f32::from(e.position.x - b.left()) - 12.0;
                let thumb_w = track_w * shown;
                let left = track_w * at * (1.0 - shown);
                if x < left || x > left + thumb_w {
                    let frac = ((x - thumb_w / 2.0) / (track_w - thumb_w).max(1.0)).clamp(0.0, 1.0);
                    let mut o = scroll.offset();
                    o.x = px(-frac * max);
                    scroll.set_offset(o);
                }
                r.md_hdrag = Some(super::HDrag {
                    key,
                    from_x: f32::from(e.position.x),
                    from_offset: -f32::from(scroll.offset().x),
                });
                cx.notify();
            })
        })
        .child(thumb);
    Some(track.into_any_element())
}

/// A Mermaid diagram: the drawing when ready, a quiet frame meanwhile, the
/// source and the reason when it can't be drawn. Hovering shows its
/// buttons; expanded, it is a frame as wide as the reader, to zoom and move
/// in (`diagram_view.rs`).
fn mermaid_el(d: &Draw, src: &str, cx: &mut Context<Reader>) -> AnyElement {
    use super::diagram_view::{self as dv, Target};
    let st = d.st;
    let key = ((d.block as u64) << 20) | d.seq.get();
    let expanded = d.expanded.get(&key);
    let Some((image, w, h)) = d.diagrams.picture(src, st, d.scale, expanded.is_some()) else {
        return match d.diagrams.map.get(&super::mermaid::key(src, st, d.scale)) {
            Some(super::mermaid::Diagram::Failed(e)) => source_box(
                d,
                crate::i18n::tr("Mermaid diagram"),
                &crate::i18n::trf("Can't draw this: {error}", &[("error", e)]),
                src,
                false,
            ),
            _ => div()
                .mb(d.px(16.0))
                .h(d.px(120.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(st.c(|c| c.line))
                .into_any_element(),
        };
    };
    let reader = d.reader.clone();
    let ix = d.block;
    let title = d
        .heading
        .clone()
        .unwrap_or_else(|| crate::i18n::tr("Mermaid diagram").to_string());
    let open = {
        let (reader, src) = (reader.clone(), src.to_string());
        move |_: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut App| {
            let _ = reader.update(cx, |r, cx| r.open_diagram(&src, ix, window, cx));
        }
    };
    let toggle = {
        let reader = reader.clone();
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            let _ = reader.update(cx, |r, cx| r.toggle_expanded(key, cx));
        }
    };
    let [copy, save] = dv::copy_save("md-diagram-act", src, &title, st, reader.clone());
    let _ = cx;
    // A right-click on it: the page's menu starts with its items.
    let on_menu = {
        let (reader, target) = (
            reader.clone(),
            dv::MenuTarget::Diagram {
                src: src.to_string(),
                ix,
                key,
                title: title.clone(),
                expanded: expanded.is_some(),
            },
        );
        move |_: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut App| {
            let _ = reader.update(cx, |r, _| r.set_menu_target(target.clone()));
        }
    };

    let Some(pan) = expanded else {
        // In the column: at its own size, or shrunk to it keeping its shape.
        let column = COLUMN * d.scale.max(0.5);
        let (full_w, full_h) = (w * d.scale, h * d.scale);
        let shown_w = full_w.min(column);
        let shown_h = full_h * shown_w / full_w.max(1.0);
        let pill = div()
            .absolute()
            .top(px(8.0))
            .right(px(8.0))
            .flex()
            .gap(px(2.0))
            .p(px(3.0))
            .rounded(px(10.0))
            .items_center()
            .bg(st.c(|c| c.raised))
            .shadow(st.float())
            .invisible()
            .group_hover("md-diagram", |s| s.visible())
            // − % +: zooming expands it to the window's width first.
            .child(dv::zoom_group(
                "md-diagram-pill-zoom",
                shown_w / w.max(1.0),
                Target::Inline(key),
                st,
                reader.clone(),
            ))
            .child(dv::divider(st))
            .child(
                dv::tool(
                    d.id("md-diagram-expand"),
                    "fit-width",
                    crate::i18n::tr("Expand to the window's width"),
                    st,
                )
                .on_click(toggle),
            )
            .child(
                dv::tool(
                    d.id("md-diagram-open"),
                    "expand",
                    crate::i18n::tr("Open larger  (double-click)"),
                    st,
                )
                .on_click(open),
            )
            .child(copy)
            .child(save);
        let src_open = src.to_string();
        return div()
            .id(d.id("md-diagram"))
            .group("md-diagram")
            .relative()
            .mb(d.px(16.0))
            .w_full()
            .flex()
            .justify_center()
            .rounded(px(10.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .hover(|s| s.border_color(st.c(|c| c.line)))
            .on_mouse_down(gpui::MouseButton::Right, on_menu)
            .on_mouse_down(
                gpui::MouseButton::Left,
                move |e: &gpui::MouseDownEvent, window, cx| {
                    if e.click_count >= 2 {
                        cx.stop_propagation();
                        let _ =
                            reader.update(cx, |r, cx| r.open_diagram(&src_open, ix, window, cx));
                    }
                },
            )
            .child(
                img(gpui::ImageSource::Render(image))
                    .w(px(shown_w))
                    .h(px(shown_h)),
            )
            .child(pill)
            .into_any_element();
    };

    // Expanded: a frame with a header, the diagram to zoom and move in it.
    let target = Target::Inline(key);
    let (sw, sh) = dv::frame_size(d.viewport, w, h, d.scale);
    let view = pan.shown(w, h, d.scale.max(0.5), (sw, sh));
    let head = div()
        .h(px(dv::FRAME_HEAD))
        .flex()
        .items_center()
        .gap(px(6.0))
        .pl(px(14.0))
        .pr(px(6.0))
        .bg(st.c(|c| c.panel))
        .border_b_1()
        .border_color(st.c(|c| c.line))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(st.c(|c| c.faint))
                .child("mermaid"),
        )
        .child(div().flex_1())
        .child(dv::zoom_group(
            "md-diagram-zoom",
            view.zoom,
            target,
            st,
            reader.clone(),
        ))
        .child(
            dv::tool(d.id("md-diagram-fit"), "focus", crate::i18n::tr("Fit"), st).on_click({
                let reader = reader.clone();
                move |_, _, cx| {
                    let _ = reader.update(cx, |r, cx| r.diagram_fit(target, cx));
                }
            }),
        )
        .child(
            dv::tool(
                d.id("md-diagram-open"),
                "expand",
                crate::i18n::tr("Open larger  (double-click)"),
                st,
            )
            .on_click(open),
        )
        .child(copy)
        .child(save)
        .child(dv::divider(st))
        .child(
            dv::tool(
                d.id("md-diagram-collapse"),
                "collapse",
                crate::i18n::tr("Back to the column"),
                st,
            )
            .on_click(toggle),
        );
    let stage = dv::stage(
        d.id("md-diagram-stage"),
        (image, w, h),
        view,
        pan.stage.clone(),
        target,
        d.diagram_drag == Some(target),
        reader,
    );
    // Its own id: the header's buttons (zoom, Copy, Save) are named inside
    // it, so two expanded diagrams' buttons are never taken for each other.
    div()
        .id(d.id("md-diagram-frame"))
        .on_mouse_down(gpui::MouseButton::Right, on_menu)
        .mb(d.px(16.0))
        .rounded(px(10.0))
        .overflow_hidden()
        .border_1()
        .border_color(st.c(|c| c.line))
        .bg(st.c(|c| c.page))
        .child(head)
        .child(
            div().relative().h(px(sh)).child(stage).child(
                div()
                    .absolute()
                    .left(px(12.0))
                    .bottom(px(10.0))
                    .text_size(px(11.5))
                    .text_color(st.c(|c| c.faint))
                    .child(crate::i18n::tr("Drag to move")),
            ),
        )
        .into_any_element()
}

fn source_box(d: &Draw, title: &'static str, note: &str, src: &str, math: bool) -> AnyElement {
    let st = d.st;
    div()
        .mb(d.px(16.0))
        .p(d.px(14.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(st.c(|c| c.line))
        .flex()
        .flex_col()
        .gap(d.px(8.0))
        .child(
            div()
                .flex()
                .gap(d.px(8.0))
                .text_size(d.px(12.0))
                .child(
                    div()
                        .flex_none()
                        .text_color(st.c(|c| c.accent))
                        .child(title),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(st.c(|c| c.faint))
                        .child(note.to_string()),
                ),
        )
        .child(
            div()
                .font_family(if math {
                    SharedString::from(crate::style::math_font())
                } else {
                    st.code_font()
                })
                .text_size(d.px(BODY * if math { 1.0 } else { 0.85 }))
                .text_color(st.c(|c| c.text))
                .when(math, |el| el.flex().justify_center().italic())
                .children(src.split('\n').map(|l| div().child(l.to_string()))),
        )
        .into_any_element()
}

/// How a table's columns share the reading column. `longest` is each
/// column's longest cell and `word` its longest unbreakable run (a URL, a
/// path), both in characters; `avail` is how many characters fit across.
/// Columns get room by how much they hold, and never less than their
/// longest word. `None` when even that doesn't fit: the table scrolls.
/// The least room a column takes, in characters: its longest word (a long
/// URL or path may still break, so only up to 16 count), a little padding.
fn col_need(word: usize) -> f32 {
    word.clamp(6, 16) as f32 + 4.0
}

fn column_shares(longest: &[usize], word: &[usize], avail: f32) -> Option<Vec<f32>> {
    let n = longest.len();
    if n == 0 || avail <= 0.0 {
        return None;
    }
    // Room each column needs at least (its longest word, a few characters
    // at minimum) and what it would like (its longest cell, within reason).
    let pad = 4.0;
    let need: Vec<f32> = word.iter().map(|&w| col_need(w)).collect();
    let want: Vec<f32> = longest
        .iter()
        .zip(&need)
        .map(|(&l, &m)| ((l.min(70) as f32) + pad).max(m))
        .collect();
    let need_sum: f32 = need.iter().sum();
    if need_sum > avail {
        return None;
    }
    let want_sum: f32 = want.iter().sum();
    let widths: Vec<f32> = if want_sum <= avail {
        // Everything fits on one line: spread the spare room by size.
        want.iter().map(|w| w / want_sum * avail).collect()
    } else {
        // Each column gets what it needs, and the rest goes by how much
        // more it would like.
        let spare = avail - need_sum;
        let extra: Vec<f32> = want.iter().zip(&need).map(|(w, m)| w - m).collect();
        let extra_sum: f32 = extra.iter().sum::<f32>().max(0.001);
        need.iter()
            .zip(&extra)
            .map(|(m, e)| m + spare * e / extra_sum)
            .collect()
    };
    Some(widths.iter().map(|w| w / avail).collect())
}

fn table_el(
    d: &Draw,
    aligns: &[Align],
    head: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
    cx: &mut Context<Reader>,
) -> AnyElement {
    let st = d.st;
    let cols = head
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    // This table's key (its scroll, its column widths), taken before its
    // cells so it stays the same however many links they hold.
    let key = ((d.block as u64) << 20) | d.seq.get();
    d.seq.set(d.seq.get() + 1);
    // Widths the reader dragged the columns to, scaled with the text.
    let user: Option<Vec<f32>> = d
        .col_widths
        .get(&key)
        .filter(|w| w.len() == cols)
        .map(|w| w.iter().map(|x| x * d.scale).collect());
    let base = Base {
        size: BODY * 0.92,
        bold: false,
        italic: false,
        color: st.c(|c| c.read),
    };
    let cell = |content: &[Inline], col: usize, header: bool, cx: &mut Context<Reader>| {
        let align = aligns.get(col).copied().unwrap_or(Align::None);
        div()
            .px(d.px(10.0))
            .py(d.px(6.0))
            .border_b_1()
            .border_color(st.c(|c| c.line))
            .when(header, |c| c.bg(st.c(|c| c.panel)))
            // Text wraps inside its cell; nothing spills into the next one.
            .overflow_hidden()
            .flex()
            .when(align == Align::Center, |c| c.justify_center())
            .when(align == Align::Right, |c| c.justify_end())
            .child(div().min_w_0().max_w_full().child(inline_el(
                d,
                content,
                Base {
                    bold: header,
                    ..base
                },
                cx,
            )))
    };
    // How much each column holds, in characters: its longest cell and its
    // longest word (which can't wrap).
    let mut longest = vec![0usize; cols];
    let mut word = vec![0usize; cols];
    for row in std::iter::once(head).chain(rows.iter().map(Vec::as_slice)) {
        for (i, c) in row.iter().enumerate().take(cols) {
            let text = kitab_md::inline_text(c);
            longest[i] = longest[i].max(text.chars().count());
            let w = text
                .split_whitespace()
                .map(|w| w.chars().count())
                .max()
                .unwrap_or(0);
            word[i] = word[i].max(w);
        }
    }
    // About how many characters fit across the reading column.
    // Bold header text and wide letters run wider than the average: err
    // on the generous side, so a short word never breaks mid-word.
    let char_w = BODY * 0.92 * 0.62 * d.scale;
    let avail = (COLUMN * d.scale - cols as f32 * 20.0 * d.scale) / char_w;
    let shares = column_shares(&longest, &word, avail);
    // Too wide even so: columns as wide as their text (within reason), and
    // the table scrolls sideways in its own box.
    let fixed: Vec<f32> = longest
        .iter()
        .zip(&word)
        .map(|(&l, &w)| {
            let chars = l.min(48).max(w.min(60)) as f32;
            (chars * char_w + 20.0 * d.scale).clamp(90.0 * d.scale, 440.0 * d.scale)
        })
        .collect();
    let wide = shares.is_none() || user.is_some();
    // Each column's least width in pixels: a narrower window scrolls the
    // table rather than breaking short words.
    let mins: Vec<f32> = word
        .iter()
        .map(|&w| col_need(w) * char_w + 20.0 * d.scale)
        .collect();
    let min_total: f32 = mins.iter().sum();
    let sized = |c: gpui::Div, i: usize| match (&user, &shares) {
        // As wide as the reader made it.
        (Some(u), _) => c.w(px(u.get(i).copied().unwrap_or(160.0))).flex_none(),
        // Its share of the row to start from; it gives way when the row is
        // tight, but never below what its longest word needs.
        (None, Some(s)) => c
            .flex_basis(gpui::relative(s.get(i).copied().unwrap_or(0.0)))
            .flex_grow()
            .flex_shrink()
            .min_w(px(mins.get(i).copied().unwrap_or(60.0))),
        (None, None) => c.w(px(fixed.get(i).copied().unwrap_or(160.0))).flex_none(),
    };
    // The right edge of each header cell: drag it to make the column wider
    // or narrower, double-click it for the widths Kitab chose.
    let accent = st.c(|c| c.accent);
    let edge = |i: usize, cx: &mut Context<Reader>| {
        let held = d.coldrag == Some((key, i));
        let seen = d.col_seen.clone();
        div()
            .id(gpui::ElementId::Name(
                format!("md-col-edge-{key}-{i}").into(),
            ))
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(6.0))
            .cursor(gpui::CursorStyle::ResizeColumn)
            .when(held, |e| e.bg(accent.opacity(0.6)))
            .when(!held, |e| e.hover(|h| h.bg(accent.opacity(0.35))))
            .tip(crate::i18n::tr(
                "Drag to resize the column. Double-click for the automatic widths",
            ))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |r, e: &gpui::MouseDownEvent, _, cx| {
                    // Not the start of a text selection.
                    cx.stop_propagation();
                    if e.click_count >= 2 {
                        r.md_coldrag = None;
                        if let Some(md) = r.md.as_mut() {
                            md.col_widths.remove(&key);
                        }
                    } else if let Some(from) = seen.borrow().get(&key).cloned() {
                        r.md_coldrag = Some(super::ColDrag {
                            key,
                            col: i,
                            from_x: f32::from(e.position.x),
                            from,
                        });
                    }
                    cx.notify();
                }),
            )
    };
    let mut table = div()
        .flex()
        .flex_col()
        .when(wide, |t| {
            let w: f32 = user.as_ref().unwrap_or(&fixed).iter().sum();
            t.w(px(w))
        })
        .when(!wide, |t| t.w_full().min_w(px(min_total)));
    // The header's cells as drawn: where a column drag starts from.
    let seen = d.col_seen.clone();
    let mut head_row = div()
        .group("md-thead")
        .flex()
        .w_full()
        .on_children_prepainted(move |b, _, _| {
            let w: Vec<f32> = b.iter().map(|b| f32::from(b.size.width)).collect();
            seen.borrow_mut().insert(key, w);
        });
    for i in 0..cols {
        let empty = Vec::new();
        let c = cell(head.get(i).unwrap_or(&empty), i, true, cx)
            .relative()
            // The edge before it, shown while the pointer is over the header
            // so it's plain where to grab. Drawn at this cell's left (over
            // its background, which would hide a line at the last one's right).
            .when(i > 0, |c| {
                c.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.0))
                        .bottom(px(8.0))
                        .w(px(1.0))
                        .bg(st.c(|c| c.muted).opacity(0.45))
                        .invisible()
                        .group_hover("md-thead", |d| d.visible()),
                )
            })
            .child(edge(i, cx));
        head_row = head_row.child(sized(c, i));
    }
    // A table without a header row (AsciiDoc's often are) keeps the row for
    // its column widths, drawn with no height.
    if head.is_empty() {
        head_row = head_row.h(px(0.0)).overflow_hidden();
    }
    table = table.child(head_row);
    for (r, row) in rows.iter().enumerate() {
        let mut line = div().flex().w_full();
        for i in 0..cols {
            let empty = Vec::new();
            let c = cell(row.get(i).unwrap_or(&empty), i, false, cx);
            // Alternate rows get a faint tint (md-viewer-pwa).
            line = line.child(sized(
                c.when(r % 2 == 1, |c| c.bg(st.c(|c| c.hover).opacity(0.5))),
                i,
            ));
        }
        table = table.child(line);
    }
    let grid = table;
    // Wider than the column: it scrolls sideways, with a bar under it to
    // show there's more and to drag (as code blocks do).
    let scroll = d.code_scroll.borrow_mut().entry(key).or_default().clone();
    // A little air between the last row and the bar.
    let bar = code_hbar(key, &scroll, d.hdrag == Some(key), st, cx).map(|b| {
        div()
            .pt(px(6.0))
            .child(own_hbar(d, key, b))
            .into_any_element()
    });
    if bar.is_some() {
        d.hbars.borrow_mut().push(key);
    }
    let boxed = div()
        .mb(d.px(16.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(st.c(|c| c.line))
        .overflow_hidden()
        // Columns the reader sized: the box fits the table (up to the page's
        // width, then it scrolls), with no empty strip beside a narrower one.
        .when(user.is_some(), |b| b.max_w_full())
        .child(
            div()
                .id(gpui::ElementId::NamedInteger("md-table".into(), key))
                .overflow_x_scroll()
                .track_scroll(&scroll)
                // The wheel scrolls the page; Shift+wheel or a sideways swipe this box.
                .map(|mut el| {
                    el.style().restrict_scroll_to_axis = Some(true);
                    el
                })
                .on_scroll_wheel({
                    let scroll = scroll.clone();
                    move |e: &gpui::ScrollWheelEvent, window, cx| {
                        if !e.modifiers.shift {
                            return;
                        }
                        let delta = e.delta.pixel_delta(window.line_height());
                        if delta.x.abs() > px(0.0) {
                            return;
                        }
                        let max = scroll.max_offset().width;
                        let mut at = scroll.offset();
                        at.x = (at.x + delta.y).clamp(-max, px(0.0));
                        scroll.set_offset(at);
                        cx.stop_propagation();
                        window.refresh();
                    }
                })
                .child(grid),
        )
        .children(bar);
    if user.is_some() {
        div().flex().child(boxed).into_any_element()
    } else {
        boxed.into_any_element()
    }
}

/// A callout (`> [!tip] Title`): a box tinted with its kind's colour, the
/// title in that colour above the body. Colours are the theme's own tokens,
/// so every theme draws them.
fn callout_el(
    d: &Draw,
    kind: &str,
    title: &[Inline],
    body: &[Block],
    depth: usize,
    cx: &mut Context<Reader>,
) -> AnyElement {
    use kitab_md::CalloutTone;
    let st = d.st;
    let tone = kitab_md::callout_tone(kind);
    let colour = match tone {
        CalloutTone::Accent => st.c(|c| c.accent),
        CalloutTone::Ok => st.c(|c| c.ok),
        CalloutTone::Warn => st.c(|c| c.warn),
        CalloutTone::Bad => st.c(|c| c.bad),
        CalloutTone::Muted => st.c(|c| c.muted),
    };
    let glyph = match tone {
        CalloutTone::Accent => "info",
        CalloutTone::Ok => "check",
        CalloutTone::Warn | CalloutTone::Bad => "alert",
        CalloutTone::Muted => "note",
    };
    let base = Base {
        size: BODY,
        bold: true,
        italic: false,
        color: colour,
    };
    let heading = if title.is_empty() {
        let label = kitab_md::callout_label(kind);
        div()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(colour)
            .child(crate::i18n::tr_any(&label).to_string())
            .into_any_element()
    } else {
        inline_el(d, title, base, cx)
    };
    div()
        .mb(d.px(14.0))
        .px(d.px(14.0))
        .py(d.px(10.0))
        .rounded(px(8.0))
        .border_l_4()
        .border_color(colour)
        .bg(colour.opacity(0.08))
        .child(
            div()
                .flex()
                .items_center()
                .gap(d.px(8.0))
                .when(!body.is_empty(), |el| el.mb(d.px(6.0)))
                .child(
                    svg()
                        .flex_none()
                        .path(icon(glyph))
                        .size(d.px(16.0))
                        .text_color(colour),
                )
                .child(div().flex_1().min_w_0().child(heading)),
        )
        .children(blocks_el(d, body, depth + 1, cx))
        .into_any_element()
}

/// A YouTube video: a card that opens it in the browser. Nothing is loaded
/// from YouTube (no player, no thumbnail), so reading stays offline and
/// private.
fn video_el(d: &Draw, url: &str, title: &str) -> AnyElement {
    let st = d.st;
    let open = url.to_string();
    let label = if title.is_empty() {
        crate::i18n::tr("YouTube video").to_string()
    } else {
        title.to_string()
    };
    let at = url.split_once("&t=").and_then(|(_, t)| start_label(t));
    // A player's dark frame on every theme: the desk on dark themes, the
    // text colour (near black) on light ones, with the page colour on it.
    let light = st.theme.appearance == kitab_theme::Appearance::Light;
    let frame = if light {
        st.c(|c| c.text)
    } else {
        st.c(|c| c.desk)
    };
    let ink = if light {
        st.c(|c| c.page)
    } else {
        st.c(|c| c.text)
    };
    let soft = if light {
        st.ca(|c| c.page, 0.7)
    } else {
        st.c(|c| c.muted)
    };
    let chip = |text: String| {
        div()
            .flex()
            .items_center()
            .gap(d.px(5.0))
            .px(d.px(8.0))
            .py(d.px(3.0))
            .rounded(px(6.0))
            .bg(st.ca(|c| c.scrim, 0.9))
            .text_size(d.px(12.0))
            .text_color(ink)
            .child(text)
    };
    let mut frame_el = div()
        .id(d.id("md-video"))
        .group("md-video")
        .relative()
        .mb(d.px(14.0))
        .w(d.px(480.0))
        .max_w(gpui::relative(1.0))
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(frame)
        .border_1()
        .border_color(st.c(|c| c.line))
        .cursor_pointer()
        .tip(crate::i18n::trf(
            "Play in your browser: {url}",
            &[("url", url)],
        ))
        .on_click(move |_, _, cx: &mut App| cx.open_url(&open));
    frame_el.style().aspect_ratio = Some(16.0 / 9.0);
    frame_el
        // Darker than the page, as a player is.
        .when(!light, |el| {
            el.child(div().absolute().inset_0().bg(st.ca(|c| c.scrim, 0.8)))
        })
        // The title, along the top as a player shows it.
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .px(d.px(16.0))
                .pt(d.px(14.0))
                .flex()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(d.px(BODY))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(ink)
                        .child(label),
                ),
        )
        // The play button in the middle.
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(d.px(68.0))
                        .h(d.px(48.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(d.px(14.0))
                        .bg(st.ca(|c| c.bad, 0.92))
                        .group_hover("md-video", |s| s.bg(st.c(|c| c.bad)))
                        .child(
                            svg()
                                .path(icon("play"))
                                .size(d.px(22.0))
                                .text_color(gpui::white()),
                        ),
                ),
        )
        // Where it plays, and from when.
        .child(
            div()
                .absolute()
                .left_0()
                .w_full()
                .bottom_0()
                .px(d.px(12.0))
                .pb(d.px(12.0))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(d.px(12.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(soft)
                        .child("YouTube"),
                )
                .child(
                    chip(match at {
                        Some(t) => crate::i18n::trf("Starts at {time}", &[("time", &t)]),
                        None => crate::i18n::tr("Opens in browser").to_string(),
                    })
                    .child(
                        svg()
                            .path(icon("external"))
                            .size(d.px(12.0))
                            .text_color(ink),
                    ),
                ),
        )
        .into_any_element()
}

/// A start time (`90`, `90s`, `1m30s`, `1h2m3s`) as a clock: `1:30`,
/// `1:02:03`. `None` for zero or anything else.
fn start_label(t: &str) -> Option<String> {
    let mut secs: u64 = 0;
    let mut num: u64 = 0;
    let mut digits = false;
    for ch in t.chars() {
        match ch {
            '0'..='9' => {
                num = num
                    .checked_mul(10)?
                    .checked_add(u64::from(ch as u8 - b'0'))?;
                digits = true;
            }
            'h' | 'm' | 's' if digits => {
                let unit = match ch {
                    'h' => 3600,
                    'm' => 60,
                    _ => 1,
                };
                secs = secs.checked_add(num.checked_mul(unit)?)?;
                num = 0;
                digits = false;
            }
            _ => return None,
        }
    }
    secs = secs.checked_add(num)?;
    if secs == 0 || secs > 100 * 3600 {
        return None;
    }
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    Some(if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    })
}

#[cfg(test)]
mod video_tests {
    use super::start_label;

    #[test]
    fn start_times_read_as_a_clock() {
        assert_eq!(start_label("43").as_deref(), Some("0:43"));
        assert_eq!(start_label("90s").as_deref(), Some("1:30"));
        assert_eq!(start_label("1m30s").as_deref(), Some("1:30"));
        assert_eq!(start_label("1h2m3s").as_deref(), Some("1:02:03"));
        for bad in ["", "0", "m", "1x", "99999999999999999999999"] {
            assert_eq!(start_label(bad), None, "{bad}");
        }
    }
}

fn details_el(
    d: &Draw,
    summary: &[Inline],
    blocks: &[Block],
    depth: usize,
    cx: &mut Context<Reader>,
) -> AnyElement {
    let st = d.st;
    let key = ((d.block as u64) << 20) | d.seq.get();
    let open = d.open.contains(&key);
    let reader = d.reader.clone();
    let base = Base {
        size: BODY,
        bold: true,
        italic: false,
        color: st.c(|c| c.text),
    };
    div()
        .mb(d.px(14.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(st.c(|c| c.line))
        .child(
            div()
                .id(d.id("md-details"))
                .flex()
                .items_center()
                .gap(d.px(8.0))
                .px(d.px(12.0))
                .py(d.px(8.0))
                .cursor_pointer()
                .hover(|h| h.bg(st.hover_bg()))
                .on_click(move |_, _, cx| {
                    let _ = reader.update(cx, |r, cx| {
                        if let Some(md) = r.md.as_mut()
                            && !md.open_details.remove(&key)
                        {
                            md.open_details.insert(key);
                        }
                        cx.notify();
                    });
                })
                .child(
                    svg()
                        .path(icon(if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        }))
                        .size(d.px(14.0))
                        .text_color(st.c(|c| c.muted)),
                )
                // A long summary wraps beside its arrow.
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(inline_el(d, summary, base, cx)),
                ),
        )
        .when(open, |el| {
            el.child(div().px(d.px(14.0)).pt(d.px(6.0)).children(blocks_el(
                d,
                blocks,
                depth + 1,
                cx,
            )))
        })
        .into_any_element()
}

/// A run of inline content as wrapped text, with links clickable. Images
/// split the run and show on their own line.
fn inline_el(d: &Draw, inlines: &[Inline], base: Base, cx: &mut Context<Reader>) -> AnyElement {
    let mut parts: Vec<AnyElement> = Vec::new();
    let mut start = 0;
    for (i, inl) in inlines.iter().enumerate() {
        if let Inline::Image {
            src,
            alt,
            width,
            height,
        } = inl
        {
            if i > start && !blank(&inlines[start..i]) {
                parts.push(text_el(d, &inlines[start..i], base, cx));
            }
            parts.push(image_el(d, src, alt, (*width, *height)));
            start = i + 1;
        }
    }
    // Only whitespace beside an image (the line break after an HTML
    // `<img>`) isn't a line of its own: it left a tall gap under a logo.
    if start < inlines.len() && !(start > 0 && blank(&inlines[start..])) {
        parts.push(text_el(d, &inlines[start..], base, cx));
    }
    if parts.len() == 1 {
        parts.pop().unwrap_or_else(|| div().into_any_element())
    } else {
        div()
            .flex()
            .flex_col()
            .when(d.align == Some(kitab_md::Align::Center), |c| {
                c.items_center()
            })
            .when(d.align == Some(kitab_md::Align::Right), |c| c.items_end())
            .gap(d.px(8.0))
            .children(parts)
            .into_any_element()
    }
}

/// Whether a run of inlines shows nothing: whitespace and line breaks.
fn blank(inlines: &[Inline]) -> bool {
    inlines.iter().all(|i| match i {
        Inline::Text { text, .. } => text.trim().is_empty(),
        Inline::Break => true,
        _ => false,
    })
}

/// `size`: an HTML `<img>`'s width and height in CSS pixels, if it gave
/// them; scaled like the rest of the page, never wider than the column.
fn image_el(d: &Draw, src: &str, alt: &str, size: (Option<f32>, Option<f32>)) -> AnyElement {
    let st = d.st;
    let lower = src.to_ascii_lowercase();
    // Its text starts at its own edge: centred text in a box sized to it
    // centres across the whole column and spilled out of the box (a
    // README's centred badges). The box itself goes where the block aligns.
    let placeholder = |text: String| {
        div()
            .text_left()
            .my(d.px(6.0))
            .px(d.px(12.0))
            .py(d.px(10.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(st.c(|c| c.line))
            .text_size(d.px(13.0))
            .text_color(st.c(|c| c.faint))
            .child(text)
            .into_any_element()
    };
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let host = src.split('/').nth(2).unwrap_or(src);
        return placeholder(if alt.is_empty() {
            crate::i18n::trf("Remote image from {host} is blocked.", &[("host", host)])
        } else {
            crate::i18n::trf(
                "Remote image from {host} is blocked. {alt}",
                &[("host", host), ("alt", alt)],
            )
        });
    }
    let clean = src
        .split(['?', '#'])
        .next()
        .unwrap_or(src)
        .replace("%20", " ");
    let path = d.dir.join(&clean);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let media = match ext.as_str() {
        "mp4" | "webm" | "ogv" | "mov" | "m4v" => Some(crate::i18n::tr("Video")),
        "mp3" | "wav" | "ogg" | "oga" | "m4a" | "aac" | "flac" => Some(crate::i18n::tr("Audio")),
        _ => None,
    };
    if let Some(kind) = media {
        // Kitab doesn't play media: offer the system's player (md-viewer-pwa
        // shows a player here).
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let exists = is_file(&path);
        return div()
            .id(d.id("md-media"))
            .my(d.px(6.0))
            .px(d.px(12.0))
            .py(d.px(10.0))
            .flex()
            .items_center()
            .gap(d.px(10.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(st.c(|c| c.line))
            .text_size(d.px(13.0))
            .text_color(st.c(|c| c.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{kind}: {name}")),
            )
            .when(exists, |el| {
                el.child(
                    div()
                        .flex_none()
                        .text_color(st.c(|c| c.accent))
                        .cursor_pointer()
                        .child(crate::i18n::tr("Open"))
                        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx: &mut App| {
                            cx.open_with_system(&path)
                        }),
                )
            })
            .when(!exists, |el| el.child(crate::i18n::tr("(not found)")))
            .into_any_element();
    }
    if is_file(&path) {
        let (w, h) = size;
        let (reader, at) = (d.reader.clone(), path.clone());
        img(path)
            // A right-click on it: the page's menu starts with its items.
            .on_mouse_down(gpui::MouseButton::Right, move |_, _, cx: &mut App| {
                let target = super::diagram_view::MenuTarget::Image(at.clone());
                let _ = reader.update(cx, |r, _| r.set_menu_target(target));
            })
            .max_w_full()
            .when_some(w, |el, w| el.w(d.px(w)))
            .when_some(h, |el, h| el.h(d.px(h)))
            .rounded(px(6.0))
            .into_any_element()
    } else {
        placeholder(crate::i18n::trf(
            "Image not found: {what}",
            &[("what", if alt.is_empty() { src } else { alt })],
        ))
    }
}

/// TeX parsed once, not every frame a block is on screen (the cache is
/// small and starts over when full).
fn parsed_math(src: &str) -> std::rc::Rc<Result<kitab_md::math::Node, String>> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    thread_local! {
        static MATH: RefCell<HashMap<String, Rc<Result<kitab_md::math::Node, String>>>> =
            RefCell::new(HashMap::new());
    }
    MATH.with_borrow_mut(|m| {
        if let Some(hit) = m.get(src) {
            return hit.clone();
        }
        if m.len() >= 1024 {
            m.clear();
        }
        let parsed = Rc::new(kitab_md::math::parse(src));
        m.insert(src.to_string(), parsed.clone());
        parsed
    })
}

/// Whether a picture's file is there, asked of the disk at most every two
/// seconds per file rather than every frame (a slow or network drive would
/// stall scrolling).
fn is_file(path: &Path) -> bool {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};
    thread_local! {
        static SEEN: RefCell<HashMap<PathBuf, (bool, Instant)>> = RefCell::new(HashMap::new());
    }
    SEEN.with_borrow_mut(|m| {
        if let Some(&(there, at)) = m.get(path)
            && at.elapsed() < Duration::from_secs(2)
        {
            return there;
        }
        if m.len() >= 512 {
            m.clear();
        }
        let there = path.is_file();
        m.insert(path.to_path_buf(), (there, Instant::now()));
        there
    })
}

fn text_el(d: &Draw, inlines: &[Inline], base: Base, _cx: &mut Context<Reader>) -> AnyElement {
    let st = d.st;
    let mut text = String::new();
    let mut runs: Vec<TextRun> = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let highlight = st.c(|c| c.highlight);
    let mut push = |text: &mut String, piece: &str, style: SpanStyle, link: Option<&String>| {
        if piece.is_empty() {
            return;
        }
        // Inline math as one line of Unicode (x², α ≤ β); TeX that can't be
        // read stays as its source, marked.
        let mut bad_math = false;
        let piece: String = if style.math {
            match &*parsed_math(piece) {
                Ok(node) => kitab_md::math::to_line(node),
                Err(_) => {
                    bad_math = true;
                    format!("${piece}$ ⚠")
                }
            }
        } else if style.sup {
            piece.chars().map(sup_char).collect()
        } else if style.sub {
            piece.chars().map(sub_char).collect()
        } else {
            piece.to_string()
        };
        let mono = style.code || style.kbd;
        let family: SharedString = if mono {
            st.code_font()
        } else if style.math {
            crate::style::math_font().into()
        } else {
            st.md_family()
        };
        let color = if bad_math {
            st.c(|c| c.bad)
        } else if link.is_some() {
            st.c(|c| c.accent)
        } else if mono {
            st.c(|c| c.text)
        } else {
            base.color
        };
        let bg = (mono).then(|| st.c(|c| c.hover));
        let font = font(
            family,
            base.bold || style.bold,
            base.italic || style.italic || style.math,
        );
        let at = text.len();
        // Find hits get the highlight colour.
        let hits = d
            .query
            .as_deref()
            .map(|q| matches(&piece, q))
            .unwrap_or_default();
        let mut cursor = 0;
        let add = |len: usize, hit: bool, runs: &mut Vec<TextRun>| {
            if len == 0 {
                return;
            }
            runs.push(TextRun {
                len,
                font: font.clone(),
                color,
                background_color: if hit { Some(highlight) } else { bg },
                underline: link.map(|_| UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(st.c(|c| c.accent).opacity(0.5)),
                    wavy: false,
                }),
                strikethrough: style.strike.then(|| StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(color),
                }),
            });
        };
        for h in hits {
            add(h.start - cursor, false, &mut runs);
            add(h.end - h.start, true, &mut runs);
            cursor = h.end;
        }
        add(piece.len() - cursor, false, &mut runs);
        text.push_str(&piece);
        if let Some(l) = link {
            links.push((at..text.len(), l.clone()));
        }
    };
    for inl in inlines {
        match inl {
            Inline::Text {
                text: t,
                style,
                link,
            } => push(&mut text, t, *style, link.as_ref()),
            Inline::Break => push(&mut text, "\n", SpanStyle::default(), None),
            Inline::FootnoteRef { label, number } => {
                let target = format!("fn:{label}");
                let sup = SpanStyle {
                    sup: true,
                    ..SpanStyle::default()
                };
                push(&mut text, &number.to_string(), sup, Some(&target));
            }
            Inline::Image { .. } => {}
        }
    }
    if text.is_empty() {
        return div().into_any_element();
    }
    let rtl = starts_right_to_left(&text);
    let (key, part) = d.unit(text.len());
    let runs = super::md_select::select_runs(runs, part, d.sel_color());
    let text = SharedString::from(text);
    let styled = StyledText::new(text.clone()).with_runs(runs);
    d.report(key, &styled, text.clone());
    let container = div()
        .cursor(gpui::CursorStyle::IBeam)
        .text_size(d.px(base.size))
        .line_height(relative(1.6))
        .font_family(d.st.md_family())
        // A paragraph whose first strong letter is Arabic or Hebrew reads from the right.
        .when(rtl, |c| c.text_right());
    if links.is_empty() {
        return container.child(styled).into_any_element();
    }
    let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
    let targets: Vec<String> = links.into_iter().map(|(_, t)| t).collect();
    // A right-click on a link out of the document: the page menu starts
    // with its items (Copy link…). Where it landed, from the text's layout.
    let layout = styled.layout().clone();
    let on_menu = {
        let (reader, ranges, targets, text) = (
            d.reader.clone(),
            ranges.clone(),
            targets.clone(),
            text.clone(),
        );
        move |e: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut App| {
            let Ok(at) = layout.index_for_position(e.position) else {
                return;
            };
            let Some(i) = ranges.iter().position(|r| r.contains(&at)) else {
                return;
            };
            let uri = targets[i].clone();
            if !super::layer::safe_uri(&uri) {
                return;
            }
            let words = text.get(ranges[i].clone()).unwrap_or_default().to_string();
            let _ = reader.update(cx, |r, _| {
                r.set_menu_target(super::diagram_view::MenuTarget::Link { uri, text: words })
            });
        }
    };
    let reader = d.reader.clone();
    container
        .on_mouse_down(gpui::MouseButton::Right, on_menu)
        .child(InteractiveText::new(d.id("md-text"), styled).on_click(
            ranges,
            move |i, _, cx: &mut App| {
                if let Some(t) = targets.get(i).cloned() {
                    let _ = reader.update(cx, |r, cx| r.md_follow(&t, cx));
                }
            },
        ))
        .into_any_element()
}

/// Source lines of a parsed document's blocks.
pub(super) fn block_lines(_text: &str, doc: &MdDoc) -> Vec<usize> {
    doc.block_lines.clone()
}

impl Reader {
    /// A re-parse (after an edit) replaces the preview, keeping its place.
    pub(super) fn show_parsed(&mut self, doc: MdDoc, lines: Vec<usize>, cx: &mut Context<Self>) {
        // The text changed: a selection in the old text means nothing now.
        self.md_sel.reset();
        let Some(md) = self.md.as_mut() else { return };
        let top = self.list.logical_scroll_top();
        let count = doc.blocks.len().max(1);
        if let Some(info) = self.info.as_mut() {
            info.outline = outline(&doc);
            info.page_count = count as u32;
            info.title = doc.title.clone().or(info.title.take());
        }
        md.doc = Arc::new(doc);
        md.block_lines = lines;
        if let Some(edit) = md.edit.as_ref() {
            edit.preview_changed();
        }
        self.list.reset(count);
        self.list.scroll_to(ListOffset {
            item_ix: top.item_ix.min(count - 1),
            offset_in_item: top.offset_in_item,
        });
        cx.emit(ReaderEvent::PageChanged);
        cx.notify();
    }

    /// "Edit" over a Markdown document, top right (hidden while editing).
    pub(super) fn edit_button(&self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.md.is_none() || self.is_editing() || self.status != super::Status::Open {
            return None;
        }
        Some(
            div()
                .absolute()
                .top(px(14.0 + self.top_inset))
                .right(px(22.0))
                .child(
                    div()
                        .id("md-edit")
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(30.0))
                        .px(px(12.0))
                        .rounded(px(9.0))
                        .bg(st.c(|c| c.raised))
                        .shadow(st.float())
                        .border_1()
                        .border_color(st.c(|c| c.line))
                        .text_size(px(12.5))
                        .text_color(st.c(|c| c.text))
                        .cursor_pointer()
                        .hover(|b| b.bg(st.raised_hover()))
                        .tip(crate::i18n::tr("Edit this file  Ctrl+E"))
                        .on_click(cx.listener(|r, _, window, cx| r.toggle_edit(window, cx)))
                        .child(
                            svg()
                                .path(icon("edit"))
                                .size(px(14.0))
                                .text_color(st.c(|c| c.accent)),
                        )
                        .child(crate::i18n::tr("Edit")),
                )
                .into_any_element(),
        )
    }
}

/// Reveal block `ix` near the top of the view (find, anchors).
pub(super) fn reveal_block(r: &mut Reader, ix: usize) {
    r.list.scroll_to(ListOffset {
        item_ix: ix,
        offset_in_item: px(0.0),
    });
}

/// The outline as `OutlineItem`s, nested by heading level.
pub(super) fn outline(doc: &MdDoc) -> Vec<kitab_core::OutlineItem> {
    fn build(hs: &[kitab_md::Heading], i: &mut usize, parent: u8) -> Vec<kitab_core::OutlineItem> {
        let mut out = Vec::new();
        while let Some(h) = hs.get(*i).filter(|h| h.level > parent) {
            *i += 1;
            let children = build(hs, i, h.level);
            out.push(kitab_core::OutlineItem {
                title: h.text.clone(),
                page: Some(h.block as u32),
                y: None,
                uri: None,
                open: true,
                children,
            });
        }
        out
    }
    let mut i = 0;
    let mut out = Vec::new();
    // A heading shallower than the first one starts a new run at the top.
    while i < doc.outline.len() {
        out.extend(build(&doc.outline, &mut i, 0));
    }
    out
}

/// Whether the first letter with a direction is right-to-left (Hebrew,
/// Arabic, Syriac, Thaana, N'Ko and their presentation forms).
fn starts_right_to_left(text: &str) -> bool {
    for c in text.chars() {
        let u = c as u32;
        let rtl = matches!(u, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF);
        if rtl {
            return true;
        }
        if c.is_alphabetic() {
            return false;
        }
    }
    false
}

/// Show "Copied" (a check) on the Copy button of `key` for a moment.
pub(super) fn mark_copied(key: u64, cx: &mut App) {
    if let Ok(mut c) = COPIED.lock() {
        *c = Some((key, std::time::Instant::now()));
    }
    cx.refresh_windows();
    let timer = cx.background_executor().timer(COPIED_FOR);
    cx.spawn(async move |cx| {
        timer.await;
        let _ = cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// How long a code block's Copy says "Copied".
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1500);
/// The code block copied last (by its text's hash) and when.
static COPIED: std::sync::Mutex<Option<(u64, std::time::Instant)>> = std::sync::Mutex::new(None);

pub(super) fn copy_key(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

pub(super) fn copied_recently(key: u64) -> bool {
    COPIED
        .lock()
        .ok()
        .and_then(|c| *c)
        .is_some_and(|(k, at)| k == key && at.elapsed() < COPIED_FOR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_columns_get_room_by_what_they_hold() {
        // A short label column and a long text column: the text gets most.
        let s = column_shares(&[14, 120], &[10, 18], 90.0).expect("fits");
        assert!((s.iter().sum::<f32>() - 1.0).abs() < 0.001);
        assert!(s[1] > 0.7, "{s:?}");
        // The label column still fits its longest word.
        assert!(s[0] * 90.0 >= 13.0, "{s:?}");
        // Short cells that fit share the width by size.
        let s = column_shares(&[5, 10], &[5, 10], 90.0).expect("fits");
        assert!(s[1] > s[0]);
        // Long unbreakable words in many columns: it scrolls instead.
        assert!(column_shares(&[60; 5], &[40; 5], 90.0).is_none());
    }
}
