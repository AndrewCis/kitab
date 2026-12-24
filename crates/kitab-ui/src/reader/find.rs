// SPDX-License-Identifier: AGPL-3.0-or-later

//! The find bar (PLAN.md §3.5, DESIGN.md § Find bar). Ctrl+F or `/` opens it
//! under the header; typing searches after a short pause, page by page from
//! the current page onwards, so the first hit shows before the whole document
//! is read. Every hit is highlighted; the current one is the accent. A new
//! query bumps the generation, and batches for an older one are dropped
//! (AGENTS.md rule 3).

use super::Reader;
use super::geom::rect_to_view;
use crate::actions::*;
use crate::icons::icon;
use crate::motion;
use crate::style::Style;
use crate::text_field::{FieldEvent, TextField};
use crate::tooltip::Tip;
use gpui::{
    AnyElement, AppContext, Context, ElementId, Entity, Focusable, FontWeight, HighlightStyle,
    InteractiveElement, IntoElement, ListOffset, MouseButton, ParentElement, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, StyledText, Subscription,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder, px, svg, uniform_list,
};
use kitab_core::{FindOptions, RectPt};
use std::collections::BTreeMap;
use std::time::Duration;

/// Where `query` is in `line`, as byte ranges into the line, honouring Match
/// case and Whole word.
pub(super) fn line_hits(
    line: &str,
    query: &str,
    options: FindOptions,
) -> Vec<std::ops::Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    // Lower case one character at a time (ς as σ, as either may be typed).
    let lower = |c: char| c.to_lowercase().map(|c| if c == 'ς' { 'σ' } else { c });
    let fold = |s: &str| {
        if options.match_case {
            s.to_string()
        } else if s.is_ascii() {
            s.to_ascii_lowercase()
        } else {
            s.chars().flat_map(lower).collect()
        }
    };
    let (hay, needle) = (fold(line), fold(query));
    // Lower case can change a character's length (Turkish İ): then, for each
    // byte of `hay`, the range of the character in `line` it came from.
    let moved = !options.match_case
        && !line.is_ascii()
        && line
            .chars()
            .any(|c| lower(c).map(char::len_utf8).sum::<usize>() != c.len_utf8());
    let from: Vec<(usize, usize)> = if moved {
        line.char_indices()
            .flat_map(|(i, c)| {
                let n = lower(c).map(char::len_utf8).sum();
                std::iter::repeat_n((i, i + c.len_utf8()), n)
            })
            .collect()
    } else {
        Vec::new()
    };
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    hay.match_indices(&needle)
        .map(|(i, m)| {
            if moved {
                from[i].0..from[i + m.len() - 1].1
            } else {
                i..i + m.len()
            }
        })
        .filter(|r| {
            !options.whole_word
                || !word(line[..r.start].chars().next_back()) && !word(line[r.end..].chars().next())
        })
        .collect()
}

/// A hit's line cut down for the results list: from a little before its
/// `nth` match of `query`, with every match in it as byte
/// ranges to highlight. Spaces and line breaks run together.
pub(super) fn snippet(
    line: &str,
    query: &str,
    options: FindOptions,
    nth: usize,
) -> (String, Vec<std::ops::Range<usize>>) {
    /// Characters kept before the match.
    const LEAD: usize = 28;
    /// Bytes kept in all: the row shows one line, so the rest never shows.
    const KEEP: usize = 400;
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let hits = line_hits(&line, query, options);
    let at = hits
        .get(nth.min(hits.len().saturating_sub(1)))
        .map_or(0, |r| r.start);
    let before = line[..at].chars().count();
    let cut = if before > LEAD {
        line.char_indices().nth(before - LEAD).map_or(0, |(i, _)| i)
    } else {
        0
    };
    let mut end = (cut + KEEP).min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    let lead = if cut > 0 { "…" } else { "" };
    let text = format!("{lead}{}", &line[cut..end]);
    let ranges = hits
        .into_iter()
        .filter(|r| r.start >= cut && r.end <= end)
        .map(|r| r.start - cut + lead.len()..r.end - cut + lead.len())
        .collect();
    (text, ranges)
}

/// A row of the results list.
const ROW_H: f32 = 30.0;
/// The bar's width, and the list's under it.
const BAR_W: f32 = 500.0;
/// The results list's most height; it scrolls past that.
const LIST_MAX_H: f32 = 360.0;

/// Pause after the last keystroke before searching.
const DEBOUNCE: Duration = Duration::from_millis(140);
/// Pages searched per background job; results show after each batch.
const BATCH: u32 = 6;
/// Hits kept at most (AGENTS.md rule 5); the count then reads "10000+".
const MAX_HITS: usize = 10_000;
/// Characters a query may have.
const MAX_QUERY: usize = 256;

pub(super) struct FindState {
    pub open: bool,
    /// Bumped on every opening, so the slide-in plays again.
    pub serial: u64,
    /// Closing: the bar plays its exit, then goes.
    pub closing: bool,
    /// What the field holds, as last searched for.
    pub query: String,
    /// The text box: a caret that moves, selection, clipboard and input
    /// methods (GitHub #27: the old one could only add or rub out at the end).
    pub field: Entity<TextField>,
    pub options: FindOptions,
    /// Hits by page, each a list of boxes in page points, in reading order.
    pub hits: BTreeMap<u32, Vec<Vec<RectPt>>>,
    /// Each hit's line of text (its block, in Markdown), keyed and ordered
    /// as `hits`: the results list's snippets (GitHub #99).
    pub lines: BTreeMap<u32, Vec<String>>,
    /// By page: where its last hit goes on, on the page after (a book's
    /// phrase split by a page break).
    pub over: BTreeMap<u32, Vec<RectPt>>,
    pub total: usize,
    pub current: Option<(u32, usize)>,
    /// Pages searched so far for this query.
    pub scanned: u32,
    pub done: bool,
    pub generation: u64,
    /// The list of every hit under the bar is showing. Stays open while
    /// reading, and across closing and opening the bar.
    pub list_open: bool,
    /// Its button hid it: it plays its exit, then goes.
    list_closing: bool,
    /// Times its button showed or hid it, and when it last did. It moves
    /// only then, not each time a query finds something.
    list_serial: u64,
    list_toggled: Option<std::time::Instant>,
    pub list_scroll: UniformListScrollHandle,
}

impl FindState {
    pub fn new(field: Entity<TextField>) -> Self {
        Self {
            open: false,
            serial: 0,
            closing: false,
            query: String::new(),
            field,
            options: FindOptions {
                match_case: false,
                whole_word: false,
                ignore_diacritics: true,
            },
            hits: BTreeMap::new(),
            lines: BTreeMap::new(),
            over: BTreeMap::new(),
            total: 0,
            current: None,
            scanned: 0,
            done: true,
            generation: 0,
            list_open: false,
            list_closing: false,
            list_serial: 0,
            list_toggled: None,
            list_scroll: UniformListScrollHandle::new(),
        }
    }

    /// The current hit's position in document order, 1-based.
    fn current_number(&self) -> Option<usize> {
        let (page, ix) = self.current?;
        let before: usize = self.hits.range(..page).map(|(_, v)| v.len()).sum();
        Some(before + ix + 1)
    }

    /// Every hit in document order, as `(key, index on that key)`.
    fn flat(&self) -> impl Iterator<Item = (u32, usize)> + '_ {
        self.hits
            .iter()
            .flat_map(|(p, v)| (0..v.len()).map(move |i| (*p, i)))
    }

    /// The hit after (or before) `from` in document order, wrapping around.
    fn step(&self, from: Option<(u32, usize)>, forward: bool) -> Option<(u32, usize)> {
        let flat: Vec<(u32, usize)> = self.flat().collect();
        if flat.is_empty() {
            return None;
        }
        let at = from.and_then(|f| flat.iter().position(|h| *h == f));
        let next = match (at, forward) {
            (Some(i), true) => (i + 1) % flat.len(),
            (Some(i), false) => (i + flat.len() - 1) % flat.len(),
            (None, true) => 0,
            (None, false) => flat.len() - 1,
        };
        flat.get(next).copied()
    }
}

/// Make the find field and follow its edits: Enter steps to the next hit,
/// Esc closes the bar, any change searches again.
pub(super) fn new_field(
    window: &mut Window,
    cx: &mut Context<Reader>,
) -> (Entity<TextField>, Subscription) {
    let field = cx.new(|cx| TextField::new("", false, "Find in document", cx));
    let sub = cx.subscribe_in(
        &field,
        window,
        |r: &mut Reader, field, e: &FieldEvent, window, cx| match e {
            FieldEvent::Submit => r.find_step(true, window, cx),
            FieldEvent::Cancel => r.close_find(window, cx),
            FieldEvent::Changed => {
                let mut text = field.read(cx).text();
                if text.chars().count() > MAX_QUERY {
                    text = text.chars().take(MAX_QUERY).collect();
                    field.update(cx, |f, cx| f.set_text(&text, cx));
                }
                if text != r.find.query {
                    r.find.query = text;
                    r.search(cx);
                }
                cx.notify();
            }
        },
    );
    (field, sub)
}

impl Reader {
    /// Ctrl+F or `/`: open the bar, or select the query in an open one.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status != super::Status::Open {
            return;
        }
        // A click on the title bar's Find is outside the page: it ends
        // middle-button scrolling like any other.
        self.autoscroll = None;
        let f = &mut self.find;
        if !f.open || f.closing {
            f.open = true;
            f.closing = false;
            f.serial += 1;
        }
        if !f.query.is_empty() {
            f.field.update(cx, |t, cx| t.select_all(cx));
        }
        let focus = f.field.focus_handle(cx);
        window.focus(&focus);
        if !self.find.query.is_empty() && self.find.hits.is_empty() && self.find.done {
            self.search(cx);
        }
        cx.notify();
    }

    /// Esc: close the bar and clear the highlights. The query is kept for next time.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        self.find.generation += 1;
        self.find.hits.clear();
        self.find.lines.clear();
        self.find.over.clear();
        self.find.total = 0;
        self.find.current = None;
        self.find.done = true;
        window.focus(&self.focus);
        if crate::style::Style::get(cx).animations {
            self.find.closing = true;
            let serial = self.find.serial;
            let timer = cx.background_executor().timer(motion::EXIT_FAST);
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |r, cx| {
                    if r.find.closing && r.find.serial == serial {
                        r.find.open = false;
                        r.find.closing = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.find.open = false;
        }
        cx.notify();
    }

    /// F3 / Enter (forward) and Shift+F3 / Shift+Enter.
    pub fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            // F3 with the bar closed reopens it on the last query.
            self.open_find(window, cx);
            return;
        }
        if let Some(next) = self.find.step(self.find.current, forward) {
            self.find.current = Some(next);
            self.reveal_hit(cx);
        }
        cx.notify();
    }

    fn toggle_option(&mut self, f: fn(&mut FindOptions), cx: &mut Context<Self>) {
        f(&mut self.find.options);
        self.search(cx);
    }

    /// Search with the current query and options, after a short pause.
    pub(super) fn search(&mut self, cx: &mut Context<Self>) {
        let f = &mut self.find;
        f.generation += 1;
        f.hits.clear();
        f.lines.clear();
        f.over.clear();
        f.total = 0;
        f.current = None;
        f.scanned = 0;
        let query = f.query.trim().to_string();
        // A data or text file in its editor: hits per line of its text.
        let code_text = self
            .md
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .filter(|e| e.lang.is_some())
            .map(|e| (e.buf.text().to_string(), e.buf.line_of(e.buf.head) as u32));
        if let Some((text, here)) = code_text.filter(|_| !query.is_empty()) {
            f.done = false;
            let (generation, options) = (f.generation, f.options);
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DEBOUNCE).await;
                let (hits, lines) = cx
                    .background_spawn(async move {
                        let (mut out, mut lines) = (BTreeMap::new(), BTreeMap::new());
                        for (i, line) in text.split('\n').enumerate() {
                            let n = line_hits(line, &query, options).len();
                            if n > 0 {
                                out.insert(i as u32, vec![Vec::new(); n]);
                                lines.insert(i as u32, vec![line.to_string(); n]);
                            }
                        }
                        (out, lines)
                    })
                    .await;
                let _ = this.update(cx, |r, cx| {
                    if r.find.generation != generation {
                        return;
                    }
                    r.find.total = hits.values().map(Vec::len).sum::<usize>().min(MAX_HITS);
                    r.find.hits = hits;
                    r.find.lines = lines;
                    r.find.done = true;
                    r.find.current = r
                        .find
                        .hits
                        .range(here..)
                        .next()
                        .or_else(|| r.find.hits.iter().next())
                        .map(|(p, _)| (*p, 0));
                    r.reveal_hit(cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if let Some(md) = self.md.as_ref().filter(|_| !query.is_empty()) {
            // Markdown: count hits per block off the UI thread.
            f.done = false;
            let (doc, generation, options) = (md.doc.clone(), f.generation, f.options);
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DEBOUNCE).await;
                let (hits, lines) = cx
                    .background_spawn(async move {
                        let (mut out, mut lines) = (BTreeMap::new(), BTreeMap::new());
                        for (i, b) in doc.blocks.iter().enumerate() {
                            let text = kitab_md::plain_text(b);
                            let n = line_hits(&text, &query, options).len();
                            if n > 0 {
                                out.insert(i as u32, vec![Vec::new(); n]);
                                lines.insert(i as u32, vec![text; n]);
                            }
                        }
                        (out, lines)
                    })
                    .await;
                let _ = this.update(cx, |r, cx| {
                    if r.find.generation != generation {
                        return;
                    }
                    r.find.total = hits.values().map(Vec::len).sum::<usize>().min(MAX_HITS);
                    r.find.hits = hits;
                    r.find.lines = lines;
                    r.find.done = true;
                    let here = r.current_page() as u32;
                    r.find.current = r
                        .find
                        .hits
                        .range(here..)
                        .next()
                        .or_else(|| r.find.hits.iter().next())
                        .map(|(p, _)| (*p, 0));
                    r.reveal_hit(cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let Some(doc) = self.doc.filter(|_| !query.is_empty()) else {
            f.done = true;
            cx.notify();
            return;
        };
        f.done = false;
        let (generation, options) = (f.generation, f.options);
        let count = self.page_count() as u32;
        let start = self.current_page() as u32;
        let engine = self.engine.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            // From the current page to the end, then from the start.
            let order: Vec<u32> = (start..count).chain(0..start).collect();
            for batch in order.chunks(BATCH as usize) {
                let stale = this
                    .update(cx, |r, _| r.find.generation != generation)
                    .unwrap_or(true);
                if stale {
                    return;
                }
                let (engine, pages, query) = (engine.clone(), batch.to_vec(), query.clone());
                let found = cx
                    .background_spawn(async move {
                        pages
                            .into_iter()
                            .map(|p| (p, engine.find_page(doc, p, &query, options)))
                            .collect::<Vec<_>>()
                    })
                    .await;
                let keep_going = this
                    .update(cx, |r, cx| {
                        if r.find.generation != generation {
                            return false;
                        }
                        r.find.scanned += found.len() as u32;
                        let mut first = None;
                        for (page, hits) in found {
                            if hits.is_empty() || r.find.total >= MAX_HITS {
                                continue;
                            }
                            r.find.total += hits.len();
                            first.get_or_insert((page, 0));
                            if let Some(h) = hits.iter().find(|h| !h.over.is_empty()) {
                                r.find.over.insert(page, h.over.clone());
                            }
                            let (quads, lines) =
                                hits.into_iter().map(|h| (h.quads, h.context)).unzip();
                            r.find.hits.insert(page, quads);
                            r.find.lines.insert(page, lines);
                        }
                        if r.find.current.is_none()
                            && let Some(first) = first
                        {
                            r.find.current = Some(first);
                            r.reveal_hit(cx);
                        }
                        cx.notify();
                        r.find.total < MAX_HITS
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
            let _ = this.update(cx, |r, cx| {
                if r.find.generation == generation {
                    r.find.done = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Scroll so the current hit is in view, about a third of the way down,
    /// unless it is already visible.
    fn reveal_hit(&mut self, cx: &mut Context<Self>) {
        let Some((page, ix)) = self.find.current else {
            return;
        };
        // The results list follows F3 and Enter.
        if self.find.list_open
            && let Some(n) = self.find.current_number()
        {
            self.find
                .list_scroll
                .scroll_to_item(n - 1, ScrollStrategy::Center);
        }
        // A data or text file: select the hit in the editor.
        let query = self.find.query.trim().to_string();
        let options = self.find.options;
        if let Some(edit) = self
            .md
            .as_mut()
            .and_then(|m| m.edit.as_mut())
            .filter(|e| e.lang.is_some())
        {
            let line = (page as usize).min(edit.buf.line_count().saturating_sub(1));
            if let Some(r) = line_hits(edit.buf.line(line), &query, options)
                .get(ix)
                .cloned()
            {
                let start = edit.buf.line_range(line).start;
                edit.select_and_show(start + r.start, start + r.end);
            }
            cx.notify();
            return;
        }
        if self.md.is_some() {
            // Markdown hits are whole blocks: bring the block to the top.
            let _ = ix;
            if self.current_page() != page as usize {
                super::markdown::reveal_block(self, page as usize);
            }
            cx.notify();
            return;
        }
        let Some(first) = self.find.hits.get(&page).and_then(|h| h.get(ix)?.first()) else {
            return;
        };
        let ppt = self.px_per_pt(page as usize);
        let view = rect_to_view(
            *first,
            self.raw_page_size(page as usize),
            self.rotation,
            ppt,
        );
        // Side by side, the right page is part of its pair's row.
        let lead = self.row_lead(page as usize);
        // A page wider than the window: bring the hit across into view too.
        let x = self.sheet_left(page as usize) + view.x;
        if let Some(pan) = pan_to_show(
            (x, x + view.w),
            self.row_shift(lead),
            self.viewport.0,
            self.row_overhang(lead),
        ) {
            self.pan_x = pan;
            cx.notify();
        }
        let top_pad = self.sheet_top_pad(lead);
        if let Some(sheet) = self.sheet_bounds(page as usize) {
            let vb = self.list.viewport_bounds();
            let y = f32::from(sheet.origin.y) + view.y;
            let (top, bottom) = (f32::from(vb.origin.y), f32::from(vb.bottom()));
            // Leave room for the find bar at the top.
            if y > top + 64.0 && y + view.h < bottom - 72.0 {
                return;
            }
        }
        let offset = (top_pad + view.y - self.viewport.1 * 0.33).max(0.0);
        self.list.scroll_to(ListOffset {
            item_ix: lead,
            offset_in_item: px(offset),
        });
        cx.notify();
    }

    /// Highlights for page `ix`, positioned on its sheet.
    pub(super) fn find_marks(&self, ix: usize, ppt: f32, st: &Style) -> Vec<AnyElement> {
        if !self.find.open || self.find.closing {
            return Vec::new();
        }
        let page = ix as u32;
        let size = self.raw_page_size(ix);
        // Every highlight on the page painted by one element: a common word
        // lights up hundreds of places, and an element each made every frame
        // lay all of them out (scrolling cost about 40 % more).
        let mut rects = Vec::new();
        let mut mark = |key: (u32, usize), quads: &[RectPt]| {
            // Drawn over the page image, so always see-through: a theme's
            // highlight can be opaque (Light, Paper), which hid the words.
            let current = self.find.current == Some(key);
            let mut color = if current {
                st.c(|c| c.accent)
            } else {
                st.c(|c| c.highlight)
            };
            color.a = if current { 0.45 } else { 0.4 };
            for q in quads {
                let r = rect_to_view(*q, size, self.rotation, ppt);
                // A little air around the glyphs, as a marker would leave.
                rects.push((r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0, color));
            }
        };
        for (h, quads) in self.find.hits.get(&page).into_iter().flatten().enumerate() {
            mark((page, h), quads);
        }
        // The rest of a hit that began on the page before.
        if let Some(before) = page.checked_sub(1)
            && let Some(quads) = self.find.over.get(&before)
            && let Some(last) = self.find.hits.get(&before).map(|h| h.len())
        {
            mark((before, last.saturating_sub(1)), quads);
        }
        if rects.is_empty() {
            return Vec::new();
        }
        vec![
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for (x, y, w, h, color) in rects {
                        let at = gpui::Bounds::new(
                            bounds.origin + gpui::point(px(x), px(y)),
                            gpui::size(px(w), px(h)),
                        );
                        window.paint_quad(gpui::fill(at, color).corner_radii(px(2.0)));
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        ]
    }

    /// The bar under the header, right-aligned over the pages.
    pub(super) fn find_bar(
        &self,
        st: &Style,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let f = &self.find;
        if !f.open {
            return None;
        }
        let focused = f.field.focus_handle(cx).contains_focused(window, cx);
        let empty = f.query.is_empty();
        let count: SharedString = if empty {
            "".into()
        } else if !f.done && f.total == 0 {
            crate::i18n::tr("Searching…").into()
        } else if f.total == 0 {
            crate::i18n::tr("No results").into()
        } else {
            let total = if f.total >= MAX_HITS {
                format!("{MAX_HITS}+")
            } else if f.done {
                format!("{}", f.total)
            } else {
                format!("{}…", f.total)
            };
            match f.current_number() {
                Some(n) => crate::i18n::trf(
                    "{n} of {total}",
                    &[("n", &n.to_string()), ("total", &total)],
                )
                .into(),
                None => total.into(),
            }
        };
        let none = !empty && f.done && f.total == 0;
        let field = div()
            .id("find-field")
            .key_context(FIND_BAR)
            .on_action(cx.listener(|r, _: &FindNext, window, cx| r.find_step(true, window, cx)))
            .on_action(cx.listener(|r, _: &FindPrev, window, cx| r.find_step(false, window, cx)))
            .on_action(cx.listener(|r, _: &CloseFind, window, cx| r.close_find(window, cx)))
            .on_action(cx.listener(|r, _: &ToggleMatchCase, _, cx| {
                r.toggle_option(|o| o.match_case = !o.match_case, cx)
            }))
            .on_action(cx.listener(|r, _: &ToggleWholeWord, _, cx| {
                r.toggle_option(|o| o.whole_word = !o.whole_word, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|r, _, window, cx| {
                    // Around the text (the icon, the count): into the field.
                    let focus = r.find.field.focus_handle(cx);
                    window.focus(&focus);
                    cx.notify();
                }),
            )
            .flex_1()
            .min_w_0()
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(st.px(|m| m.control_radius))
            .bg(st.c(|c| c.hover))
            .shadow(st.well())
            .border_1()
            .border_color(if none {
                st.c(|c| c.bad)
            } else if focused {
                st.c(|c| c.accent)
            } else {
                st.c(|c| c.line)
            })
            .cursor_text()
            .child(
                svg()
                    .path(icon("search"))
                    .size(px(14.0))
                    .flex_none()
                    .text_color(st.c(|c| c.faint)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(f.field.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(if none {
                        st.c(|c| c.bad)
                    } else {
                        st.c(|c| c.faint)
                    })
                    .child(count),
            );

        let has_hits = f.total > 0;
        let bar = div()
            .id("find-bar")
            .w(px(BAR_W))
            .p(px(6.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded(px(12.0))
            .bg(st.c(|c| c.raised))
            .shadow(st.float())
            .border_1()
            .border_color(st.c(|c| c.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(field)
            .child(
                bar_button("find-case", "match-case", f.options.match_case, false, st)
                    .tip(crate::i18n::tr("Match case (Alt+C)"))
                    .on_click(cx.listener(|r, _, _, cx| {
                        r.toggle_option(|o| o.match_case = !o.match_case, cx)
                    })),
            )
            .child(
                bar_button("find-word", "whole-word", f.options.whole_word, false, st)
                    .tip(crate::i18n::tr("Whole word (Alt+W)"))
                    .on_click(cx.listener(|r, _, _, cx| {
                        r.toggle_option(|o| o.whole_word = !o.whole_word, cx)
                    })),
            )
            .child(
                div()
                    .mx(px(2.0))
                    .w(px(1.0))
                    .h(px(18.0))
                    .bg(st.c(|c| c.line)),
            )
            .child(
                bar_button("find-prev", "arrow-up", false, !has_hits, st)
                    .tip(crate::i18n::tr("Previous (Shift+F3)"))
                    .on_click(cx.listener(|r, _, window, cx| r.find_step(false, window, cx))),
            )
            .child(
                bar_button("find-next", "arrow-down", false, !has_hits, st)
                    .tip(crate::i18n::tr("Next (F3)"))
                    .on_click(cx.listener(|r, _, window, cx| r.find_step(true, window, cx))),
            )
            .child(
                bar_button("find-list", "outline", f.list_open, false, st)
                    .tip(if f.list_open {
                        crate::i18n::tr("Hide the list of results")
                    } else {
                        crate::i18n::tr("Show all results in a list")
                    })
                    .on_click(cx.listener(|r, _, _, cx| r.toggle_results_list(cx))),
            )
            .child(
                bar_button("find-library", "book", false, empty, st)
                    .tip(crate::i18n::tr("Search all your books, on Home"))
                    .on_click(cx.listener(|r, _, _, cx| {
                        let query = r.find.query.trim().to_string();
                        if !query.is_empty() {
                            cx.emit(super::ReaderEvent::SearchLibrary(query));
                        }
                    })),
            )
            .child(
                bar_button("find-close", "close", false, false, st)
                    .tip(crate::i18n::tr("Close (Esc)"))
                    .on_click(cx.listener(|r, _, window, cx| r.close_find(window, cx))),
            );
        let bar = if f.closing {
            motion::exit(
                bar,
                ElementId::NamedInteger("find-out".into(), f.serial),
                motion::From::Above(8.0),
                motion::EXIT_FAST,
            )
        } else {
            motion::enter(
                bar,
                ElementId::NamedInteger("find-in".into(), f.serial),
                st.animations,
                motion::From::Above(8.0),
                motion::FAST,
                Duration::ZERO,
            )
        };
        // Below the markup bar when both are open, never under it.
        let below = if self.markup_on() { 54.0 } else { 0.0 };
        Some(
            div()
                .absolute()
                .top(px(10.0 + self.top_inset + below))
                .right(px(18.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(bar)
                .children(self.results_list(st, cx))
                .into_any_element(),
        )
    }
}

impl Reader {
    /// The bar's list button: show or hide every hit in a list.
    fn toggle_results_list(&mut self, cx: &mut Context<Self>) {
        self.find.list_open = !self.find.list_open;
        self.find.list_serial += 1;
        self.find.list_toggled = Some(std::time::Instant::now());
        self.find.list_closing = !self.find.list_open && crate::style::Style::get(cx).animations;
        if self.find.list_closing {
            let serial = self.find.list_serial;
            let timer = cx.background_executor().timer(motion::EXIT_FAST);
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |r, cx| {
                    if r.find.list_serial == serial {
                        r.find.list_closing = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if self.find.list_open
            && let Some(n) = self.find.current_number()
        {
            self.find
                .list_scroll
                .scroll_to_item(n - 1, ScrollStrategy::Center);
        }
        cx.notify();
    }

    /// Every hit under the bar, one row each: where it is and its line, the
    /// match in bold. A click goes there; the list stays (GitHub #99).
    fn results_list(&self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = &self.find;
        if !(f.list_open || f.list_closing)
            || f.closing
            || f.query.trim().is_empty()
            || f.total == 0
        {
            return None;
        }
        let count: usize = f.hits.values().map(Vec::len).sum();
        let height = (count as f32 * ROW_H).min(LIST_MAX_H) + 12.0;
        let list = uniform_list(
            "find-results-list",
            count,
            cx.processor(|r, range: std::ops::Range<usize>, _, cx| {
                let st = Style::get(cx).clone();
                let current = r.find.current;
                let rows: Vec<(u32, usize)> =
                    r.find.flat().skip(range.start).take(range.len()).collect();
                rows.into_iter()
                    .enumerate()
                    .map(|(k, (key, ix))| {
                        r.result_row(
                            range.start + k,
                            key,
                            ix,
                            current == Some((key, ix)),
                            &st,
                            cx,
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(f.list_scroll.clone())
        .size_full();
        let list = div()
            .id("find-results")
            .relative()
            .w(px(BAR_W))
            .h(px(height))
            .p(px(6.0))
            .rounded(px(12.0))
            .bg(st.c(|c| c.raised))
            .shadow(st.float())
            .border_1()
            .border_color(st.c(|c| c.line))
            // Clicks and the wheel are the list's, not the page's below.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .child(list);
        let id = |name: &'static str| ElementId::NamedInteger(name.into(), f.list_serial);
        let from = motion::From::Above(4.0);
        Some(if f.list_closing {
            motion::exit(list, id("find-list-out"), from, motion::EXIT_FAST)
        } else {
            let just = f
                .list_toggled
                .is_some_and(|at| at.elapsed() < motion::BASE * 2);
            let (on, delay) = (st.animations && just, Duration::ZERO);
            motion::enter(list, id("find-list-in"), on, from, motion::FAST, delay)
        })
    }

    fn result_row(
        &self,
        n: usize,
        key: u32,
        ix: usize,
        current: bool,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let f = &self.find;
        let lines = f.lines.get(&key);
        let line = lines.and_then(|v| v.get(ix)).map_or("", String::as_str);
        // Which match on its line this is: a page can hold several lines.
        let nth = lines.map_or(0, |v| {
            v[..ix.min(v.len())].iter().filter(|l| *l == line).count()
        });
        let (text, ranges) = snippet(line, f.query.trim(), f.options, nth);
        let strong = HighlightStyle {
            color: Some(st.c(|c| c.text)),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let code = self
            .md
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .is_some_and(|e| e.lang.is_some());
        // Markdown's hits are blocks, which have no number worth showing.
        let place = if code {
            Some(crate::i18n::trf(
                "line {n}",
                &[("n", &(key + 1).to_string())],
            ))
        } else if self.md.is_some() {
            None
        } else {
            Some(crate::i18n::trf(
                "p. {page}",
                &[("page", &self.page_label(key as usize, st))],
            ))
        };
        div()
            .id(("find-hit", n))
            .w_full()
            .h(px(ROW_H))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .when(current, |d| d.bg(st.ca(|c| c.accent, 0.14)))
            .when(!current, |d| d.hover(|d| d.bg(st.hover_bg())))
            .on_click(cx.listener(move |r, _, _, cx| {
                r.find.current = Some((key, ix));
                r.reveal_hit(cx);
                cx.notify();
            }))
            .children(place.map(|place| {
                div()
                    .flex_none()
                    .w(px(56.0))
                    .text_size(px(11.5))
                    .text_color(st.c(|c| c.faint))
                    .truncate()
                    .child(place)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.muted))
                    .child(
                        StyledText::new(text)
                            .with_highlights(ranges.into_iter().map(|r| (r, strong))),
                    ),
            )
            .into_any_element()
    }
}

fn bar_button(
    id: &'static str,
    name: &str,
    on: bool,
    disabled: bool,
    st: &Style,
) -> gpui::Stateful<gpui::Div> {
    let fg = if disabled {
        st.c(|c| c.ring)
    } else if on {
        st.c(|c| c.accent)
    } else {
        st.c(|c| c.muted)
    };
    div()
        .id(id)
        .size(px(30.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(st.px(|m| m.control_radius))
        .when(on, |d| d.bg(st.c(|c| c.hover)).shadow(st.well()))
        .when(!on && !disabled, |d| d.hover(|d| d.bg(st.hover_bg())))
        .child(svg().path(icon(name)).size(px(16.0)).text_color(fg))
}

impl Reader {
    /// Move row `lead` so that `at` (from the row's middle) shows near the
    /// left of the window, unless it already does.
    pub(super) fn pan_to(&mut self, lead: usize, at: f32) {
        let (shift, view) = (self.row_shift(lead), self.viewport.0);
        let overhang = self.row_overhang(lead);
        if pan_to_show((at, at), shift, view, overhang).is_some() {
            self.pan_x = (at + view / 2.0 - 24.0).clamp(-overhang, overhang);
        }
    }
}

/// The sideways move that shows `hit` (its ends, from the middle of the row)
/// in a window `view` wide, the row now moved `shift` of at most `overhang`
/// either way. `None` when it already shows, or the row can't move.
fn pan_to_show(hit: (f32, f32), shift: f32, view: f32, overhang: f32) -> Option<f32> {
    const MARGIN: f32 = 24.0;
    let half = view / 2.0;
    if overhang <= 0.0 || (hit.0 - shift >= MARGIN - half && hit.1 - shift <= half - MARGIN) {
        return None;
    }
    // In the middle, or its start at the left when wider than the window.
    let to = ((hit.0 + hit.1) / 2.0).min(hit.0 + half - MARGIN);
    Some(to.clamp(-overhang, overhang))
}

#[cfg(test)]
mod pan_tests {
    use super::pan_to_show;

    #[test]
    fn a_hit_off_to_the_side_is_brought_into_view() {
        // An 800 px window over a row reaching 300 px past each side.
        assert_eq!(pan_to_show((500.0, 560.0), 0.0, 800.0, 300.0), Some(300.0));
        assert_eq!(
            pan_to_show((-500.0, -460.0), 0.0, 800.0, 300.0),
            Some(-300.0)
        );
        // Moved already, and still off to the right.
        assert_eq!(
            pan_to_show((500.0, 520.0), 100.0, 800.0, 600.0),
            Some(510.0)
        );
        // Already showing, or a row that fits: left alone.
        assert_eq!(pan_to_show((0.0, 60.0), 0.0, 800.0, 300.0), None);
        assert_eq!(pan_to_show((500.0, 560.0), 300.0, 800.0, 300.0), None);
        assert_eq!(pan_to_show((500.0, 560.0), 0.0, 800.0, 0.0), None);
    }
}

#[cfg(test)]
mod line_hit_tests {
    use super::FindOptions;

    const ANY: FindOptions = FindOptions {
        match_case: false,
        whole_word: false,
        ignore_diacritics: true,
    };

    fn line_hits(line: &str, query: &str) -> Vec<std::ops::Range<usize>> {
        super::line_hits(line, query, ANY)
    }

    fn snippet(line: &str, query: &str, nth: usize) -> (String, Vec<std::ops::Range<usize>>) {
        super::snippet(line, query, ANY, nth)
    }

    #[test]
    fn a_snippet_starts_a_little_before_its_match_and_marks_every_match() {
        let line = "The quick brown fox jumps over the lazy dog, and then the fox sleeps soundly all night";
        let (text, ranges) = snippet(line, "fox", 1);
        assert!(text.starts_with('…'), "{text}");
        let marked: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(marked, ["fox"], "only the matches the snippet still shows");
        let (text, ranges) = snippet(line, "fox", 0);
        assert!(text.starts_with("The quick"));
        assert_eq!(ranges.len(), 2);
        assert!(
            ranges
                .iter()
                .all(|r| text[r.clone()].eq_ignore_ascii_case("fox"))
        );
    }

    #[test]
    fn a_snippet_runs_spaces_together_and_stays_on_char_boundaries() {
        let (text, ranges) = snippet("লণ্ঠন\n\n  আলো   লণ্ঠন", "লণ্ঠন", 1);
        assert_eq!(text, "লণ্ঠন আলো লণ্ঠন");
        assert_eq!(ranges.len(), 2);
        // A line with no match (accents ignored by the search) shows from its start.
        let (text, ranges) = snippet("café au lait", "cafe", 0);
        assert_eq!(text, "café au lait");
        assert!(ranges.is_empty());
    }

    #[test]
    fn hits_ignore_case_and_stay_on_char_boundaries() {
        assert_eq!(
            line_hits("Error, error, ERROR", "error"),
            [0..5, 7..12, 14..19]
        );
        assert_eq!(line_hits("\"key\": 1", "key").first(), Some(&(1..4)));
        assert!(line_hits("abc", "").is_empty());
        // Lower case that changes length (Turkish İ): offsets still the line's.
        assert_eq!(line_hits("İstanbul x", "x").first(), Some(&(10..11)));
        assert_eq!(line_hits("বাংলা লেখা", "লেখা").first(), Some(&(16..28)));
    }

    #[test]
    fn an_expanding_letter_does_not_hide_a_match() {
        assert_eq!(
            line_hits("\"İ\": \"Error\"", "error"),
            std::slice::from_ref(&(7..12))
        );
        assert_eq!(line_hits("aİb", "i"), std::slice::from_ref(&(1..3)));
        assert_eq!(line_hits("ΟΔΟΣ", "οδος"), std::slice::from_ref(&(0..8)));
    }

    #[test]
    fn match_case_and_whole_word() {
        let line = "Cat cat category bobcat cat_1";
        let case = FindOptions {
            match_case: true,
            ..ANY
        };
        let whole = FindOptions {
            whole_word: true,
            ..ANY
        };
        assert_eq!(
            super::line_hits(line, "Cat", case),
            std::slice::from_ref(&(0..3))
        );
        assert_eq!(super::line_hits(line, "cat", whole), [0..3, 4..7]);
    }
}
