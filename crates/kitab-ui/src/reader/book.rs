// SPDX-License-Identifier: AGPL-3.0-or-later

//! Books (EPUB, MOBI, FB2, TXT): pages laid out to the window, and the text
//! size (PLAN.md Phase 4).
//!
//! A book page is the reading area's size at 100 %, so fit width shows one
//! page per screen. When the window settles at a new size, or zoom changes
//! the text size, the engine lays the book out again on a worker and the
//! reader keeps its place: the same chapter, the same fraction through it. The
//! chapter is the spine document, or for a book in one piece its top-level
//! contents entry.

use super::*;
use kitab_core::{BookLayout, BookPlace};

/// A resize lays out again once the window has been still this long.
const SETTLE: Duration = Duration::from_millis(220);

pub(super) struct BookState {
    /// The layout the engine has now.
    pub layout: BookLayout,
    /// A newer layout waiting to run, or running.
    pub wanted: Option<BookLayout>,
    /// Bumped per request; a timer for an older one does nothing.
    pub serial: u64,
    pub busy: bool,
    /// The saved position (0..=1 through the book, and the chapter place
    /// when one was kept), applied after the first layout to the window:
    /// saved page numbers belong to an older layout.
    pub restore: Option<(f32, Option<BookPlace>)>,
    /// The next layout runs at once, not after the window settles (two
    /// pages turned on or off: a new page width, not a resize).
    pub now: bool,
}

/// Where each part of the book starts, in order: its spine documents, or for
/// a book in one piece the pages of its top-level contents entries.
fn chapter_starts(info: &DocInfo) -> Vec<u32> {
    if !info.chapter_starts.is_empty() {
        return info.chapter_starts.clone();
    }
    let mut starts: Vec<u32> = info.outline.iter().filter_map(|o| o.page).collect();
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// Where `page` is: chapter and fraction through it.
fn anchor_of(page: u32, page_count: u32, starts: &[u32]) -> BookPlace {
    let span = |from: u32, to: u32| (to.saturating_sub(from)).max(1) as f32;
    match starts.iter().rposition(|&s| s <= page) {
        Some(i) => {
            let from = starts[i];
            let to = starts.get(i + 1).copied().unwrap_or(page_count);
            BookPlace {
                chapter: u32::try_from(i).ok(),
                fraction: ((page - from) as f32 / span(from, to)).clamp(0.0, 1.0),
            }
        }
        None => BookPlace {
            chapter: None,
            fraction: (page as f32 / span(0, page_count)).clamp(0.0, 1.0),
        },
    }
}

/// The page for `anchor` in a new layout.
fn page_of(anchor: BookPlace, page_count: u32, starts: &[u32]) -> u32 {
    let last = page_count.saturating_sub(1);
    let part = anchor
        .chapter
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| starts.get(i).map(|&s| (i, s)));
    let (from, to) = match part {
        Some((i, from)) => (from, starts.get(i + 1).copied().unwrap_or(page_count)),
        None => (0, page_count),
    };
    let page = from as f32 + anchor.fraction * (to.saturating_sub(from)) as f32;
    // Nearest page, but never past the chapter's last one.
    (page.round() as u32)
        .min(to.saturating_sub(1).max(from))
        .min(last)
}

/// [`anchor_of`] in the layout `info` describes.
pub(super) fn place_of(page: usize, info: &DocInfo) -> BookPlace {
    anchor_of(page as u32, info.page_count, &chapter_starts(info))
}

impl Reader {
    /// A book: pages come from a layout, not from the file.
    pub fn is_book(&self) -> bool {
        self.book.is_some()
    }

    /// The book's text size in points (the dock shows it instead of a zoom).
    pub fn book_text(&self) -> Option<f32> {
        self.book.as_ref().map(|b| b.wanted.unwrap_or(b.layout).em)
    }

    /// A newly opened document: books start tracking their layout.
    /// The reader's typography with the theme's page and text colours: a
    /// book reads on the theme's `page` (its `bg` unless it gives one).
    pub(super) fn book_style(cx: &gpui::App) -> kitab_core::BookStyle {
        let st = Style::get(cx);
        let rgb = |c: kitab_theme::Rgba| {
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            [q(c.r), q(c.g), q(c.b)]
        };
        kitab_core::BookStyle {
            paper: Some(rgb(st.theme.colors.page)),
            ink: Some(rgb(st.theme.colors.read)),
            ..st.book_style
        }
    }

    pub(super) fn start_book(&mut self, info: &DocInfo) {
        if !info.reflowable {
            self.book = None;
            return;
        }
        // Saved page numbers belong to whatever layout the book had then.
        let restore = self.restore.take().map(|s| (s.progress, s.book));
        self.zoom = ZoomMode::FitWidth;
        self.book = Some(BookState {
            // Opened in the style asked for then (see `open`).
            layout: BookLayout {
                style: self.opened_style,
                ..BookLayout::DEFAULT
            },
            wanted: None,
            serial: 0,
            busy: false,
            restore,
            now: false,
        });
    }

    /// Lay the book out again at once on the next frame (`BookState::now`).
    pub(super) fn book_now(&mut self) {
        if let Some(book) = self.book.as_mut() {
            book.now = true;
        }
    }

    /// The layout that fills the reading area at 100 %, at text size `em`,
    /// in the reader's typography: half of it for each page of a spread
    /// (two pages, or book view).
    /// Presenting, the whole screen instead, with no margin around the
    /// pages: shown fitted to the screen, a page laid out to the reading
    /// area left bands either side, wider with the sidebar open (GitHub #70).
    fn layout_for_window(&self, em: f32, style: kitab_core::BookStyle) -> Option<BookLayout> {
        let presenting = self.present.as_ref().and_then(|p| p.area);
        let (vw, vh) = presenting.unwrap_or(self.viewport);
        if vw <= 0.0 || vh <= 0.0 {
            return None;
        }
        let side = |v: f32| (v / PX_PER_PT_AT_100).round().clamp(100.0, 10_000.0);
        let (margin, top, spine) = match presenting {
            Some(_) => (0.0, 0.0, self.spread_gap),
            None => (self.edge, self.top_inset, self.spread_gap),
        };
        let width = if self.spread_on() {
            (vw - 2.0 * margin - spine) / 2.0
        } else {
            vw - 2.0 * margin
        };
        Some(BookLayout {
            width: side(width),
            height: side(vh - 2.0 * margin - top),
            em: crate::settings::clamp_book_text(em),
            style,
        })
    }

    /// Each frame: lay the book out again when the window or the text size
    /// moved. A text size change runs at once; a resize waits until the
    /// window is still.
    pub(super) fn check_book_layout(&mut self, cx: &mut Context<Self>) {
        if self.status != Status::Open {
            return;
        }
        let em = Style::get(cx).book_text;
        let style = Self::book_style(cx);
        let Some(want) = self.layout_for_window(em, style) else {
            return;
        };
        let Some(book) = self.book.as_mut() else {
            return;
        };
        let now = std::mem::take(&mut book.now);
        let was = book.wanted.unwrap_or(book.layout);
        let resized =
            (want.width - was.width).abs() > 4.0 || (want.height - was.height).abs() > 4.0;
        // New typography counts as new text: it runs at once.
        let retexted = (want.em - was.em).abs() > 0.01 || want.style != was.style;
        // A saved place still waits for a layout: run one even at the size
        // the book opened with.
        let unplaced = book.restore.is_some() && book.wanted.is_none() && !book.busy;
        if !resized && !retexted && !unplaced {
            return;
        }
        // The first layout to the window runs at once too, and a new
        // spread.
        let first = book.layout == BookLayout::DEFAULT && book.wanted.is_none();
        book.wanted = Some(want);
        book.serial += 1;
        let serial = book.serial;
        let delay = if retexted || first || now {
            Duration::ZERO
        } else {
            SETTLE
        };
        let timer = cx.background_executor().timer(delay);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |r, cx| r.run_book_layout(serial, cx));
        })
        .detach();
    }

    fn run_book_layout(&mut self, serial: u64, cx: &mut Context<Self>) {
        let anchor = self.book_anchor();
        let (Some(doc), Some(book)) = (self.doc, self.book.as_mut()) else {
            return;
        };
        // A newer request has its own timer; a running one picks this up when done.
        if book.serial != serial || book.busy {
            return;
        }
        let Some(want) = book.wanted else {
            return;
        };
        book.busy = true;
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { engine.relayout(doc, want) })
                .await;
            let _ = this.update(cx, |r, cx| r.finish_book_layout(want, anchor, result, cx));
        })
        .detach();
    }

    fn book_anchor(&self) -> BookPlace {
        // Presenting, the page on screen; the list stays where reading left it.
        let page = self
            .present
            .as_ref()
            .map_or(self.current_page(), |p| p.page);
        self.info.as_ref().map_or(
            BookPlace {
                chapter: None,
                fraction: 0.0,
            },
            |i| place_of(page, i),
        )
    }

    fn finish_book_layout(
        &mut self,
        want: BookLayout,
        anchor: BookPlace,
        result: Result<DocInfo, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.book.as_mut() else {
            return;
        };
        book.busy = false;
        match result {
            Ok(info) => {
                book.layout = want;
                if book.wanted == Some(want) {
                    book.wanted = None;
                }
                let restore = book.restore.take();
                let starts = chapter_starts(&info);
                let page = match restore {
                    Some((_, Some(place))) => page_of(place, info.page_count, &starts),
                    // Saved before Kitab kept the chapter.
                    Some((p, None)) => (p.clamp(0.0, 1.0)
                        * info.page_count.saturating_sub(1) as f32)
                        .round() as u32,
                    None => page_of(anchor, info.page_count, &starts),
                };
                // Back and Forward hold pages of the old layout (GitHub #150).
                if let Some(old) = self.info.as_ref() {
                    for p in self.back.iter_mut().chain(self.forward.iter_mut()) {
                        // Laid out anew, how far down a page it was says nothing.
                        *p = super::Spot {
                            page: page_of(place_of(p.page, old), info.page_count, &starts) as usize,
                            x: 0.0,
                            y: 0.0,
                        };
                    }
                }
                self.info = Some(info);
                // Everything per page belongs to the old layout.
                self.cache.clear();
                self.layers = layer::Layers::default();
                self.select = select::SelectState::default();
                // New pages at the same scale: renders in flight are stale.
                self.layout_sig = None;
                self.relayout(cx);
                self.list.scroll_to(ListOffset {
                    item_ix: page as usize,
                    offset_in_item: px(0.0),
                });
                self.last_page = page as usize;
                // Presenting: the same place in the new pages. The pictures
                // kept up between pages are of the old ones.
                let lead = self.row_lead(page as usize);
                if let Some(p) = self.present.as_mut() {
                    p.page = lead;
                    p.shown
                        .store(lead as u64, std::sync::atomic::Ordering::Relaxed);
                    p.last = None;
                }
                if self.find.open && !self.find.query.trim().is_empty() {
                    self.search(cx);
                }
                cx.emit(ReaderEvent::PageChanged);
            }
            Err(e) => {
                // The book stays at its old layout; no path in the log (rule 13).
                log::warn!("book layout failed: {e}");
                book.wanted = None;
                // Read at the old layout: its place is saved from now on.
                book.restore = None;
            }
        }
        // A newer size arrived while this one ran.
        if let Some(book) = self.book.as_ref().filter(|b| b.wanted.is_some()) {
            let serial = book.serial;
            self.run_book_layout(serial, cx);
        }
        cx.notify();
    }

    /// Zoom in a book: one point of text size up or down, for every book.
    pub(super) fn step_book_text(&mut self, up: bool, cx: &mut Context<Self>) {
        let now = self
            .book_text()
            .unwrap_or(crate::settings::BOOK_TEXT_DEFAULT);
        let next = crate::settings::clamp_book_text(if up { now + 1.0 } else { now - 1.0 });
        if (next - now).abs() > 0.01 {
            cx.emit(ReaderEvent::BookText(next));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_survives_a_new_layout() {
        // 3 chapters over 30 pages; reader 4 pages into the second (10..20).
        let before = [0, 10, 20];
        let a = anchor_of(14, 30, &before);
        assert_eq!(a.chapter, Some(1));
        assert!((a.fraction - 0.4).abs() < 1e-6);
        // Wider pages: the same chapters at 0, 5, 10 of 15.
        assert_eq!(page_of(a, 15, &[0, 5, 10]), 7);
        // Same layout back: the same page.
        assert_eq!(page_of(anchor_of(14, 30, &before), 30, &before), 14);
    }

    #[test]
    fn books_without_contents_use_the_whole_book() {
        let a = anchor_of(50, 101, &[]);
        assert_eq!(a.chapter, None);
        assert_eq!(page_of(a, 201, &[]), 100);
        assert_eq!(page_of(a, 1, &[]), 0);
    }

    #[test]
    fn before_the_first_chapter_and_past_the_end() {
        let starts = [3, 8];
        let a = anchor_of(1, 10, &starts);
        assert_eq!(a.chapter, None);
        // A last page that no longer exists clamps to the end.
        let end = anchor_of(9, 10, &starts);
        assert!(page_of(end, 4, &[1, 2]) <= 3);
    }
}
