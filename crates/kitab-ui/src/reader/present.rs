// SPDX-License-Identifier: AGPL-3.0-or-later

//! Presentation mode (F5, PLAN.md Phase 3): one page at a time, or two side
//! by side when the reader shows Two pages or Book view (GitHub #64), fitted
//! to the whole screen on black, nothing else drawn. Right, Down, Space, PgDn, N, a
//! click or the wheel go forward; Left, Up, PgUp, P or a right click go back;
//! Home and End jump; a page number then Enter goes there; B (or .) blanks
//! the screen black and W (or ,) white, any key brings the page back; the
//! pointer hides when still. Esc or F5 ends it on the page you were showing. Pages
//! come from the reader's renderer and share its byte-bounded cache; the pages
//! either side are rendered ahead so a click never waits, and a page not drawn
//! yet leaves the last one on screen rather than a blank sheet (GitHub #20).
//!
//! The magnifier (GitHub #8): hold Z or the middle mouse button and the
//! screen zooms in around the pointer, following it, until you let go; a
//! quick tap keeps it zoomed until the next tap, Esc or the next page. The
//! wheel changes how far it zooms (1.5×, 2×, 3× or 4×) while it's on. The
//! page is drawn again at the larger size, the smaller picture stretched
//! meanwhile, so it never waits.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct Present {
    /// The page on screen (the first of the two, side by side).
    pub page: usize,
    /// The same, for render jobs to check they're still wanted.
    pub shown: Arc<AtomicU64>,
    /// The last wheel step: one swipe of a touchpad sends many events, and
    /// should turn one page.
    pub last_wheel: Option<std::time::Instant>,
    /// The screen blanked: black (true) or white (false).
    pub blank: Option<bool>,
    /// A page number being typed (Enter goes there).
    pub typed: String,
    /// When the pointer last moved: it hides after a moment still.
    pub moved: std::time::Instant,
    /// The last pictures shown and their sizes, left to right: they stay
    /// up while the next page renders (holding PgDn skims without flashing
    /// white, GitHub #20).
    pub last: Option<Vec<Shown>>,
    /// The screen's size (logical px): a book is laid out to it while
    /// presenting, not to the reading area (GitHub #70).
    pub area: Option<(f32, f32)>,
    /// The magnifier, on while held or kept (GitHub #8).
    pub magnify: Magnify,
    /// Where the pointer is (window px): the magnifier zooms in around it.
    pub pointer: Option<(f32, f32)>,
}

/// The magnifier's state while presenting.
#[derive(Default)]
pub(super) struct Magnify {
    /// Z or the middle button held down, since when.
    held: Option<std::time::Instant>,
    /// This press turns a kept magnifier off: letting go doesn't keep it.
    turning_off: bool,
    /// Kept on by a quick tap, until the next tap, Esc or the next page.
    kept: bool,
    /// The zoom shown in a corner until then, after it starts or changes.
    badge_until: Option<std::time::Instant>,
}

impl Magnify {
    fn on(&self) -> bool {
        self.held.is_some() || self.kept
    }

    /// Z or the middle button pressed. A press while one is still held (its
    /// release went to another window) starts afresh.
    fn press(&mut self) {
        self.turning_off = self.kept;
        self.kept = false;
        self.held = Some(std::time::Instant::now());
    }

    /// Let go: off again, unless it was a quick tap that turned it on.
    fn release(&mut self) {
        if let Some(t) = self.held.take()
            && !self.turning_off
            && t.elapsed() < MAGNIFY_TAP
        {
            self.kept = true;
        }
        self.turning_off = false;
    }
}

/// How far the magnifier zooms at first.
pub(super) const MAGNIFY_DEFAULT: f32 = 2.0;

/// How far the magnifier can zoom, a wheel step apart.
const MAGNIFY_STEPS: [f32; 4] = [1.5, 2.0, 3.0, 4.0];

/// A press let go sooner than this is a tap: it keeps the magnifier on.
const MAGNIFY_TAP: std::time::Duration = std::time::Duration::from_millis(300);

/// The zoom shows in a corner this long after it starts or changes.
const MAGNIFY_BADGE: std::time::Duration = std::time::Duration::from_millis(1200);

/// A magnified page picture is drawn at most this large (device pixels):
/// past it the stretched picture is a little soft rather than slow.
const MAGNIFY_PIXELS: f32 = 16.0e6;

/// The next zoom from `z`, a wheel step in (`zoom_in`) or out.
fn magnify_step(z: f32, zoom_in: bool) -> f32 {
    let at = MAGNIFY_STEPS
        .iter()
        .position(|&s| s >= z - 0.01)
        .unwrap_or(MAGNIFY_STEPS.len() - 1);
    let at = if zoom_in {
        (at + 1).min(MAGNIFY_STEPS.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    MAGNIFY_STEPS[at]
}

/// Where a box at `at` (window px) of size `size` goes when the screen is
/// zoomed `z` times around `pointer`: the point under the pointer stays put.
fn magnified(
    at: (f32, f32),
    size: (f32, f32),
    pointer: (f32, f32),
    z: f32,
) -> (f32, f32, f32, f32) {
    (
        pointer.0 + (at.0 - pointer.0) * z,
        pointer.1 + (at.1 - pointer.1) * z,
        size.0 * z,
        size.1 * z,
    )
}

/// How much sharper than on screen a page `size` (logical px) is drawn for
/// zoom `z`, at `scale` device px a logical px: `z`, unless that would be
/// larger than `MAGNIFY_PIXELS`.
fn magnify_render(size: (f32, f32), z: f32, scale: f32) -> f32 {
    let pixels = (size.0 * size.1 * scale * scale).max(1.0);
    z.min((MAGNIFY_PIXELS / pixels).sqrt()).max(1.0)
}

/// A page picture shown and its size on screen, in logical pixels.
type Shown = (Arc<RenderImage>, (f32, f32));

/// A page's picture on screen (none yet: not even a small one is drawn) and
/// its size there, in logical pixels.
type Sheet = (Option<Arc<RenderImage>>, (f32, f32));

/// A magnified page's picture and where it goes: x, y, width and height,
/// in logical pixels.
type Placed = (Option<Arc<RenderImage>>, (f32, f32, f32, f32));

/// Pages of sizes `sizes` (points) side by side in `area` (logical px),
/// `gap` apart, all the same height: the height they share.
fn row_height(sizes: &[(f32, f32)], area: (f32, f32), gap: f32) -> f32 {
    let aspect: f32 = sizes.iter().map(|&(w, h)| w.max(1.0) / h.max(1.0)).sum();
    let gaps = gap * sizes.len().saturating_sub(1) as f32;
    area.1
        .min((area.0 - gaps).max(1.0) / aspect.max(f32::EPSILON))
}

/// The pointer hides once still this long.
const POINTER_IDLE: std::time::Duration = std::time::Duration::from_secs(2);

/// Wheel events closer than this to the last step turn no page.
const WHEEL_GAP: std::time::Duration = std::time::Duration::from_millis(350);

impl Reader {
    pub fn presenting(&self) -> bool {
        self.present.is_some()
    }

    /// Opened as the next book while presenting: presents once open, and the
    /// workspace shows it full screen meanwhile.
    pub fn present_when_open(&mut self, cx: &mut Context<Self>) {
        if self.status == Status::Open {
            // Already open in another tab.
            self.start_presenting(cx);
        } else {
            self.present_pending = true;
        }
    }

    /// Still opening, to be presented (a password or an error shows as usual).
    pub fn present_pending(&self) -> bool {
        self.present_pending && self.status == Status::Opening
    }

    /// Called once the document is open.
    pub(super) fn present_if_pending(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.present_pending) {
            self.start_presenting(cx);
        }
    }

    /// Whether this tab can present: an open paged document, not Markdown.
    pub fn can_present(&self) -> bool {
        self.status == Status::Open && self.md.is_none() && self.page_count() > 0
    }

    pub fn start_presenting(&mut self, cx: &mut Context<Self>) {
        if !self.can_present() {
            return;
        }
        let page = self.row_lead(self.current_page());
        self.find.open = false;
        if self.markup.open {
            self.toggle_markup(cx);
        }
        self.present = Some(Present {
            page,
            shown: Arc::new(AtomicU64::new(page as u64)),
            last_wheel: None,
            blank: None,
            typed: String::new(),
            moved: std::time::Instant::now(),
            last: None,
            area: None,
            magnify: Magnify::default(),
            pointer: None,
        });
        self.book_now();
        cx.emit(ReaderEvent::Presenting(true));
        cx.notify();
    }

    pub fn stop_presenting(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.present.take() {
            // Reading goes on from the page that was showing; a book goes
            // back to the reading area's layout at once.
            self.go_to_page(p.page, cx);
            self.book_now();
            cx.emit(ReaderEvent::Presenting(false));
            cx.notify();
        }
    }

    fn present_go(&mut self, page: usize, cx: &mut Context<Self>) {
        let last = self.page_count().saturating_sub(1);
        // Side by side: the row it's in, from its first page.
        let page = self.row_lead(page.min(last));
        if let Some(p) = self.present.as_mut()
            && page != p.page
        {
            p.page = page;
            p.shown.store(page as u64, Ordering::Relaxed);
            // A new page starts at its normal size; one held stays zoomed.
            p.magnify.kept = false;
            cx.notify();
        }
    }

    fn present_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(p) = self.present.as_ref() else {
            return;
        };
        // A row at a time: past its second page, or to the row before.
        let end = self.row_partner(p.page).unwrap_or(p.page);
        // On past the last page: the next book in the folder (GitHub #9),
        // as when reading.
        if forward && end + 1 >= self.page_count() {
            cx.emit(ReaderEvent::PastEnd);
            return;
        }
        if !forward && p.page == 0 {
            return;
        }
        let page = if forward { end + 1 } else { p.page - 1 };
        self.present_go(page, cx);
    }

    /// The pages shown together from row lead `lead`, left to right.
    fn present_row(&self, lead: usize, right_to_left: bool) -> Vec<usize> {
        match self.row_partner(lead) {
            Some(partner) if right_to_left => vec![partner, lead],
            Some(partner) => vec![lead, partner],
            None => vec![lead],
        }
    }

    /// The row from `lead` fitted into `area` (logical px): each page's
    /// picture (from the cache or asked for; a smaller render of it stands
    /// in meanwhile) and its size on screen.
    fn present_row_images(
        &mut self,
        lead: usize,
        area: (f32, f32),
        right_to_left: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Sheet> {
        let pages = self.present_row(lead, right_to_left);
        let sizes: Vec<(f32, f32)> = pages
            .iter()
            .map(|&ix| {
                let s = self.page_size(ix);
                (s.w, s.h)
            })
            .collect();
        // Settings › Reading's gap between pages side by side (GitHub #67).
        let gap = if pages.len() > 1 {
            self.spread_gap
        } else {
            0.0
        };
        let h = row_height(&sizes, area, gap);
        pages
            .into_iter()
            .zip(sizes)
            .map(|(ix, (_, ph))| self.present_image(ix, h / ph.max(1.0), window, cx))
            .collect()
    }

    /// Page `ix` at `fit` logical px a point, from the cache or asked for; a
    /// smaller render of it stands in meanwhile.
    fn present_image(
        &mut self,
        ix: usize,
        fit: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Sheet {
        let size = self.page_size(ix);
        let shown = (size.w * fit, size.h * fit);
        let scale = fit * window.scale_factor();
        let key = PageKey {
            page: ix as u32,
            scale_key: scale_key(scale),
            rotation: self.rotation,
        };
        if let Some(image) = self.cache.get(&key) {
            return (Some(image), shown);
        }
        let Some(p) = self.present.as_ref() else {
            return (None, shown);
        };
        let on_screen = p.shown.clone();
        let page = ix as u64;
        // The row on screen and the rows either side (two pages each).
        let wanted: crate::engine::Wanted = Arc::new(move || {
            let now = on_screen.load(Ordering::Relaxed);
            page + 2 >= now && page <= now + 3
        });
        self.request_for(ix, key, scale, RenderFor::Thumbnail(wanted), cx);
        (self.cache.any_for_page(ix as u32, self.rotation), shown)
    }

    /// Keys presenting takes before the page's own: page numbers, Enter,
    /// Backspace, and B / W to blank the screen (any key brings it back).
    fn present_key(&mut self, e: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let Some(p) = self.present.as_mut() else {
            return;
        };
        let k = &e.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        if p.blank.is_some() {
            p.blank = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.key == "z" {
            // Held down, the key repeats: only the first press counts.
            if !e.is_held {
                p.magnify.press();
                self.show_magnify_badge(cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match k.key.as_str() {
            d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => {
                if p.typed.len() < 6 {
                    p.typed.push_str(d);
                }
            }
            "backspace" if !p.typed.is_empty() => {
                p.typed.pop();
            }
            "enter" if !p.typed.is_empty() => {
                let n = std::mem::take(&mut p.typed).parse::<usize>().unwrap_or(1);
                self.present_go(n.saturating_sub(1), cx);
            }
            "b" | "." => p.blank = Some(true),
            "w" | "," => p.blank = Some(false),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Esc: a page number being typed goes, then a kept magnifier, then the
    /// presentation. (Esc is a binding, so it never reaches `present_key`.)
    fn present_escape(&mut self, cx: &mut Context<Self>) {
        match self.present.as_mut() {
            Some(p) if !p.typed.is_empty() => p.typed.clear(),
            Some(p) if p.magnify.on() => {
                p.magnify.kept = false;
                p.magnify.held = None;
            }
            _ => return self.stop_presenting(cx),
        }
        cx.notify();
    }

    /// Z or the middle button let go.
    fn magnify_release(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.present.as_mut() {
            p.magnify.release();
            cx.notify();
        }
    }

    /// Show the zoom in a corner for a moment.
    fn show_magnify_badge(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.present.as_mut() else {
            return;
        };
        p.magnify.badge_until = Some(std::time::Instant::now() + MAGNIFY_BADGE);
        let timer = cx.background_executor().timer(MAGNIFY_BADGE);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The row on screen magnified around `pointer`: each page where it
    /// goes, drawn sharper (the picture on screen stretched meanwhile).
    fn magnified_row(
        &mut self,
        lead: usize,
        row: &[Sheet],
        area: (f32, f32),
        pointer: (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Placed> {
        let z = self.magnify_zoom;
        let rtl = self.right_to_left(cx);
        let pages = self.present_row(lead, rtl);
        let gap = if row.len() > 1 { self.spread_gap } else { 0.0 };
        // Laid out as the row is unmagnified: side by side, centred.
        let width: f32 =
            row.iter().map(|(_, (w, _))| w).sum::<f32>() + gap * row.len().saturating_sub(1) as f32;
        let mut x = (area.0 - width) / 2.0;
        let scale = window.scale_factor();
        let mut out = Vec::with_capacity(row.len());
        for (&ix, (image, (w, h))) in pages.iter().zip(row) {
            let at = magnified((x, (area.1 - h) / 2.0), (*w, *h), pointer, z);
            x += w + gap;
            let fit = h / self.page_size(ix).h.max(1.0);
            let sharp = magnify_render((*w, *h), z, scale);
            let (big, _) = self.present_image(ix, fit * sharp, window, cx);
            out.push((big.or_else(|| image.clone()), at));
        }
        out
    }

    /// The whole reader while presenting.
    pub(super) fn present_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = self.present.as_ref().map_or(0, |p| p.page);
        let vp = window.viewport_size();
        let area = (f32::from(vp.width), f32::from(vp.height));
        if let Some(p) = self.present.as_mut() {
            p.area = Some(area);
        }
        if self.is_book() {
            self.check_book_layout(cx);
        }
        let rtl = self.right_to_left(cx);
        let row = self.present_row_images(page, area, rtl, window, cx);
        // The rows either side, ready before they're asked for: going back
        // is as quick as going on.
        let end = self.row_partner(page).unwrap_or(page);
        if end + 1 < self.page_count() {
            let _ = self.present_row_images(end + 1, area, rtl, window, cx);
        }
        if page > 0 {
            let before = self.row_lead(page - 1);
            let _ = self.present_row_images(before, area, rtl, window, cx);
        }
        // The magnifier: only once the row on screen is drawn, so the
        // pages it zooms are the ones it says.
        let pointer = self
            .present
            .as_ref()
            .filter(|p| p.magnify.on())
            // The pointer not moved yet: around the middle of the screen.
            .map(|p| p.pointer.unwrap_or((area.0 / 2.0, area.1 / 2.0)));
        let zoomed = match pointer {
            Some(pointer) if row.iter().all(|(i, _)| i.is_some()) => {
                Some(self.magnified_row(page, &row, area, pointer, window, cx))
            }
            _ => None,
        };
        // Not drawn yet (not even small): the last pictures stay up until
        // they are, instead of an empty white sheet.
        let sheets: Vec<Sheet> = if row.iter().all(|(i, _)| i.is_some()) {
            if let Some(p) = self.present.as_mut() {
                p.last = Some(
                    row.iter()
                        .filter_map(|(i, size)| Some((i.clone()?, *size)))
                        .collect(),
                );
            }
            row
        } else {
            match self.present.as_ref().and_then(|p| p.last.clone()) {
                Some(last) => last.into_iter().map(|(i, size)| (Some(i), size)).collect(),
                None => row,
            }
        };
        let badge = self
            .present
            .as_ref()
            .filter(|p| p.magnify.on())
            .and_then(|p| p.magnify.badge_until)
            .filter(|&t| t > std::time::Instant::now())
            .map(|_| zoom_label(self.magnify_zoom));
        crate::fire_first_paint(window, cx);
        let (blank, typed, still) = self
            .present
            .as_ref()
            .map_or((None, String::new(), false), |p| {
                (p.blank, p.typed.clone(), p.moved.elapsed() >= POINTER_IDLE)
            });
        div()
            .id("reader")
            .key_context(READER)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .relative()
            .overflow_hidden()
            .bg(gpui::black())
            .cursor(if still {
                gpui::CursorStyle::None
            } else {
                gpui::CursorStyle::Arrow
            })
            .capture_key_down(cx.listener(|r, e: &gpui::KeyDownEvent, _, cx| r.present_key(e, cx)))
            .on_mouse_move(cx.listener(|r, e: &gpui::MouseMoveEvent, _, cx| {
                let Some(p) = r.present.as_mut() else { return };
                let was_still = p.moved.elapsed() >= POINTER_IDLE;
                p.moved = std::time::Instant::now();
                p.pointer = Some((f32::from(e.position.x), f32::from(e.position.y)));
                // Magnified, the zoom follows the pointer.
                if was_still || p.magnify.on() {
                    cx.notify();
                }
                // Look again once it could have gone still.
                let timer = cx.background_executor().timer(POINTER_IDLE);
                cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }))
            .on_action(cx.listener(|r, _: &NextPage, _, cx| r.present_step(true, cx)))
            .on_action(cx.listener(|r, _: &PrevPage, _, cx| r.present_step(false, cx)))
            .on_action(cx.listener(|r, _: &PageRight, _, cx| {
                let forward = page_arrow_goes_forward(true, r.right_to_left(cx));
                r.present_step(forward, cx)
            }))
            .on_action(cx.listener(|r, _: &PageLeft, _, cx| {
                let forward = page_arrow_goes_forward(false, r.right_to_left(cx));
                r.present_step(forward, cx)
            }))
            .on_action(cx.listener(|r, _: &ScrollDown, _, cx| r.present_step(true, cx)))
            .on_action(cx.listener(|r, _: &ScrollUp, _, cx| r.present_step(false, cx)))
            .on_action(cx.listener(|r, _: &ScreenDown, _, cx| r.present_step(true, cx)))
            .on_action(cx.listener(|r, _: &SpaceHand, _, cx| r.present_step(true, cx)))
            .on_action(cx.listener(|r, _: &ScreenUp, _, cx| r.present_step(false, cx)))
            .on_action(cx.listener(|r, _: &FirstPage, _, cx| r.present_go(0, cx)))
            .on_action(cx.listener(|r, _: &LastPage, _, cx| r.present_go(usize::MAX, cx)))
            .on_action(cx.listener(|r, _: &ClearSelection, _, cx| r.present_escape(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|r, _, _, cx| r.present_step(true, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|r, _, _, cx| r.present_step(false, cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|r, e: &gpui::MouseDownEvent, _, cx| {
                    let Some(p) = r.present.as_mut() else { return };
                    p.pointer = Some((f32::from(e.position.x), f32::from(e.position.y)));
                    p.magnify.press();
                    r.show_magnify_badge(cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|r, _, _, cx| r.magnify_release(cx)),
            )
            .capture_key_up(cx.listener(|r, e: &gpui::KeyUpEvent, _, cx| {
                if e.keystroke.key == "z" {
                    r.magnify_release(cx);
                }
            }))
            .on_scroll_wheel(cx.listener(|r, e: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(20.0)).y);
                let now = std::time::Instant::now();
                let Some(p) = r.present.as_mut() else { return };
                let rested = p
                    .last_wheel
                    .is_none_or(|t| now.duration_since(t) > WHEEL_GAP);
                if dy.abs() > 0.5 && rested && p.magnify.on() {
                    // Magnified, the wheel zooms instead of turning pages.
                    p.last_wheel = Some(now);
                    r.magnify_zoom = magnify_step(r.magnify_zoom, dy > 0.0);
                    r.show_magnify_badge(cx);
                    cx.notify();
                } else if dy.abs() > 0.5 && rested {
                    p.last_wheel = Some(now);
                    r.present_step(dy < 0.0, cx);
                } else if dy.abs() > 0.5 {
                    // Still the same swipe: keep it from turning more pages.
                    p.last_wheel = Some(now);
                }
            }))
            .map(|d| match zoomed {
                Some(zoomed) => d.children(zoomed.into_iter().map(|(image, (x, y, w, h))| {
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .bg(gpui::white())
                        .children(image.map(|i| img(ImageSource::Render(i)).size_full()))
                })),
                None => {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(self.spread_gap))
                            .children(sheets.into_iter().map(|(image, (w, h))| {
                                div().w(px(w)).h(px(h)).bg(gpui::white()).children(
                                    image.map(|i| img(ImageSource::Render(i)).size_full()),
                                )
                            })),
                    )
                }
            })
            .when_some(blank, |d, black| {
                d.child(div().absolute().inset_0().bg(if black {
                    gpui::black()
                } else {
                    gpui::white()
                }))
            })
            .when(!typed.is_empty(), |d| {
                // The page number being typed, small in a corner.
                d.child(
                    div()
                        .absolute()
                        .bottom(px(24.0))
                        .right(px(28.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(gpui::black().opacity(0.7))
                        .text_color(gpui::white())
                        .text_size(px(18.0))
                        .child(crate::i18n::trf("Page {n}", &[("n", &typed)])),
                )
            })
            .when_some(badge.filter(|_| typed.is_empty()), |d, label| {
                // The magnifier's zoom, for a moment after it changes.
                d.child(
                    div()
                        .absolute()
                        .bottom(px(24.0))
                        .right(px(28.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(gpui::black().opacity(0.7))
                        .text_color(gpui::white())
                        .text_size(px(18.0))
                        .child(label),
                )
            })
            .into_any_element()
    }
}

/// The magnifier's zoom as shown: "2×", "1.5×".
fn zoom_label(z: f32) -> String {
    let z = (z * 10.0).round() / 10.0;
    if z.fract() == 0.0 {
        format!("{z:.0}×")
    } else {
        format!("{z:.1}×")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_magnifier_keeps_the_point_under_the_pointer_still() {
        // A page from (100, 0), 600 × 800, zoomed 2× around (400, 300).
        let (x, y, w, h) = magnified((100.0, 0.0), (600.0, 800.0), (400.0, 300.0), 2.0);
        assert_eq!((w, h), (1200.0, 1600.0));
        // The point under the pointer, 300 across and 300 down the page,
        // is still under it.
        assert_eq!((x + 300.0 * 2.0, y + 300.0 * 2.0), (400.0, 300.0));
    }

    #[test]
    fn the_wheel_steps_through_the_zooms() {
        assert_eq!(magnify_step(2.0, true), 3.0);
        assert_eq!(magnify_step(4.0, true), 4.0);
        assert_eq!(magnify_step(2.0, false), 1.5);
        assert_eq!(magnify_step(1.5, false), 1.5);
        assert_eq!(zoom_label(1.5), "1.5×");
        assert_eq!(zoom_label(2.0), "2×");
    }

    #[test]
    fn a_tap_keeps_the_magnifier_and_a_second_tap_ends_it() {
        let mut m = Magnify::default();
        m.press();
        assert!(m.on());
        m.release();
        assert!(m.kept, "a quick tap keeps it on");
        m.press();
        m.release();
        assert!(!m.on(), "the next tap turns it off");
        // Held past a tap: off once let go.
        m.press();
        m.held = Some(std::time::Instant::now() - MAGNIFY_TAP * 2);
        m.release();
        assert!(!m.on());
    }

    #[test]
    fn a_magnified_page_is_drawn_no_larger_than_the_cap() {
        // A small page: drawn at the full zoom.
        assert_eq!(magnify_render((800.0, 1000.0), 2.0, 1.0), 2.0);
        // A large page at 4× on a high-DPI screen: held to the cap.
        let s = magnify_render((1400.0, 1800.0), 4.0, 2.0);
        assert!((1.0..4.0).contains(&s));
        let px = 1400.0 * 1800.0 * 4.0 * s * s;
        assert!(px <= MAGNIFY_PIXELS * 1.001);
    }

    #[test]
    fn a_row_fits_the_screen_at_one_height() {
        // One portrait page on a wide screen: as tall as the screen.
        assert_eq!(row_height(&[(600.0, 800.0)], (1920.0, 1080.0), 0.0), 1080.0);
        // Two side by side: still the screen's height, as they fit.
        let h = row_height(&[(600.0, 800.0), (600.0, 800.0)], (1920.0, 1080.0), 12.0);
        assert_eq!(h, 1080.0);
        // Two landscape pages: the width decides.
        let h = row_height(&[(800.0, 600.0), (800.0, 600.0)], (1920.0, 1080.0), 12.0);
        assert!((h - (1920.0 - 12.0) / (2.0 * 800.0 / 600.0)).abs() < 1e-3);
        // Different sizes share one height.
        let h = row_height(&[(600.0, 800.0), (300.0, 800.0)], (1000.0, 1080.0), 0.0);
        assert!((h - 1000.0 / (0.75 + 0.375)).abs() < 1e-3);
    }
}
