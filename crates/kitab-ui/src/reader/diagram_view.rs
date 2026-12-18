// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mermaid diagrams up close (GitHub #41, DESIGN.md § Mermaid diagrams).
//! A diagram in a Markdown document shows, on hover, Expand, Open larger,
//! Copy image and Save. Expanded, it leaves the text column for a frame as
//! wide as the reader, where Ctrl+wheel zooms and a drag moves it. Open
//! larger shows it in a lightbox over the reader, where the wheel zooms.
//! Zoomed in, the diagram is drawn again, sharp, once zooming settles
//! (`Reader::want_sharp`).
//!
//! The lightbox also shows a picture from a page (an EPUB's illustration, a
//! figure in a PDF) at its own resolution: the page menu's View picture
//! (GitHub #81).

use super::mermaid::Colours;
use super::{Reader, ReaderEvent};
use crate::icons::icon;
use crate::style::Style;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, CursorStyle, DispatchPhase, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, RenderImage, ScrollDelta, ScrollWheelEvent,
    StatefulInteractiveElement, Styled, WeakEntity, Window, canvas, div, img,
    prelude::FluentBuilder, px, svg,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub(super) const MIN_ZOOM: f32 = 0.1;
pub(super) const MAX_ZOOM: f32 = 8.0;
/// One press of + or −, or one notch of the wheel.
const ZOOM_STEP: f32 = 1.25;
/// Room kept round a fitted diagram.
const FIT_PAD: f32 = 24.0;
/// This much of a dragged diagram always stays in its frame.
const KEEP: f32 = 48.0;
/// A fitted diagram in the lightbox grows to at most this zoom.
const BOX_FIT_MAX: f32 = 2.0;
/// The lightbox's inset from the reader's edges, and its header's height.
const BOX_INSET: f32 = 24.0;
const BOX_HEAD: f32 = 52.0;
/// An expanded diagram's header.
pub(super) const FRAME_HEAD: f32 = 40.0;

/// A diagram's zoom (screen pixels per diagram pixel) and where its top
/// left corner is, from its frame's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

impl View {
    /// A `w` × `h` diagram at `zoom`, centred in a `sw` × `sh` frame.
    pub fn centred(zoom: f32, w: f32, h: f32, sw: f32, sh: f32) -> View {
        View {
            zoom,
            x: (sw - w * zoom) / 2.0,
            y: (sh - h * zoom) / 2.0,
        }
    }

    /// As large as fits the frame with room round it, up to `max`.
    pub fn fit(w: f32, h: f32, sw: f32, sh: f32, max: f32) -> View {
        let room = |s: f32| (s - 2.0 * FIT_PAD).max(s * 0.5).max(1.0);
        let zoom = (room(sw) / w.max(1.0))
            .min(room(sh) / h.max(1.0))
            .min(max)
            .clamp(MIN_ZOOM, MAX_ZOOM);
        View::centred(zoom, w, h, sw, sh)
    }

    /// Zoomed by `factor`, the point at (`px`, `py`) in the frame staying
    /// over the same spot of the diagram.
    pub fn zoom_at(self, factor: f32, px: f32, py: f32) -> View {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let k = zoom / self.zoom;
        View {
            zoom,
            x: px - (px - self.x) * k,
            y: py - (py - self.y) * k,
        }
    }

    /// Moved so that some of the diagram is still in the frame.
    pub fn kept(self, w: f32, h: f32, sw: f32, sh: f32) -> View {
        let (dw, dh) = (w * self.zoom, h * self.zoom);
        let keep_x = KEEP.min(dw).min(sw / 2.0);
        let keep_y = KEEP.min(dh).min(sh / 2.0);
        View {
            zoom: self.zoom,
            x: self.x.clamp(keep_x - dw, sw - keep_x),
            y: self.y.clamp(keep_y - dh, sh - keep_y),
        }
    }
}

/// A diagram's place in its frame. With no `view` it is fitted, and
/// follows the frame's size. `stage` is the frame as last drawn, in window
/// coordinates.
#[derive(Clone, Default)]
pub(super) struct Pan {
    pub view: Option<View>,
    pub stage: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Pan {
    fn size(&self) -> Option<(f32, f32)> {
        let b = self.stage.get()?;
        Some((f32::from(b.size.width), f32::from(b.size.height)))
    }

    /// The view to draw: the chosen one, or fitted to the frame. Before the
    /// frame has been drawn, fitted to `guess`.
    pub fn shown(&self, w: f32, h: f32, fit_max: f32, guess: (f32, f32)) -> View {
        let (sw, sh) = self.size().unwrap_or(guess);
        self.view
            .unwrap_or_else(|| View::fit(w, h, sw, sh, fit_max))
    }

    /// Zoom by `factor` round `at` (window coordinates), or the frame's
    /// centre.
    pub fn zoom_by(
        &mut self,
        factor: f32,
        at: Option<Point<Pixels>>,
        w: f32,
        h: f32,
        fit_max: f32,
    ) {
        let Some(b) = self.stage.get() else { return };
        let (sw, sh) = (f32::from(b.size.width), f32::from(b.size.height));
        let (px, py) = match at {
            Some(p) => (f32::from(p.x - b.origin.x), f32::from(p.y - b.origin.y)),
            None => (sw / 2.0, sh / 2.0),
        };
        let v = self.shown(w, h, fit_max, (sw, sh));
        self.view = Some(v.zoom_at(factor, px, py).kept(w, h, sw, sh));
    }

    /// 100 %: centred, or round `at` when given.
    pub fn actual(&mut self, at: Option<Point<Pixels>>, w: f32, h: f32, fit_max: f32) {
        let Some((sw, sh)) = self.size() else { return };
        match at {
            Some(_) => {
                let v = self.shown(w, h, fit_max, (sw, sh));
                self.zoom_by(1.0 / v.zoom, at, w, h, fit_max);
            }
            None => self.view = Some(View::centred(1.0, w, h, sw, sh).kept(w, h, sw, sh)),
        }
    }

    /// Moved by (`dx`, `dy`) from `start`.
    pub fn drag(&mut self, start: View, dx: f32, dy: f32, w: f32, h: f32) {
        let Some((sw, sh)) = self.size() else { return };
        let v = View {
            x: start.x + dx,
            y: start.y + dy,
            ..start
        };
        self.view = Some(v.kept(w, h, sw, sh));
    }
}

/// An expanded diagram's frame (under its header) in a reader of
/// `viewport` size: the reader's width less the page's margins, and tall
/// enough for the diagram fitted to that width, within reason.
pub(super) fn frame_size(viewport: (f32, f32), w: f32, h: f32, scale: f32) -> (f32, f32) {
    let sw = (viewport.0 - 2.0 * 28.0 - 2.0).max(200.0);
    let fit = ((sw - 2.0 * FIT_PAD) / w.max(1.0)).min(scale.max(0.5));
    let most = (viewport.1 * 0.62).max(200.0);
    (sw, (h * fit + 2.0 * FIT_PAD).clamp(200.0, most))
}

/// The lightbox: the diagram's source, the heading it sits under, its
/// zoom and place.
pub(super) struct DiagBox {
    pub src: String,
    pub title: String,
    pub pan: Pan,
    pub serial: u64,
    /// A picture from a page instead of a diagram (`src` is empty).
    pub picture: Option<BoxPicture>,
}

/// A page's picture in the lightbox: drawn at its own size.
pub(super) struct BoxPicture {
    pub image: Arc<RenderImage>,
    pub w: f32,
    pub h: f32,
    /// Where it came from, for Copy and Save.
    pub page: u32,
    pub index: usize,
}

/// A picture's PNG as the lightbox draws it (BGRA), no side longer than
/// the GPU's textures take.
fn picture_image(png: &[u8]) -> Option<Arc<RenderImage>> {
    const MAX_SIDE: u32 = 8192;
    let mut rgba = image::load_from_memory(png).ok()?.to_rgba8();
    if rgba.width() > MAX_SIDE || rgba.height() > MAX_SIDE {
        let f = MAX_SIDE as f32 / rgba.width().max(rgba.height()) as f32;
        let (w, h) = (
            ((rgba.width() as f32 * f) as u32).max(1),
            ((rgba.height() as f32 * f) as u32).max(1),
        );
        rgba = image::imageops::resize(&rgba, w, h, image::imageops::FilterType::Triangle);
    }
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(rgba)])))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// The lightbox.
    Box,
    /// An expanded diagram in the document, by its key.
    Inline(u64),
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub target: Target,
    /// The button holding it: left anywhere, middle in the lightbox.
    pub button: MouseButton,
    pub from: Point<Pixels>,
    pub start: View,
}

/// What a right-click in a Markdown page landed on: its menu starts with
/// items for it.
#[derive(Clone, Debug)]
pub(crate) enum MenuTarget {
    /// A Mermaid diagram: its source, block, key and heading.
    Diagram {
        src: String,
        ix: usize,
        key: u64,
        title: String,
        expanded: bool,
    },
    /// A local image file.
    Image(std::path::PathBuf),
    /// A link out of the document (http, https, mailto) and its words, in
    /// any format: Copy link, Copy as Markdown link, Open link.
    Link { uri: String, text: String },
    /// A picture on a page (GitHub #81): View picture, Copy, Save.
    Picture { page: u32, index: usize },
}

/// The diagram at `view`, clipped by its frame, which reports where it was
/// drawn to `pan`.
pub(super) fn stage(
    id: impl Into<gpui::ElementId>,
    (image, w, h): (Arc<RenderImage>, f32, f32),
    view: View,
    stage_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    target: Target,
    grabbing: bool,
    reader: WeakEntity<Reader>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .size_full()
        .overflow_hidden()
        .cursor(if grabbing {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::OpenHand
        })
        .on_mouse_down(MouseButton::Left, {
            let reader = reader.clone();
            move |e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let _ = reader.update(cx, |r, cx| r.diagram_press(target, e, window, cx));
            }
        })
        // The middle button moves it too, in the lightbox.
        .when(target == Target::Box, |d| {
            let reader = reader.clone();
            d.on_mouse_down(
                MouseButton::Middle,
                move |e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let _ = reader.update(cx, |r, cx| r.diagram_press(target, e, window, cx));
                },
            )
        })
        // A held diagram follows the pointer anywhere in the window: the
        // reader's own mouse-move listener hears it only over the page, and
        // never under the lightbox, so a drag there did nothing.
        .when(grabbing, |d| {
            d.child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        let moved = reader.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx: &mut App| {
                            if phase == DispatchPhase::Bubble {
                                let _ = moved.update(cx, |r, cx| {
                                    r.diagram_drag_to(e.position, e.pressed_button, cx)
                                });
                            }
                        });
                        let up = reader.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx: &mut App| {
                            if phase == DispatchPhase::Bubble {
                                let _ = up.update(cx, |r, cx| r.diagram_release(e.button, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
        })
        // The picture fills a box of the frame's size, measured as drawn.
        .child(
            div()
                .absolute()
                .inset_0()
                .on_children_prepainted(move |b, window, _| {
                    let Some(b) = b.first().copied() else { return };
                    let before = stage_at.replace(Some(b));
                    // A fitted diagram follows the frame's size: draw again
                    // when that changed (moving, as the page scrolls, doesn't).
                    if before.map(|o| o.size) != Some(b.size) {
                        window.refresh();
                    }
                })
                .child(div().size_full()),
        )
        .child(
            img(gpui::ImageSource::Render(image))
                .absolute()
                .left(px(view.x))
                .top(px(view.y))
                .w(px(w * view.zoom))
                .h(px(h * view.zoom)),
        )
}

/// An icon button for the diagram's bars: 28 px, a `muted` glyph, the
/// `hover` fill under the pointer.
pub(super) fn tool(
    id: impl Into<gpui::ElementId>,
    glyph: &'static str,
    tip: &'static str,
    st: &Style,
) -> gpui::Stateful<gpui::Div> {
    tool_lit(id, glyph, tip, false, st)
}

/// [`tool`], its glyph in `accent` when `lit` (just copied).
fn tool_lit(
    id: impl Into<gpui::ElementId>,
    glyph: &'static str,
    tip: &'static str,
    lit: bool,
    st: &Style,
) -> gpui::Stateful<gpui::Div> {
    let fg = if lit {
        st.c(|c| c.accent)
    } else {
        st.c(|c| c.muted)
    };
    crate::kbd::stop(div().id(id), st)
        .group("diagram-tool")
        .size(px(28.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .cursor_pointer()
        .hover(|d| d.bg(st.hover_bg()))
        .tip(tip)
        // A press on a button is not the start of a drag or a selection.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            svg()
                .path(icon(glyph))
                .size(px(16.0))
                .text_color(fg)
                .when(!lit, |s| {
                    s.group_hover("diagram-tool", |s| s.text_color(st.c(|c| c.text)))
                }),
        )
}

/// A `well` group of controls, as in the dock.
pub(super) fn well(st: &Style) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(9.0))
        .bg(st.c(|c| c.hover))
        .shadow(st.well())
}

/// A hairline between groups of buttons.
pub(super) fn divider(st: &Style) -> gpui::Div {
    div()
        .w(px(1.0))
        .h(px(18.0))
        .mx(px(4.0))
        .bg(st.c(|c| c.line))
}

/// − 150 % +, for `target`.
pub(super) fn zoom_group(
    id: &'static str,
    zoom: f32,
    target: Target,
    st: &Style,
    reader: WeakEntity<Reader>,
) -> gpui::Div {
    let (out, inn) = (reader.clone(), reader);
    well(st)
        .child(
            tool((id, 0usize), "minus", crate::i18n::tr("Zoom out  -"), st).on_click(
                move |_, _, cx| {
                    let _ = out.update(cx, |r, cx| {
                        r.diagram_zoom(target, 1.0 / ZOOM_STEP, None, cx)
                    });
                },
            ),
        )
        .child(
            div()
                .min_w(px(46.0))
                .flex()
                .justify_center()
                .text_size(px(12.5))
                .text_color(st.c(|c| c.text))
                .child(format!("{}%", (zoom * 100.0).round() as i32)),
        )
        .child(
            tool((id, 1usize), "plus", crate::i18n::tr("Zoom in  +"), st).on_click(
                move |_, _, cx| {
                    let _ = inn.update(cx, |r, cx| r.diagram_zoom(target, ZOOM_STEP, None, cx));
                },
            ),
        )
}

/// The diagram's own buttons: Copy image (a check for a moment once
/// copied) and Save diagram as….
pub(super) fn copy_save(
    id: &'static str,
    src: &str,
    title: &str,
    st: &Style,
    reader: WeakEntity<Reader>,
) -> [gpui::Stateful<gpui::Div>; 2] {
    let done = super::markdown::copied_recently(super::markdown::copy_key(src));
    let (copy_src, save_src, save_title) = (src.to_string(), src.to_string(), title.to_string());
    let save_reader = reader.clone();
    [
        tool_lit(
            (id, 0usize),
            if done { "check" } else { "copy" },
            if done {
                crate::i18n::tr("Copied")
            } else {
                crate::i18n::tr("Copy image")
            },
            done,
            st,
        )
        .on_click(move |_, _, cx| {
            let _ = reader.update(cx, |r, cx| r.copy_diagram(&copy_src, cx));
        }),
        tool(
            (id, 1usize),
            "download",
            crate::i18n::tr("Save diagram as…"),
            st,
        )
        .on_click(move |_, _, cx| {
            let _ = save_reader.update(cx, |_, cx| {
                cx.emit(ReaderEvent::SaveDiagram {
                    src: save_src.clone(),
                    title: save_title.clone(),
                })
            });
        }),
    ]
}

impl Reader {
    /// A drawn diagram's natural (100 %) size, for Save diagram's note.
    pub(crate) fn diagram_size(&self, src: &str) -> Option<(f32, f32)> {
        let st = self.frame_style.clone()?;
        self.diagram_picture(src, &st).map(|(_, w, h)| (w, h))
    }

    /// The heading block `ix` sits under, as plain text.
    pub(super) fn heading_before(&self, ix: usize) -> Option<String> {
        let md = self.md.as_ref()?;
        md.doc.blocks.get(..ix)?.iter().rev().find_map(|b| match b {
            kitab_md::Block::Heading { .. } => {
                Some(kitab_md::plain_text(b).trim().to_string()).filter(|t| !t.is_empty())
            }
            _ => None,
        })
    }

    /// Open larger: the lightbox, fitted.
    pub(super) fn open_diagram(
        &mut self,
        src: &str,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .heading_before(ix)
            .unwrap_or_else(|| crate::i18n::tr("Mermaid diagram").to_string());
        self.diagram_serial += 1;
        self.diagram_box = Some(DiagBox {
            src: src.to_string(),
            title,
            pan: Pan::default(),
            serial: self.diagram_serial,
            picture: None,
        });
        self.close_link_preview(cx);
        cx.emit(ReaderEvent::CloseLookup);
        // Its keys (+ − 0 1 Esc) come to this tab.
        window.focus(&self.focus);
        cx.notify();
    }

    /// Close the lightbox. False when it wasn't open.
    pub(super) fn close_diagram_box(&mut self, cx: &mut Context<Self>) -> bool {
        if self.diagram_box.take().is_none() {
            return false;
        }
        if self.diagram_drag.is_some_and(|d| d.target == Target::Box) {
            self.diagram_drag = None;
        }
        cx.notify();
        true
    }

    /// Expand a diagram in the document (or put it back in the column).
    pub(super) fn toggle_expanded(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(md) = self.md.as_mut() else { return };
        if md.expanded.remove(&key).is_none() {
            md.expanded.insert(key, Pan::default());
        }
        cx.notify();
    }

    /// The source of the diagram `target` shows, and its natural size.
    fn diagram_of(&self, target: Target) -> Option<(String, f32, f32)> {
        let st = self.frame_style.clone()?;
        let src = match target {
            Target::Box => {
                let b = self.diagram_box.as_ref()?;
                if let Some(p) = &b.picture {
                    return Some((String::new(), p.w, p.h));
                }
                b.src.clone()
            }
            Target::Inline(key) => {
                let md = self.md.as_ref()?;
                let ix = (key >> 20) as usize;
                match md.doc.blocks.get(ix)? {
                    kitab_md::Block::Mermaid(src) => src.clone(),
                    _ => return None,
                }
            }
        };
        let (_, w, h) = self.diagram_picture(&src, &st)?;
        Some((src, w, h))
    }

    /// How the expanded diagram `key` (showing `src`) is drawn, when it is
    /// expanded and drawn.
    pub(super) fn expanded_view(&self, key: u64, src: &str, st: &Style) -> Option<View> {
        let pan = self.md.as_ref()?.expanded.get(&key)?;
        let (_, w, h) = self.diagram_picture(src, st)?;
        let scale = self.md_scale();
        Some(pan.shown(w, h, scale.max(0.5), frame_size(self.viewport, w, h, scale)))
    }

    /// The biggest zoom a fitted diagram in `target` takes.
    pub(super) fn fit_max(&self, target: Target) -> f32 {
        match target {
            Target::Box => BOX_FIT_MAX,
            Target::Inline(_) => self.md_scale().max(0.5),
        }
    }

    fn pan_mut(&mut self, target: Target) -> Option<&mut Pan> {
        match target {
            Target::Box => self.diagram_box.as_mut().map(|b| &mut b.pan),
            Target::Inline(key) => self.md.as_mut()?.expanded.get_mut(&key),
        }
    }

    pub(super) fn diagram_zoom(
        &mut self,
        target: Target,
        factor: f32,
        at: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some((_, w, h)) = self.diagram_of(target) else {
            return;
        };
        // A diagram still in the column (its hover pill's − and +): expand
        // it, zoomed a step from the size it had there, centred.
        if let Target::Inline(key) = target {
            let scale = self.md_scale();
            let viewport = self.viewport;
            let Some(md) = self.md.as_mut() else { return };
            if let std::collections::hash_map::Entry::Vacant(slot) = md.expanded.entry(key) {
                let column = super::markdown::COLUMN * scale.max(0.5);
                let start = (w * scale).min(column) / w.max(1.0);
                let (sw, sh) = frame_size(viewport, w, h, scale);
                let view = View::centred(start, w, h, sw, sh)
                    .zoom_at(factor, sw / 2.0, sh / 2.0)
                    .kept(w, h, sw, sh);
                slot.insert(Pan {
                    view: Some(view),
                    ..Pan::default()
                });
                cx.notify();
                return;
            }
        }
        let max = self.fit_max(target);
        if let Some(p) = self.pan_mut(target) {
            p.zoom_by(factor, at, w, h, max);
            cx.notify();
        }
    }

    pub(super) fn diagram_fit(&mut self, target: Target, cx: &mut Context<Self>) {
        if let Some(p) = self.pan_mut(target) {
            p.view = None;
            cx.notify();
        }
    }

    pub(super) fn diagram_actual(
        &mut self,
        target: Target,
        at: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some((_, w, h)) = self.diagram_of(target) else {
            return;
        };
        let max = self.fit_max(target);
        if let Some(p) = self.pan_mut(target) {
            p.actual(at, w, h, max);
            cx.notify();
        }
    }

    /// Move the diagram by keys.
    fn diagram_nudge(&mut self, target: Target, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let Some((_, w, h)) = self.diagram_of(target) else {
            return;
        };
        let max = self.fit_max(target);
        if let Some(p) = self.pan_mut(target) {
            let Some(b) = p.stage.get() else { return };
            let guess = (f32::from(b.size.width), f32::from(b.size.height));
            let v = p.shown(w, h, max, guess);
            p.drag(v, dx, dy, w, h);
            cx.notify();
        }
    }

    /// A press on a diagram's frame: a drag starts; a double click on the
    /// lightbox's switches between fitted and 100 %, on an expanded one's
    /// opens it larger.
    pub(super) fn diagram_press(
        &mut self,
        target: Target,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        if e.button == MouseButton::Left && e.click_count >= 2 {
            self.diagram_drag = None;
            match target {
                Target::Box => {
                    let fitted = self
                        .diagram_box
                        .as_ref()
                        .is_some_and(|b| b.pan.view.is_none());
                    if fitted {
                        self.diagram_actual(target, Some(e.position), cx);
                    } else {
                        self.diagram_fit(target, cx);
                    }
                }
                Target::Inline(key) => {
                    if let Some((src, ..)) = self.diagram_of(target)
                        && !src.is_empty()
                    {
                        self.open_diagram(&src, (key >> 20) as usize, window, cx);
                    }
                }
            }
            return;
        }
        let Some((_, w, h)) = self.diagram_of(target) else {
            return;
        };
        let max = self.fit_max(target);
        let Some(p) = self.pan_mut(target) else {
            return;
        };
        let Some(b) = p.stage.get() else { return };
        let start = p.shown(
            w,
            h,
            max,
            (f32::from(b.size.width), f32::from(b.size.height)),
        );
        self.diagram_drag = Some(Drag {
            target,
            button: e.button,
            from: e.position,
            start,
        });
        cx.notify();
    }

    /// The pointer moved with a diagram held.
    pub(super) fn diagram_drag_to(
        &mut self,
        at: Point<Pixels>,
        held: Option<MouseButton>,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.diagram_drag else { return };
        // Let go outside the window: the move comes back with no button.
        if held != Some(g.button) {
            self.diagram_drag = None;
            cx.notify();
            return;
        }
        let Some((_, w, h)) = self.diagram_of(g.target) else {
            self.diagram_drag = None;
            return;
        };
        let (dx, dy) = (f32::from(at.x - g.from.x), f32::from(at.y - g.from.y));
        if let Some(p) = self.pan_mut(g.target) {
            p.drag(g.start, dx, dy, w, h);
            cx.notify();
        }
    }

    /// A right-click landed on `t` (the page's own handler opens the menu
    /// after this one).
    pub(super) fn set_menu_target(&mut self, t: MenuTarget) {
        self.menu_target = Some(t);
    }

    /// What the right-click that opened the menu landed on, once.
    pub(crate) fn take_menu_target(&mut self) -> Option<MenuTarget> {
        self.menu_target.take()
    }

    /// The menu's Open larger.
    pub(crate) fn open_diagram_at(
        &mut self,
        src: &str,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_diagram(src, ix, window, cx);
    }

    /// The menu's Expand / Back to the column.
    pub(crate) fn toggle_diagram(&mut self, key: u64, cx: &mut Context<Self>) {
        self.toggle_expanded(key, cx);
    }

    /// The menu's Copy image, for a diagram.
    pub(crate) fn copy_diagram_image(&mut self, src: &str, cx: &mut Context<Self>) {
        self.copy_diagram(src, cx);
    }

    /// Copy image, for an image file: its own bytes, which the clipboard
    /// also gets as a bitmap.
    pub(crate) fn copy_image_file(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move { image_for_clipboard(&path) })
                .await;
            let _ = this.update(cx, |_, cx| match read {
                Ok(image) => cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image)),
                Err(e) => cx.emit(ReaderEvent::Message(crate::i18n::trf(
                    "Couldn't copy the image: {error}",
                    &[("error", &e.to_string())],
                ))),
            });
        })
        .detach();
    }

    /// A button came up: the drag it held ends.
    pub(super) fn diagram_release(&mut self, button: MouseButton, cx: &mut Context<Self>) {
        if self.diagram_drag.is_some_and(|g| g.button == button) {
            self.diagram_drag = None;
            cx.notify();
        }
    }

    /// The wheel over a diagram's frame: zoom round the pointer. A touchpad
    /// without Ctrl moves the diagram instead (its pinch comes with Ctrl).
    pub(super) fn diagram_wheel(
        &mut self,
        target: Target,
        e: &ScrollWheelEvent,
        cx: &mut Context<Self>,
    ) {
        let zoom_key = e.modifiers.control || e.modifiers.platform;
        match e.delta {
            ScrollDelta::Pixels(by) if !zoom_key => {
                self.diagram_nudge(target, f32::from(by.x), f32::from(by.y), cx);
            }
            ScrollDelta::Pixels(by) => {
                // 200 px of a pinch for each e-fold, as the page's zoom.
                let factor = (f32::from(by.y) / 200.0).exp();
                self.diagram_zoom(target, factor, Some(e.position), cx);
            }
            ScrollDelta::Lines(lines) => {
                if lines.y != 0.0 {
                    let factor = ZOOM_STEP.powf(lines.y.clamp(-3.0, 3.0));
                    self.diagram_zoom(target, factor, Some(e.position), cx);
                }
            }
        }
    }

    /// The lightbox's keys. True when the key was used.
    pub(super) fn diagram_box_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.diagram_box.is_none() {
            return false;
        }
        let t = Target::Box;
        match key {
            "escape" => {
                self.close_diagram_box(cx);
            }
            "+" | "=" => self.diagram_zoom(t, ZOOM_STEP, None, cx),
            "-" => self.diagram_zoom(t, 1.0 / ZOOM_STEP, None, cx),
            "0" => self.diagram_fit(t, cx),
            "1" => self.diagram_actual(t, None, cx),
            "left" => self.diagram_nudge(t, 60.0, 0.0, cx),
            "right" => self.diagram_nudge(t, -60.0, 0.0, cx),
            "up" => self.diagram_nudge(t, 0.0, 60.0, cx),
            "down" => self.diagram_nudge(t, 0.0, -60.0, cx),
            _ => return false,
        }
        true
    }

    /// Copy image: drawn at 2× in the theme's colours on its background.
    pub(super) fn copy_diagram(&mut self, src: &str, cx: &mut Context<Self>) {
        let Some(st) = self.frame_style.clone() else {
            return;
        };
        let (theme, bg) = super::mermaid::export_theme(&st, Colours::Theme);
        let src = src.to_string();
        cx.spawn(async move |this, cx| {
            let key = super::markdown::copy_key(&src);
            let drawn = cx
                .background_spawn(async move { super::mermaid::png(&src, &theme, 2.0, Some(&bg)) })
                .await;
            let _ = this.update(cx, |_, cx| match drawn {
                Ok((bytes, ..)) => {
                    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
                    super::markdown::mark_copied(key, cx);
                }
                Err(e) => cx.emit(ReaderEvent::Message(crate::i18n::trf(
                    "Couldn't copy the diagram: {error}",
                    &[("error", &e.to_string())],
                ))),
            });
        })
        .detach();
    }

    /// The lightbox, over the reader.
    pub(super) fn diagram_box_view(
        &mut self,
        st: &Style,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (src, title, serial, page_picture) = {
            let b = self.diagram_box.as_ref()?;
            let p = b.picture.as_ref();
            (
                b.src.clone(),
                b.title.clone(),
                b.serial,
                p.map(|p| ((p.image.clone(), p.w, p.h), p.page, p.index)),
            )
        };
        let from_page = page_picture
            .as_ref()
            .map(|(_, page, index)| (*page, *index));
        let page_picture = page_picture.map(|(p, ..)| p);
        // Its picture: the reader's own, asked for if the zoom changed it.
        let picture = match &page_picture {
            Some(p) => Some(p.clone()),
            None => {
                self.diagram(&src, st, cx);
                self.diagram_picture(&src, st)
            }
        };
        let guess = (
            (self.viewport.0 - 2.0 * BOX_INSET).max(100.0),
            (self.viewport.1 - 2.0 * BOX_INSET - BOX_HEAD).max(100.0),
        );
        let b = self.diagram_box.as_ref()?;
        let view = picture
            .as_ref()
            .map(|(_, w, h)| b.pan.shown(*w, *h, BOX_FIT_MAX, guess));
        let stage_at = b.pan.stage.clone();
        let picture = if page_picture.is_some() {
            page_picture
        } else {
            if let (Some(v), Some(_)) = (view, picture.as_ref()) {
                let want = v.zoom * window.scale_factor();
                self.want_sharp(&src, st, want, cx);
            }
            // Again: the sharp picture may have been there already.
            self.diagram_picture(&src, st)
        };
        let grabbing = self.diagram_drag.is_some_and(|d| d.target == Target::Box);
        let reader = cx.weak_entity();
        let file = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let close = {
            let reader = reader.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                let _ = reader.update(cx, |r, cx| r.close_diagram_box(cx));
            }
        };
        // Zoom in the header's toolbar: − % +, then Fit and 1:1.
        let zoom = view.map_or(1.0, |v| v.zoom);
        let zoom_ctl = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(zoom_group(
                "diagram-box-zoom",
                zoom,
                Target::Box,
                st,
                reader.clone(),
            ))
            .child(
                well(st)
                    .child(
                        tool("diagram-box-fit", "focus", crate::i18n::tr("Fit  0"), st).on_click({
                            let reader = reader.clone();
                            move |_, _, cx| {
                                let _ = reader.update(cx, |r, cx| r.diagram_fit(Target::Box, cx));
                            }
                        }),
                    )
                    .child(
                        crate::kbd::stop(div().id("diagram-box-actual"), st)
                            .h(px(28.0))
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .rounded(px(7.0))
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .text_color(st.c(|c| c.muted))
                            .hover(|d| d.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                            .tip(crate::i18n::tr("Actual size  1"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click({
                                let reader = reader.clone();
                                move |_, _, cx| {
                                    let _ = reader.update(cx, |r, cx| {
                                        r.diagram_actual(Target::Box, None, cx)
                                    });
                                }
                            })
                            .child("1:1"),
                    ),
            );
        let [copy, save] = match from_page {
            Some((page, index)) => picture_copy_save(page, index, st, reader.clone()),
            None => copy_save("diagram-box-act", &src, &title, st, reader.clone()),
        };
        let kind = match (from_page, &picture) {
            (Some(_), Some((_, w, h))) => crate::i18n::trf(
                "{w} × {h} pixels · {file}",
                &[
                    ("w", &w.to_string()),
                    ("h", &h.to_string()),
                    ("file", &file),
                ],
            ),
            _ => crate::i18n::trf("Mermaid diagram · {file}", &[("file", &file)]),
        };
        let head = div()
            .h(px(BOX_HEAD))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.0))
            .pl(px(18.0))
            .pr(px(12.0))
            .border_b_1()
            .border_color(st.c(|c| c.line))
            .child(
                div()
                    .flex_none()
                    .max_w(px(420.0))
                    .truncate()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(st.c(|c| c.text))
                    .child(title.clone()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.faint))
                    .child(kind),
            )
            .child(div().flex_1())
            .child(zoom_ctl)
            .child(divider(st))
            .child(copy)
            .child(save)
            .child(divider(st))
            .child(
                tool(
                    "diagram-box-close",
                    "close",
                    crate::i18n::tr("Close  Esc"),
                    st,
                )
                .on_click(close.clone()),
            );

        let body = match (&picture, view) {
            (Some((image, w, h)), Some(v)) => stage(
                "diagram-box-stage",
                (image.clone(), *w, *h),
                v,
                stage_at,
                Target::Box,
                grabbing,
                reader.clone(),
            )
            .on_scroll_wheel({
                let reader = reader.clone();
                move |e: &ScrollWheelEvent, _, cx| {
                    cx.stop_propagation();
                    let _ = reader.update(cx, |r, cx| r.diagram_wheel(Target::Box, e, cx));
                }
            })
            .into_any_element(),
            _ => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.0))
                .text_color(st.c(|c| c.faint))
                .child(crate::i18n::tr("Drawing the diagram…"))
                .into_any_element(),
        };

        let hint = div()
            .absolute()
            .left(px(18.0))
            .bottom(px(16.0))
            .text_size(px(11.5))
            .text_color(st.c(|c| c.faint))
            .child(crate::i18n::tr(
                "Scroll to zoom · drag to move · Esc closes",
            ));

        let panel = div()
            .id("diagram-box")
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(16.0))
            .overflow_hidden()
            .bg(st.c(|c| c.raised))
            .shadow(st.modal())
            .border_1()
            .border_color(st.c(|c| c.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .bg(st.c(|c| c.bg))
                    .child(body)
                    .child(hint),
            );
        let panel = crate::motion::enter(
            panel,
            gpui::ElementId::NamedInteger("diagram-box-in".into(), serial),
            st.animations,
            crate::motion::From::Below(10.0),
            crate::motion::BASE,
            std::time::Duration::ZERO,
        );
        // The inset is the outer box's: the entrance moves the panel inside.
        let panel = div()
            .absolute()
            .top(px(BOX_INSET + self.top_inset))
            .left(px(BOX_INSET))
            .right(px(BOX_INSET))
            .bottom(px(BOX_INSET))
            .child(div().size_full().child(panel));
        Some(
            div()
                .id("diagram-box-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .bg(st.c(|c| c.scrim))
                .on_mouse_down(MouseButton::Left, {
                    let reader = reader.clone();
                    move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = reader.update(cx, |r, cx| r.close_diagram_box(cx));
                    }
                })
                // The page under it doesn't scroll.
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .child(panel)
                .into_any_element(),
        )
    }
}

/// A page picture's Copy picture and Save picture as… in the lightbox.
fn picture_copy_save(
    page: u32,
    index: usize,
    st: &Style,
    reader: WeakEntity<Reader>,
) -> [gpui::Stateful<gpui::Div>; 2] {
    let done = super::markdown::copied_recently(picture_key(page, index));
    let save_reader = reader.clone();
    [
        tool_lit(
            ("picture-box-act", 0usize),
            if done { "check" } else { "copy" },
            if done {
                crate::i18n::tr("Copied")
            } else {
                crate::i18n::tr("Copy picture")
            },
            done,
            st,
        )
        .on_click(move |_, _, cx| {
            let _ = reader.update(cx, |r, cx| r.copy_picture(page, index, cx));
        }),
        tool(
            ("picture-box-act", 1usize),
            "download",
            crate::i18n::tr("Save picture as…"),
            st,
        )
        .on_click(move |_, _, cx| {
            let _ = save_reader.update(cx, |_, cx| {
                cx.emit(ReaderEvent::SavePicture { page, index })
            });
        }),
    ]
}

/// The key Copy picture marks as just copied.
fn picture_key(page: u32, index: usize) -> u64 {
    super::markdown::copy_key(&format!("page picture {page} {index}"))
}

impl Reader {
    /// The page menu's View picture: the picture at its own resolution in
    /// the lightbox, fitted.
    pub(crate) fn open_picture(
        &mut self,
        page: u32,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc else { return };
        let engine = self.engine.clone();
        self.close_link_preview(cx);
        cx.emit(ReaderEvent::CloseLookup);
        // Its keys (+ − 0 1 Esc) come to this tab.
        window.focus(&self.focus);
        cx.spawn(async move |this, cx| {
            let drawn = cx
                .background_spawn(async move {
                    let (png, w, h) = engine.page_picture(doc, page, index)?;
                    Some((picture_image(&png)?, w, h))
                })
                .await;
            let _ = this.update(cx, |r, cx| match drawn {
                Some((image, w, h)) => {
                    r.diagram_serial += 1;
                    r.diagram_box = Some(DiagBox {
                        src: String::new(),
                        title: crate::i18n::trf(
                            "Picture on page {page}",
                            &[("page", &(page + 1).to_string())],
                        ),
                        pan: Pan::default(),
                        serial: r.diagram_serial,
                        picture: Some(BoxPicture {
                            image,
                            w: w as f32,
                            h: h as f32,
                            page,
                            index,
                        }),
                    });
                    cx.notify();
                }
                None => cx.emit(ReaderEvent::Message(
                    crate::i18n::tr("Couldn't open the picture.").to_string(),
                )),
            });
        })
        .detach();
    }

    /// Copy picture: the picture at its own resolution, as PNG.
    pub(crate) fn copy_picture(&mut self, page: u32, index: usize, cx: &mut Context<Self>) {
        let Some(doc) = self.doc else { return };
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let png = cx
                .background_spawn(async move { engine.page_picture(doc, page, index) })
                .await;
            let _ = this.update(cx, |_, cx| match png {
                Some((bytes, ..)) => {
                    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
                    super::markdown::mark_copied(picture_key(page, index), cx);
                }
                None => cx.emit(ReaderEvent::Message(
                    crate::i18n::tr("Couldn't copy the picture.").to_string(),
                )),
            });
        })
        .detach();
    }
}

/// An image file as the clipboard takes it: PNG, JPEG and GIF as they are,
/// anything else the image crate reads as PNG.
fn image_for_clipboard(path: &std::path::Path) -> anyhow::Result<gpui::Image> {
    let bytes = std::fs::read(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let format = match ext.as_str() {
        "png" => Some(gpui::ImageFormat::Png),
        "jpg" | "jpeg" => Some(gpui::ImageFormat::Jpeg),
        "gif" => Some(gpui::ImageFormat::Gif),
        _ => None,
    };
    Ok(match format {
        Some(f) => gpui::Image::from_bytes(f, bytes),
        None => {
            let mut png = Vec::new();
            image::load_from_memory(&bytes)?
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
            gpui::Image::from_bytes(gpui::ImageFormat::Png, png)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_centres_and_never_passes_its_max() {
        let v = View::fit(1000.0, 300.0, 1200.0, 600.0, 2.0);
        assert!((v.zoom - (1200.0 - 48.0) / 1000.0).abs() < 1e-4);
        assert!((v.x - (1200.0 - 1000.0 * v.zoom) / 2.0).abs() < 1e-3);
        assert!((v.y - (600.0 - 300.0 * v.zoom) / 2.0).abs() < 1e-3);
        let small = View::fit(100.0, 50.0, 1200.0, 600.0, 2.0);
        assert_eq!(small.zoom, 2.0);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let v = View {
            zoom: 1.0,
            x: 10.0,
            y: 20.0,
        };
        let z = v.zoom_at(2.0, 110.0, 70.0);
        // The diagram point under (110, 70) was (100, 50); it still is.
        assert!(((110.0 - z.x) / z.zoom - 100.0).abs() < 1e-4);
        assert!(((70.0 - z.y) / z.zoom - 50.0).abs() < 1e-4);
        assert_eq!(v.zoom_at(1000.0, 0.0, 0.0).zoom, MAX_ZOOM);
        assert_eq!(v.zoom_at(0.0001, 0.0, 0.0).zoom, MIN_ZOOM);
    }

    #[test]
    fn a_dragged_diagram_stays_partly_in_view() {
        let v = View {
            zoom: 1.0,
            x: -5000.0,
            y: 5000.0,
        }
        .kept(400.0, 200.0, 800.0, 600.0);
        assert_eq!(v.x, KEEP - 400.0);
        assert_eq!(v.y, 600.0 - KEEP);
    }
}
