// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a link goes, without going (GitHub #36): Ctrl+click (Cmd+click on
//! a Mac) or right-click a link to
//! another place in the document (a citation's reference, a figure, a table,
//! a section) and a small card shows that part of its page, with Go there.
//! Settings › Reading › Link previews turns it off. And after following such
//! a link, a Back button floats for a few seconds (Alt+Left too).
//!
//! Lean by design: only a band of one page is drawn, off the UI thread, at
//! the screen's own sharpness; the page's blank margins are trimmed off; and
//! the picture is dropped as soon as the card closes.

use super::*;
use gpui::{Animation, AnimationExt, ElementId};
use kitab_core::{Link, LinkTarget, RenderRequest, TilePx};

/// The card at its widest and narrowest (Look up's card is 400), and its
/// side padding.
const CARD_W: f32 = 400.0;
const PAD: f32 = 16.0;
const INNER_W: f32 = CARD_W - 2.0 * PAD;
/// The tallest band of the page drawn, in points, and the tallest the
/// picture shows before it scrolls.
const BAND_MAX: f32 = 380.0;
const SHOW_MAX_H: f32 = 300.0;
/// Text usually spans about this share of a page's width: drawn so that
/// share fills the card, the trimmed picture needs no enlarging.
const TEXT_SHARE: f32 = 0.78;
/// How long the Back button stays after a jump.
const BACK_FOR: Duration = Duration::from_secs(8);

pub(super) struct LinkPreview {
    pub at: Point<Pixels>,
    /// The link's own words ("[2]", "Figure 1"), the card's title.
    pub label: String,
    pub page: u32,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub serial: u64,
    /// The band drawn: its top on the page, in points.
    pub top: f32,
    /// Device pixels per point it was drawn at, and the window's scale.
    pub scale: f32,
    pub window_scale: f32,
    pub image: Option<Arc<RenderImage>>,
    /// A reference's own text, read off its page: shown instead of a
    /// picture when the link is a citation mark ("[2]").
    pub text: Option<String>,
    /// Where the trimmed picture starts in the band drawn, in device pixels.
    pub crop_y: u32,
    pub failed: bool,
    /// The link it's for (its page and place): hovering it again with Ctrl
    /// held leaves the card as it is.
    pub from: usize,
    pub rect: kitab_core::RectPt,
}

/// What the background job came back with.
enum Drawn {
    Text(String),
    Picture(Arc<RenderImage>, u32),
}

/// A reference's text at most this long; the rest is a Go there away.
const TEXT_MAX: usize = 600;

/// How long Ctrl (Cmd) stays down over a link before its card opens.
const PEEK_AFTER: Duration = Duration::from_millis(350);

pub(super) struct BackHint {
    /// The page the jump left from.
    pub page: usize,
    pub serial: u64,
}

/// The box round what's on a band of a page (anything unlike its corner's
/// colour, the paper), with `pad` pixels to spare: (x, y, w, h). `None`
/// when the band is blank. Rows and columns are sampled every other pixel.
fn content_box(bgra: &[u8], w: u32, h: u32, pad: u32) -> Option<(u32, u32, u32, u32)> {
    if w == 0 || h == 0 || bgra.len() < (w * h * 4) as usize {
        return None;
    }
    let paper = [bgra[0], bgra[1], bgra[2]];
    let ink = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        (0..3)
            .map(|c| (i32::from(bgra[i + c]) - i32::from(paper[c])).abs())
            .sum::<i32>()
            > 48
    };
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            if ink(x, y) {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    if x0 == u32::MAX {
        return None;
    }
    let (x0, y0) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
    let (x1, y1) = ((x1 + pad + 2).min(w), (y1 + pad + 2).min(h));
    Some((x0, y0, x1 - x0, y1 - y0))
}

/// The part (x, y, w, h) of a BGRA picture `w` pixels wide.
fn crop(bgra: &[u8], w: u32, (x, y, cw, ch): (u32, u32, u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y..y + ch {
        let start = ((row * w + x) * 4) as usize;
        out.extend_from_slice(&bgra[start..start + (cw * 4) as usize]);
    }
    out
}

impl Reader {
    /// Right-click on a link to another place in this document: the card.
    pub(super) fn preview_link(
        &mut self,
        link: &Link,
        from: usize,
        at: Point<Pixels>,
        window_scale: f32,
        cx: &mut Context<Self>,
    ) {
        let (Some(doc), LinkTarget::Page { page, x, y }) = (self.doc, link.target.clone()) else {
            return;
        };
        if page as usize >= self.page_count() {
            return;
        }
        self.preview_serial += 1;
        let serial = self.preview_serial;
        let size = self.raw_page_size(page as usize);
        let (w, h) = (size.w.max(1.0), size.h.max(1.0));
        // A band of the page round the destination, mostly above it: a
        // figure's link often lands on its caption, under the picture, and
        // a reference's entry reads fine with the ones before it.
        let band = BAND_MAX.min(h);
        let top = match y {
            Some(y) => (y - band * 0.65).clamp(0.0, h - band),
            None => 0.0,
        };
        // The card's title: the link's words, when the page's text is in.
        let words = self
            .layers
            .chars
            .get(&(from as u32))
            .map(|c| kitab_core::notes::text_in(c, link.rect))
            .unwrap_or_default();
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        let label = if words.is_empty() {
            crate::i18n::trf("Link to page {page}", &[("page", &(page + 1).to_string())])
        } else if words.chars().count() > 60 {
            format!("{}…", words.chars().take(59).collect::<String>())
        } else {
            words
        };
        let window_scale = window_scale.clamp(1.0, 3.0);
        let scale = INNER_W * window_scale / (w * TEXT_SHARE);
        // A preview it replaces gives its picture back.
        if let Some(image) = self.link_preview.take().and_then(|p| p.image) {
            self.preview_released.push(image);
        }
        // A citation mark ("[2]", "12"): its reference's text reads better
        // than a picture of it.
        let citation = kitab_core::notes::is_note_mark(&label);
        let mark = label.clone();
        self.link_preview = Some(LinkPreview {
            at,
            label,
            page,
            x,
            y,
            serial,
            top,
            scale,
            window_scale,
            image: None,
            text: None,
            crop_y: 0,
            failed: false,
            from,
            rect: link.rect,
        });
        // One floating card at a time: Look up's closes.
        cx.emit(ReaderEvent::CloseLookup);
        cx.notify();
        let req = RenderRequest {
            page,
            scale,
            rotation: 0,
            tile: Some(TilePx {
                x: 0,
                y: (top * scale) as u32,
                w: (w * scale) as u32,
                h: (band * scale) as u32,
            }),
            // Never stale: it isn't part of the page view.
            generation: u64::MAX,
        };
        let look = self.page_look(cx);
        let book = self.is_book();
        let note_y = kitab_core::notes::NoteY::of(y, link.text_y);
        let engine = self.engine.clone();
        let pad = (6.0 * window_scale) as u32;
        cx.spawn(async move |this, cx| {
            let drawn = cx
                .background_spawn(async move {
                    if citation {
                        let chars = engine.page_chars(doc, page);
                        let text = kitab_core::notes::note_text(
                            &chars,
                            note_y,
                            Some(&mark),
                            TEXT_MAX,
                            book,
                        );
                        if !text.trim().is_empty() {
                            return Some(Drawn::Text(text));
                        }
                    }
                    let mut bmp = engine.render(doc, req).ok().flatten()?;
                    look.apply(&mut bmp.bgra);
                    // Only what's on the page: its blank margins go.
                    let (bgra, w, h, crop_y) =
                        match content_box(&bmp.bgra, bmp.width, bmp.height, pad) {
                            Some(b) => (crop(&bmp.bgra, bmp.width, b), b.2, b.3, b.1),
                            None => (bmp.bgra, bmp.width, bmp.height, 0),
                        };
                    let buffer = RgbaImage::from_raw(w, h, bgra)?;
                    Some(Drawn::Picture(
                        Arc::new(RenderImage::new([Frame::new(buffer)])),
                        crop_y,
                    ))
                })
                .await;
            let _ = this.update(cx, |r, cx| {
                if let Some(p) = r.link_preview.as_mut().filter(|p| p.serial == serial) {
                    p.failed = drawn.is_none();
                    match drawn {
                        Some(Drawn::Text(text)) => p.text = Some(text),
                        Some(Drawn::Picture(image, crop_y)) => {
                            p.image = Some(image);
                            p.crop_y = crop_y;
                        }
                        None => {}
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Ctrl (Cmd) held over a link: its card opens once the key has stayed
    /// down a moment over the same link, with no other key, modifier or
    /// wheel in between. Ctrl+C, Ctrl+F or Ctrl+wheel over a link never
    /// opens one. Focus stays where it is (the find field keeps it).
    pub(super) fn arm_peek(
        &mut self,
        ix: usize,
        link: &Link,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !Style::get(cx).link_preview
            || !matches!(link.target, LinkTarget::Page { .. })
            || self.previewing(ix, link.rect)
            || self.peek_armed == Some((ix, link.rect))
        {
            return;
        }
        self.peek_armed = Some((ix, link.rect));
        let serial = self.peek_serial;
        let link = link.clone();
        let timer = cx.background_executor().timer(PEEK_AFTER);
        cx.spawn_in(window, async move |this, cx| {
            timer.await;
            let _ = this.update_in(cx, |r, window, cx| {
                let still = r.peek_serial == serial
                    && r.peek_armed == Some((ix, link.rect))
                    && r.hover_link
                        .as_ref()
                        .is_some_and(|(i, l)| *i == ix && l.rect == link.rect);
                r.peek_armed = None;
                let m = window.modifiers();
                if still && super::layer::peek_held(&m) && !m.shift && !m.alt {
                    // Esc closes it: the reader takes focus only if nothing has it.
                    if window.focused(cx).is_none() {
                        window.focus(&r.focus);
                    }
                    r.close_note(cx);
                    r.preview_link(
                        &link,
                        ix,
                        window.mouse_position(),
                        window.scale_factor(),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// The workspace opened its own card (Look up): this one closes.
    pub fn close_floating(&mut self, cx: &mut Context<Self>) {
        self.disarm_peek();
        if self.link_preview.is_some() {
            self.close_link_preview(cx);
        }
    }

    /// A key, the wheel or another modifier: a Ctrl peek waiting to open won't.
    pub(super) fn disarm_peek(&mut self) {
        self.peek_serial = self.peek_serial.wrapping_add(1);
        self.peek_armed = None;
    }

    /// Whether the card is open for the link at `rect` on page `from`.
    pub(super) fn previewing(&self, from: usize, rect: kitab_core::RectPt) -> bool {
        self.link_preview
            .as_ref()
            .is_some_and(|p| p.from == from && p.rect == rect)
    }

    /// Close the card; its picture's GPU memory is freed on the next frame.
    pub(super) fn close_link_preview(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.link_preview.take() else {
            return false;
        };
        if let Some(image) = p.image {
            self.preview_released.push(image);
        }
        cx.notify();
        true
    }

    pub(super) fn go_to_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(mut p) = self.link_preview.take() {
            if let Some(image) = p.image.take() {
                self.preview_released.push(image);
            }
            self.follow(
                &LinkTarget::Page {
                    page: p.page,
                    x: p.x,
                    y: p.y,
                },
                cx,
            );
            cx.notify();
        }
    }

    /// After a link took the reader from `page`: Back floats for a while.
    pub(super) fn offer_back(&mut self, page: usize, cx: &mut Context<Self>) {
        if page == self.current_page() {
            return;
        }
        self.preview_serial += 1;
        let serial = self.preview_serial;
        self.back_hint = Some(BackHint { page, serial });
        cx.notify();
        let timer = cx.background_executor().timer(BACK_FOR);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |r, cx| {
                if r.back_hint.as_ref().is_some_and(|b| b.serial == serial) {
                    r.back_hint = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The card, by the link that was right-clicked, laid out like Look up's:
    /// a header (an icon, the page, the link's own words, close), the
    /// trimmed picture on the card itself, and a footer with Go there.
    pub(super) fn link_preview_view(
        &self,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = self.link_preview.as_ref()?;
        let (body, width) = match (&p.text, &p.image) {
            (Some(text), _) => (
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .children(text.lines().filter(|l| !l.trim().is_empty()).map(|l| {
                        div()
                            .text_size(px(13.5))
                            .line_height(px(21.0))
                            .text_color(st.c(|c| c.text))
                            .child(l.trim().to_string())
                    }))
                    .into_any_element(),
                CARD_W,
            ),
            (None, Some(image)) => {
                let size = image.size(0);
                let (iw, ih) = (size.width.0.max(1) as f32, size.height.0.max(1) as f32);
                // At the screen's own size, or smaller to fit the card.
                let w = (iw / p.window_scale).min(INNER_W);
                let h = w * ih / iw;
                let k = w / iw;
                // Where the link lands, as a small mark beside the picture.
                let mark = p.y.map(|y| {
                    let at = ((y - p.top) * p.scale - p.crop_y as f32) * k;
                    div()
                        .absolute()
                        .left(px(-9.0))
                        .top(px((at - 8.0).clamp(0.0, (h - 16.0).max(0.0))))
                        .w(px(3.0))
                        .h(px(16.0))
                        .rounded(px(2.0))
                        .bg(st.c(|c| c.accent))
                });
                let picture = div()
                    .relative()
                    .w(px(w))
                    .h(px(h))
                    .child(
                        div().size_full().rounded(px(6.0)).overflow_hidden().child(
                            gpui::img(gpui::ImageSource::Render(image.clone()))
                                .w(px(w))
                                .h(px(h)),
                        ),
                    )
                    .children(mark);
                let picture = if st.animations {
                    picture
                        .with_animation(
                            ElementId::NamedInteger("link-preview-in".into(), p.serial),
                            Animation::new(motion::BASE).with_easing(gpui::ease_out_quint()),
                            |el, v| el.opacity(v),
                        )
                        .into_any_element()
                } else {
                    picture.into_any_element()
                };
                // As wide as while it was being drawn, the picture centred:
                // the card doesn't jump when it arrives.
                (
                    div()
                        .flex()
                        .justify_center()
                        .child(picture)
                        .into_any_element(),
                    CARD_W,
                )
            }
            (None, None) if p.failed => (
                div()
                    .py(px(10.0))
                    .text_size(px(13.0))
                    .text_color(st.c(|c| c.muted))
                    .child(crate::i18n::tr("Couldn't draw that part of the page."))
                    .into_any_element(),
                CARD_W,
            ),
            // Being drawn: quiet lines where the text will be, as Look up.
            (None, None) => {
                let ink = st.c(|c| c.text).opacity(0.09);
                let lines = div().flex().flex_col().gap(px(11.0)).py(px(6.0)).children(
                    [1.0, 0.94, 0.97, 0.6].map(|share| {
                        div()
                            .w(gpui::relative(share))
                            .h(px(10.0))
                            .rounded(px(5.0))
                            .bg(ink)
                    }),
                );
                let lines = if st.animations {
                    lines
                        .with_animation(
                            ElementId::NamedInteger("link-preview-wait".into(), p.serial),
                            Animation::new(Duration::from_millis(1400))
                                .repeat()
                                .with_easing(gpui::pulsating_between(0.45, 1.0)),
                            |el, v| el.opacity(v),
                        )
                        .into_any_element()
                } else {
                    lines.into_any_element()
                };
                (lines, CARD_W)
            }
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(PAD))
            .pt(px(14.0))
            .pb(px(10.0))
            .child(
                svg()
                    .path(icon("link"))
                    .size(px(18.0))
                    .flex_none()
                    .text_color(st.c(|c| c.accent)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(st.c(|c| c.faint))
                            .child(crate::i18n::trf(
                                "Page {n}",
                                &[("n", &(p.page + 1).to_string())],
                            )),
                    )
                    .child(
                        div()
                            .id("link-preview-label")
                            .truncate()
                            .text_size(px(15.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(st.c(|c| c.text))
                            .when(p.label.chars().count() > 34, |d| d.tip(p.label.clone()))
                            .child(p.label.clone()),
                    ),
            )
            .child(
                crate::kbd::stop(div().id("link-preview-close"), st)
                    .size(px(26.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(st.hover_bg()))
                    .tip(crate::i18n::tr("Close  Esc"))
                    .on_click(cx.listener(|r, _, _, cx| {
                        r.close_link_preview(cx);
                    }))
                    .child(
                        svg()
                            .path(icon("close"))
                            .size(px(14.0))
                            .text_color(st.c(|c| c.muted)),
                    ),
            );
        let footer = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(PAD))
            .py(px(10.0))
            .border_t_1()
            .border_color(st.c(|c| c.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(st.c(|c| c.faint))
                    .child(crate::i18n::tr("In this document")),
            )
            // Copy: a reference's own text when the card shows one, else
            // where the link goes ("Title, p. 42").
            .child({
                let (copy, tip) = match &p.text {
                    Some(text) => (
                        text.trim().to_string(),
                        crate::i18n::tr("Copy the reference"),
                    ),
                    None => {
                        let title = self.doc_title().unwrap_or_else(|| self.title().to_string());
                        let page = self.page_label(p.page as usize, st);
                        (
                            crate::cite::source_line(&title, Some((&page, &page))),
                            crate::i18n::tr("Copy where it goes (title and page)"),
                        )
                    }
                };
                crate::kbd::stop(div().id("link-preview-copy"), st)
                    .size(px(28.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(st.hover_bg()))
                    .tip(tip)
                    .on_click(move |_, _, cx: &mut App| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()))
                    })
                    .child(
                        svg()
                            .path(icon("copy"))
                            .size(px(14.0))
                            .text_color(st.c(|c| c.muted)),
                    )
            })
            .child(
                crate::kbd::stop_solid(div().id("link-preview-go"), st)
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .border_1()
                    .border_color(st.c(|c| c.line))
                    .bg(st.c(|c| c.raised))
                    .hover(|d| d.bg(st.raised_hover()))
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.text))
                    .tip(crate::i18n::tr("Enter · Back or Alt+Left comes back"))
                    .on_click(cx.listener(|r, _, _, cx| r.go_to_preview(cx)))
                    .child(crate::i18n::tr("Go there"))
                    .child(
                        svg()
                            .path(icon("arrow-right"))
                            .size(px(13.0))
                            .text_color(st.c(|c| c.muted)),
                    ),
            );
        Some(
            gpui::deferred(
                gpui::anchored()
                    // Below the pointer, clear of the link's tooltip.
                    .position(p.at + gpui::point(px(-12.0), px(30.0)))
                    .snap_to_window_with_margin(px(12.0))
                    .child(motion::enter(
                        div()
                            .id("link-preview")
                            .occlude()
                            .on_mouse_down_out(cx.listener(|r, _, _, cx| {
                                r.close_link_preview(cx);
                            }))
                            .w(px(width))
                            .flex()
                            .flex_col()
                            .rounded(px(12.0))
                            .bg(st.c(|c| c.raised))
                            .border_1()
                            .border_color(st.c(|c| c.line))
                            .shadow(st.float())
                            .child(header)
                            .child(
                                div()
                                    .id("link-preview-body")
                                    .max_h(px(SHOW_MAX_H))
                                    .overflow_y_scroll()
                                    .px(px(PAD))
                                    .pb(px(12.0))
                                    .child(body),
                            )
                            .child(footer),
                        ElementId::NamedInteger("link-preview".into(), p.serial),
                        st.animations,
                        motion::From::Above(4.0),
                        motion::FAST,
                        Duration::ZERO,
                    )),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Back to the page a link left from, floating at the top for a while.
    pub(super) fn back_hint_view(&self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.back_hint.as_ref()?;
        let page = b.page;
        Some(
            div()
                .absolute()
                // Below the markup bar when it's open, never over its tools.
                .top(px(14.0
                    + self.top_inset
                    + if self.markup_on() { 54.0 } else { 0.0 }))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(motion::enter(
                    div()
                        .id("back-hint")
                        .occlude()
                        .h(px(32.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(st.c(|c| c.raised))
                        .shadow(st.float())
                        .border_1()
                        .border_color(st.c(|c| c.line))
                        .text_size(px(13.0))
                        .text_color(st.c(|c| c.text))
                        .hover(|d| d.bg(st.raised_hover()))
                        .tip("Alt+Left")
                        .on_click(cx.listener(|r, _, _, cx| {
                            r.back_hint = None;
                            r.history(true, cx);
                        }))
                        .child(
                            svg()
                                .path(icon("arrow-left"))
                                .size(px(14.0))
                                .text_color(st.c(|c| c.accent)),
                        )
                        .child(crate::i18n::trf(
                            "Back to page {page}",
                            &[("page", &(page + 1).to_string())],
                        )),
                    ElementId::NamedInteger("back-hint".into(), b.serial),
                    st.animations,
                    motion::From::Above(6.0),
                    motion::FAST,
                    Duration::ZERO,
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{content_box, crop};

    /// A white 10×6 picture with a black 2×2 square at (4, 2).
    fn picture() -> Vec<u8> {
        let mut px = vec![255u8; 10 * 6 * 4];
        for (x, y) in [(4, 2), (5, 2), (4, 3), (5, 3)] {
            let i = (y * 10 + x) * 4;
            px[i..i + 3].copy_from_slice(&[0, 0, 0]);
        }
        px
    }

    #[test]
    fn the_blank_margins_are_trimmed() {
        let px = picture();
        // Sampled every other pixel, the square is found at (4, 2), plus
        // the padding (one pixel, and the sampling's two).
        assert_eq!(content_box(&px, 10, 6, 1), Some((3, 1, 4, 4)));
        let b = content_box(&px, 10, 6, 0).expect("ink");
        assert_eq!(crop(&px, 10, b).len(), (b.2 * b.3 * 4) as usize);
        // A blank band, or one too short for its size, has nothing to trim.
        assert_eq!(content_box(&vec![255u8; 10 * 6 * 4], 10, 6, 1), None);
        assert_eq!(content_box(&px[..8], 10, 6, 1), None);
    }
}
