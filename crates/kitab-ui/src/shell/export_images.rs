// SPDX-License-Identifier: AGPL-3.0-or-later

//! Export as images: a PDF's pages as PNG or JPEG pictures, one a page, in
//! a folder you choose (File menu, the page menu, Ctrl+K, and Kitab's
//! right-click tools in the file manager). Made for scanned PDFs, where
//! each page *is* a picture: "Original" draws every page at the resolution
//! it was scanned at, so nothing is lost or blown up.
//!
//! The sheet: settings on the left (which pages, the format, the
//! resolution), the pages as a grid of thumbnails on the right. Click a page
//! to leave it in or out, Shift+click for a run, or type the pages
//! ("1-5, 8"). The page menu's "Save page as image…" skips the sheet.

use super::Workspace;
use super::tools_ui::{dialog_button, stem};
use crate::engine::{DocEngine, DocHandle};
use crate::reader::Reader;
use crate::style::Style;
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, Entity, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ObjectFit, ParentElement, PathPromptOptions,
    RenderImage, ScrollHandle, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    prelude::FluentBuilder, px, relative, svg,
};
use image::Frame;
use kitab_core::{RenderRequest, SizePt};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A tile's thumbnail box, in logical pixels.
const BOX_W: f32 = 96.0;
const BOX_H: f32 = 128.0;

/// The resolution a page that isn't a scan gets under "Original".
const PLAIN_DPI: u32 = 150;
/// The most pixels one picture may have (about 100 megapixels): a poster
/// page at 600 dpi would otherwise need gigabytes.
const MAX_PIXELS: f32 = 100_000_000.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImageKind {
    Png,
    Jpeg,
}

impl ImageKind {
    pub fn extension(self) -> &'static str {
        match self {
            ImageKind::Png => "png",
            ImageKind::Jpeg => "jpg",
        }
    }
}

/// How sharp the pictures are: as scanned, or a fixed resolution.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Resolution {
    Original,
    Dpi(u32),
}

/// JPEG qualities offered: (label, quality).
const QUALITIES: [(&str, u8); 3] = [("High", 92), ("Medium", 82), ("Small", 70)];

pub(super) struct ExportImagesSheet {
    reader: Entity<Reader>,
    doc: DocHandle,
    sizes: Vec<SizePt>,
    /// The page being read when the sheet opened (0-based).
    current: u32,
    /// The pages to export (0-based).
    picked: BTreeSet<u32>,
    /// The page Shift+click runs from.
    anchor: Option<u32>,
    /// The pages field's text, and whether it's being typed in.
    range: String,
    typing: bool,
    kind: ImageKind,
    quality: u8,
    resolution: Resolution,
    /// What the page being read was scanned at, once measured (`Some(None)`:
    /// it isn't a scan).
    scan_dpi: Option<Option<f32>>,
    thumbs: HashMap<u32, Arc<RenderImage>>,
    queue: VecDeque<u32>,
    drawing: bool,
    scale: f32,
    serial: u64,
    grid_scroll: ScrollHandle,
}

/// Pages as people write them: "1-3, 5, 9-" (1-based, a run open at the end
/// goes to the last page). `None` when any part isn't a page of the
/// document; the 0-based pages otherwise.
pub(crate) fn parse_pages(text: &str, count: u32) -> Option<BTreeSet<u32>> {
    let mut out = BTreeSet::new();
    for part in text.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let num = |s: &str| -> Option<u32> {
            let n: u32 = s.trim().parse().ok()?;
            (1..=count).contains(&n).then_some(n)
        };
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => {
                let a = if a.trim().is_empty() { 1 } else { num(a)? };
                let b = if b.trim().is_empty() { count } else { num(b)? };
                (a.min(b), a.max(b))
            }
            None => {
                let n = num(part)?;
                (n, n)
            }
        };
        out.extend(a - 1..b);
    }
    Some(out)
}

/// The pages as [`parse_pages`] reads them back: runs joined ("1-3, 5").
pub(crate) fn format_pages(pages: &BTreeSet<u32>) -> String {
    let mut parts = Vec::new();
    let mut it = pages.iter().copied().peekable();
    while let Some(start) = it.next() {
        let mut end = start;
        while it.peek() == Some(&(end + 1)) {
            end += 1;
            it.next();
        }
        parts.push(if start == end {
            format!("{}", start + 1)
        } else {
            format!("{}-{}", start + 1, end + 1)
        });
    }
    parts.join(", ")
}

/// A picture's file name: "Report - page 007.png", the number padded so the
/// files sort in page order.
pub(crate) fn picture_name(stem: &str, page: u32, count: u32, kind: ImageKind) -> String {
    let width = count.to_string().len().max(3);
    format!("{stem} - page {:0width$}.{}", page + 1, kind.extension())
}

/// `base`, or "base (2)", "base (3)"… whichever doesn't exist yet.
fn free_folder(base: PathBuf) -> PathBuf {
    if !base.exists() {
        return base;
    }
    let name = base
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let parent = base.parent().map(Path::to_path_buf).unwrap_or_default();
    (2..)
        .map(|i| parent.join(format!("{name} ({i})")))
        .find(|p| !p.exists())
        .unwrap_or(base)
}

/// Draw page `page` (`size` in points) at `resolution` and encode it.
/// Runs off the UI thread.
pub fn page_picture(
    engine: &dyn DocEngine,
    doc: DocHandle,
    page: u32,
    size: SizePt,
    resolution: Resolution,
    kind: ImageKind,
    quality: u8,
) -> Result<Vec<u8>, String> {
    let dpi = match resolution {
        Resolution::Dpi(d) => d as f32,
        Resolution::Original => engine.page_scan_dpi(doc, page).unwrap_or(PLAIN_DPI as f32),
    }
    .clamp(36.0, 600.0);
    let mut scale = dpi / 72.0;
    let pixels = size.w.max(1.0) * size.h.max(1.0) * scale * scale;
    if pixels > MAX_PIXELS {
        scale *= (MAX_PIXELS / pixels).sqrt();
    }
    let req = RenderRequest {
        page,
        scale,
        rotation: 0,
        tile: None,
        // Never stale: the reader's own generations don't concern it.
        generation: u64::MAX,
    };
    let bmp = engine.render(doc, req)?.ok_or_else(|| {
        crate::i18n::trf(
            "page {n} could not be drawn",
            &[("n", &(page + 1).to_string())],
        )
    })?;
    let encoded = match kind {
        ImageKind::Png => crate::reader::png_rgb_from_bgra(bmp.width, bmp.height, &bmp.bgra),
        ImageKind::Jpeg => crate::reader::jpeg_from_bgra(bmp.width, bmp.height, &bmp.bgra, quality),
    };
    encoded.ok_or_else(|| {
        crate::i18n::trf(
            "page {n} could not be encoded",
            &[("n", &(page + 1).to_string())],
        )
    })
}

/// The thumbnail's size in the tile's box, in logical pixels.
fn fit(size: SizePt) -> (f32, f32) {
    let (w, h) = (size.w.max(1.0), size.h.max(1.0));
    let k = (BOX_W / w).min(BOX_H / h);
    (w * k, h * k)
}

impl Workspace {
    /// Export as images for `reader`, a PDF that is open.
    pub(super) fn open_export_images(
        &mut self,
        reader: Entity<Reader>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !reader.read(cx).is_pdf() {
            self.toast(
                crate::i18n::tr("Export as images works on PDFs."),
                true,
                None,
                cx,
            );
            return;
        }
        let (doc, sizes) = match reader.read(cx).print_source() {
            Ok(s) => s,
            Err(why) => {
                self.toast(why, true, None, cx);
                return;
            }
        };
        if let Some(ix) = self.tabs.iter().position(|t| *t == reader)
            && self.active != Some(ix)
        {
            self.activate(ix, window, cx);
        }
        self.menu = None;
        self.menu_closing = None;
        self.page_tools = None;
        self.menu_serial += 1;
        let count = sizes.len() as u32;
        let current = (reader.read(cx).current_page() as u32).min(count.saturating_sub(1));
        let picked: BTreeSet<u32> = (0..count).collect();
        let serial = self.menu_serial;
        self.export_images = Some(ExportImagesSheet {
            reader,
            doc,
            sizes,
            current,
            range: format_pages(&picked),
            picked,
            anchor: None,
            typing: false,
            kind: ImageKind::Png,
            quality: QUALITIES[0].1,
            resolution: Resolution::Original,
            scan_dpi: None,
            thumbs: HashMap::new(),
            // The page being read first, so the place you are shows soonest.
            queue: (current..count).chain(0..current).collect(),
            drawing: false,
            scale: window.scale_factor(),
            serial,
            grid_scroll: ScrollHandle::new(),
        });
        window.focus(&self.tools.dialog_focus);
        // Is the page being read a scan, and at what resolution?
        let engine: Arc<dyn DocEngine> = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let dpi = cx
                .background_spawn(async move { engine.page_scan_dpi(doc, current) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(s) = ws.export_images.as_mut().filter(|s| s.serial == serial) {
                    s.scan_dpi = Some(dpi);
                    cx.notify();
                }
            });
        })
        .detach();
        self.export_images_draw(cx);
        cx.notify();
    }

    pub(super) fn close_export_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_images.is_none() {
            return;
        }
        self.exit_modal("export-images", window, cx, |ws, window, cx| {
            if let Some(s) = ws.export_images.take() {
                // The thumbnails' GPU copies go with the next frame.
                ws.home.evicted.extend(s.thumbs.into_values());
                ws.refocus(window, cx);
                cx.notify();
            }
        });
    }

    /// Draw the next thumbnail in the queue off the UI thread, then the one
    /// after, until none is left (or the sheet closes).
    fn export_images_draw(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.export_images.as_mut() else {
            return;
        };
        if s.drawing {
            return;
        }
        let Some(page) = s.queue.pop_front() else {
            return;
        };
        s.drawing = true;
        let size = s.sizes[page as usize];
        let (w, _) = fit(size);
        let req = RenderRequest {
            page,
            scale: w * s.scale / size.w.max(1.0),
            rotation: 0,
            tile: None,
            generation: u64::MAX,
        };
        let (doc, serial) = (s.doc, s.serial);
        let engine: Arc<dyn DocEngine> = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_spawn(async move {
                    let bitmap = engine.render(doc, req).ok()??;
                    // The engine draws BGRA, which GPUI takes as it is.
                    let buffer =
                        image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.bgra)?;
                    Some(Arc::new(RenderImage::new([Frame::new(buffer)])))
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                let Some(s) = ws.export_images.as_mut().filter(|s| s.serial == serial) else {
                    return;
                };
                s.drawing = false;
                if let Some(image) = image {
                    s.thumbs.insert(page, image);
                }
                cx.notify();
                ws.export_images_draw(cx);
            });
        })
        .detach();
    }

    /// The pages changed by clicking or a choice: the field follows.
    fn export_images_set(&mut self, picked: BTreeSet<u32>, cx: &mut Context<Self>) {
        if let Some(s) = self.export_images.as_mut() {
            s.range = format_pages(&picked);
            s.picked = picked;
            s.typing = false;
            cx.notify();
        }
    }

    fn export_images_click(&mut self, page: u32, e: &ClickEvent, cx: &mut Context<Self>) {
        let Some(s) = self.export_images.as_mut() else {
            return;
        };
        let mut picked = s.picked.clone();
        if e.modifiers().shift
            && let Some(a) = s.anchor
        {
            // The run takes the state of the page it runs from.
            let on = picked.contains(&a);
            for p in a.min(page)..=a.max(page) {
                if on {
                    picked.insert(p);
                } else {
                    picked.remove(&p);
                }
            }
        } else if !picked.remove(&page) {
            picked.insert(page);
        }
        s.anchor = Some(page);
        self.export_images_set(picked, cx);
    }

    fn export_images_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.export_images.as_mut() else {
            return;
        };
        let k = &e.keystroke;
        let count = s.sizes.len() as u32;
        match k.key.as_str() {
            "enter" => {
                self.run_export_images(window, cx);
                cx.stop_propagation();
                return;
            }
            "escape" if s.typing => s.typing = false,
            "escape" => {
                self.close_export_images(window, cx);
                cx.stop_propagation();
                return;
            }
            "backspace" if s.typing => {
                s.range.pop();
            }
            "a" if k.modifiers.secondary() && !s.typing => {
                s.picked = (0..count).collect();
                s.range = format_pages(&s.picked);
            }
            _ => {
                let Some(ch) = k.key_char.as_ref().filter(|_| s.typing) else {
                    return;
                };
                let ok = ch
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, ',' | '-' | ' ' | ';'));
                if !ok || k.modifiers.control || k.modifiers.alt || s.range.len() > 200 {
                    return;
                }
                s.range.push_str(ch);
            }
        }
        if s.typing
            && let Some(p) = parse_pages(&s.range, count)
        {
            s.picked = p;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Why the sheet can't export yet, if it can't.
    fn export_images_blocked(s: &ExportImagesSheet) -> Option<String> {
        let count = s.sizes.len() as u32;
        if parse_pages(&s.range, count).is_none() {
            return Some(crate::i18n::trf(
                "Type pages from 1 to {count}, like 1-5, 8.",
                &[("count", &count.to_string())],
            ));
        }
        s.picked
            .is_empty()
            .then(|| crate::i18n::tr("Pick at least one page.").to_string())
    }

    fn run_export_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.export_images.as_ref() else {
            return;
        };
        if Self::export_images_blocked(s).is_some() {
            return;
        }
        let Some(mut s) = self.export_images.take() else {
            return;
        };
        self.home
            .evicted
            .extend(s.thumbs.drain().map(|(_, image)| image));
        self.refocus(window, cx);
        cx.notify();
        let name = stem(&s.reader.read(cx).path);
        let pages: Vec<(u32, SizePt)> =
            s.picked.iter().map(|&p| (p, s.sizes[p as usize])).collect();
        let count = s.sizes.len() as u32;
        let (doc, kind, quality, resolution) = (s.doc, s.kind, s.quality, s.resolution);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::i18n::tr("Save the pictures here").into()),
        });
        let engine: Arc<dyn DocEngine> = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            // The picker couldn't open (Linux without a desktop portal): say so.
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(mut picked))) = picked else {
                return;
            };
            let Some(folder) = picked.pop() else { return };
            let out = free_folder(folder.join(format!("{name} pages")));
            if let Err(e) = std::fs::create_dir_all(&out) {
                let _ = this.update(cx, |ws, cx| {
                    ws.report(
                        Err(crate::i18n::trf(
                            "Could not make the folder: {error}",
                            &[("error", &e.to_string())],
                        )),
                        "",
                        cx,
                    )
                });
                return;
            }
            let total = pages.len();
            for (done, (page, size)) in pages.into_iter().enumerate() {
                if total > 1 {
                    // One toast with a bar, like printing; the result replaces it.
                    let _ = this.update(cx, |ws, cx| {
                        ws.progress_toast(
                            "image",
                            crate::i18n::trf(
                                "Exporting page {done} of {total}…",
                                &[
                                    ("done", &(done + 1).to_string()),
                                    ("total", &total.to_string()),
                                ],
                            ),
                            done,
                            total,
                            cx,
                        )
                    });
                }
                let engine = engine.clone();
                let path = out.join(picture_name(&name, page, count, kind));
                let result = cx
                    .background_spawn(async move {
                        let bytes =
                            page_picture(&*engine, doc, page, size, resolution, kind, quality)?;
                        std::fs::write(&path, bytes).map_err(|e| {
                            crate::i18n::trf(
                                "Could not save: {error}",
                                &[("error", &e.to_string())],
                            )
                        })
                    })
                    .await;
                if let Err(e) = result {
                    let _ = this.update(cx, |ws, cx| ws.report(Err(e), "", cx));
                    return;
                }
            }
            let what = if total == 1 {
                crate::i18n::tr("Saved 1 picture to").to_string()
            } else {
                crate::i18n::trf("Saved {n} pictures to", &[("n", &total.to_string())])
            };
            let _ = this.update(cx, |ws, cx| ws.report(Ok(out), &what, cx));
        })
        .detach();
    }

    /// The page menu's "Save page as image…": straight to the Save dialog,
    /// PNG, at the resolution it was scanned at (150 dpi if it isn't a scan).
    pub(super) fn save_page_image(
        &mut self,
        reader: Entity<Reader>,
        page: usize,
        cx: &mut Context<Self>,
    ) {
        let r = reader.read(cx);
        let Some(doc) = r.doc_handle() else {
            return;
        };
        let size = r.page_size_pt(page);
        let count = r.page_count() as u32;
        let name = picture_name(&stem(&r.path), page as u32, count, ImageKind::Png);
        let dir = r.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let engine: Arc<dyn DocEngine> = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(mut out))) = picked else {
                return;
            };
            if out.extension().is_none() {
                out.set_extension("png");
            }
            let kind = if out
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
            {
                ImageKind::Jpeg
            } else {
                ImageKind::Png
            };
            let result = cx
                .background_spawn(async move {
                    let bytes = page_picture(
                        &*engine,
                        doc,
                        page as u32,
                        size,
                        Resolution::Original,
                        kind,
                        QUALITIES[0].1,
                    )?;
                    std::fs::write(&out, bytes).map_err(|e| {
                        crate::i18n::trf("Could not save: {error}", &[("error", &e.to_string())])
                    })?;
                    Ok(out)
                })
                .await;
            let _ = this.update(cx, |ws, cx| ws.report(result, crate::i18n::tr("Saved"), cx));
        })
        .detach();
    }

    pub(super) fn export_images_view(
        &mut self,
        st: &Style,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = self.export_images.as_ref()?;
        let serial = s.serial;
        let title = s.reader.read(cx).title().to_string();
        let count = s.sizes.len() as u32;
        let picked_n = s.picked.len();
        let blocked = Self::export_images_blocked(s);
        let focused = self.tools.dialog_focus.is_focused(window);
        let all = picked_n as u32 == count;
        let this_only = picked_n == 1 && s.picked.contains(&s.current);

        // A choice: a dot, its name, and a short hint on the right.
        let choice = |id: (&'static str, usize), label: String, hint: String, on: bool| {
            div()
                .id(id)
                .h(px(30.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(st.px(|m| m.control_radius))
                .border_1()
                .text_size(px(12.5))
                .when(on, |b| {
                    b.bg(st.c(|c| c.hover))
                        .border_color(st.c(|c| c.accent))
                        .text_color(st.c(|c| c.text))
                })
                .when(!on, |b| {
                    b.border_color(gpui::transparent_black())
                        .text_color(st.c(|c| c.muted))
                        .cursor_pointer()
                        .hover(|b| b.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                })
                .child(
                    div()
                        .flex_none()
                        .mr(px(9.0))
                        .size(px(12.0))
                        .rounded_full()
                        .when(on, |d| d.border_4().border_color(st.c(|c| c.accent)))
                        .when(!on, |d| d.border_1().border_color(st.c(|c| c.ring))),
                )
                .child(label)
                .child(
                    div()
                        .ml_auto()
                        .text_size(px(11.5))
                        .text_color(st.c(|c| c.faint))
                        .child(hint),
                )
        };
        let heading = |text: &'static str| {
            div()
                .mb(px(4.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(st.c(|c| c.faint))
                .child(text)
        };

        let current = s.current;
        let pages_group = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(heading(crate::i18n::tr("Pages")))
            .child(
                choice(
                    ("xi-scope", 0),
                    crate::i18n::tr("All pages").into(),
                    String::new(),
                    all,
                )
                .on_click(
                    cx.listener(move |ws, _, _, cx| ws.export_images_set((0..count).collect(), cx)),
                ),
            )
            .child(
                choice(
                    ("xi-scope", 1),
                    crate::i18n::trf("This page ({n})", &[("n", &(current + 1).to_string())]),
                    String::new(),
                    this_only && !all,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.export_images_set(BTreeSet::from([current]), cx)
                })),
            )
            .child(
                choice(
                    ("xi-scope", 2),
                    crate::i18n::tr("Pick pages").into(),
                    String::new(),
                    !all && !this_only,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    if let Some(s) = ws.export_images.as_mut() {
                        s.typing = true;
                        cx.notify();
                    }
                })),
            )
            .child({
                let bad = parse_pages(&s.range, count).is_none();
                div()
                    .id("xi-range")
                    .mt(px(4.0))
                    .h(st.px(|m| m.control_height))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(st.px(|m| m.control_radius))
                    .bg(st.c(|c| c.hover))
                    .shadow(st.well())
                    .border_1()
                    .border_color(if bad {
                        st.c(|c| c.bad)
                    } else if s.typing && focused {
                        st.c(|c| c.accent)
                    } else {
                        st.c(|c| c.line)
                    })
                    .cursor_text()
                    .text_size(st.px(|m| m.ui_text))
                    .text_color(st.c(|c| c.text))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        if let Some(s) = ws.export_images.as_mut() {
                            s.typing = true;
                            window.focus(&ws.tools.dialog_focus);
                            cx.notify();
                        }
                    }))
                    .child(s.range.clone())
                    .when(s.typing && focused, |f| {
                        f.child(
                            div()
                                .ml(px(1.0))
                                .w(px(1.0))
                                .h(px(15.0))
                                .bg(st.c(|c| c.accent)),
                        )
                    })
            });

        let kinds = [
            (ImageKind::Png, "PNG", crate::i18n::tr("Exact, larger")),
            (ImageKind::Jpeg, "JPEG", crate::i18n::tr("Smaller files")),
        ];
        let mut format_group = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(heading(crate::i18n::tr("Format")));
        for (ix, (kind, label, hint)) in kinds.into_iter().enumerate() {
            format_group = format_group.child(
                choice(("xi-kind", ix), label.into(), hint.into(), s.kind == kind).on_click(
                    cx.listener(move |ws, _, _, cx| {
                        if let Some(s) = ws.export_images.as_mut() {
                            s.kind = kind;
                            cx.notify();
                        }
                    }),
                ),
            );
        }
        if s.kind == ImageKind::Jpeg {
            let mut group = div()
                .p(px(2.0))
                .flex()
                .gap(px(2.0))
                .rounded(st.px(|m| m.control_radius))
                .bg(st.c(|c| c.hover))
                .shadow(st.well());
            let qualities = [
                (crate::i18n::tr("High"), QUALITIES[0].1),
                (crate::i18n::tr("Medium"), QUALITIES[1].1),
                (crate::i18n::tr("Small"), QUALITIES[2].1),
            ];
            for (ix, (label, q)) in qualities.into_iter().enumerate() {
                let on = s.quality == q;
                group = group.child(
                    div()
                        .id(("xi-quality", ix))
                        .flex_1()
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .text_size(px(12.0))
                        .text_color(if on {
                            st.c(|c| c.text)
                        } else {
                            st.c(|c| c.muted)
                        })
                        .when(on, |e| e.bg(st.c(|c| c.raised)).shadow(st.elev()))
                        .when(!on, |e| {
                            e.cursor_pointer().hover(|e| e.text_color(st.c(|c| c.text)))
                        })
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            if let Some(s) = ws.export_images.as_mut() {
                                s.quality = q;
                                cx.notify();
                            }
                        }))
                        .child(label),
                );
            }
            format_group = format_group.child(
                div()
                    .mt(px(4.0))
                    .pl(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(st.c(|c| c.faint))
                            .child(crate::i18n::tr("Quality")),
                    )
                    .child(div().flex_1().child(group)),
            );
        }

        let original_hint = match s.scan_dpi {
            None => String::new(),
            Some(Some(d)) => crate::i18n::trf("As scanned, {dpi} dpi", &[("dpi", &d.to_string())]),
            Some(None) => {
                crate::i18n::trf("Not a scan: {dpi} dpi", &[("dpi", &PLAIN_DPI.to_string())])
            }
        };
        let resolutions = [
            (
                Resolution::Original,
                crate::i18n::tr("Original").to_string(),
                original_hint,
            ),
            (
                Resolution::Dpi(300),
                "300 dpi".into(),
                crate::i18n::tr("Print").into(),
            ),
            (
                Resolution::Dpi(150),
                "150 dpi".into(),
                crate::i18n::tr("Screen").into(),
            ),
            (
                Resolution::Dpi(96),
                "96 dpi".into(),
                crate::i18n::tr("Small").into(),
            ),
        ];
        let mut res_group = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(heading(crate::i18n::tr("Resolution")));
        for (ix, (res, label, hint)) in resolutions.into_iter().enumerate() {
            res_group = res_group.child(
                choice(("xi-res", ix), label, hint, s.resolution == res).on_click(cx.listener(
                    move |ws, _, _, cx| {
                        if let Some(s) = ws.export_images.as_mut() {
                            s.resolution = res;
                            cx.notify();
                        }
                    },
                )),
            );
        }

        let settings = div()
            .w(px(260.0))
            .flex_none()
            .p(px(22.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .border_r_1()
            .border_color(st.c(|c| c.line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(st.c(|c| c.text))
                            .child(crate::i18n::tr("Export as images")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(st.c(|c| c.muted))
                            .child(if count == 1 {
                                crate::i18n::trf("{title} · 1 page", &[("title", &title)])
                            } else {
                                crate::i18n::trf(
                                    "{title} · {count} pages",
                                    &[("title", &title), ("count", &count.to_string())],
                                )
                            }),
                    ),
            )
            .child(pages_group)
            .child(format_group)
            .child(res_group);

        let mut grid = div().flex().flex_wrap().gap(px(12.0)).p(px(12.0));
        for page in 0..count {
            grid = grid.child(self.export_images_tile(page, st, cx));
        }
        let pages_pane = div()
            .flex_1()
            .min_w_0()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .text_color(st.c(|c| c.faint))
                    .child(crate::i18n::tr(
                        "Click a page to leave it in or out. Shift+click for a run.",
                    ))
                    .child(div().ml_auto().child(crate::i18n::trf(
                        "{picked} of {count} pages",
                        &[
                            ("picked", &picked_n.to_string()),
                            ("count", &count.to_string()),
                        ],
                    ))),
            )
            .child(
                div()
                    .id("xi-grid")
                    .track_scroll(&s.grid_scroll)
                    .h(px(
                        (f32::from(window.viewport_size().height) - 260.0).clamp(220.0, 520.0)
                    ))
                    .overflow_y_scroll()
                    .rounded(px(12.0))
                    .bg(st.c(|c| c.hover))
                    .shadow(st.well())
                    .child(grid),
            );

        let go = match picked_n {
            0 => crate::i18n::tr("Export…").to_string(),
            1 => crate::i18n::tr("Export 1 page…").to_string(),
            n => crate::i18n::trf("Export {n} pages…", &[("n", &n.to_string())]),
        };
        let footer = div()
            .px(px(22.0))
            .py(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .border_t_1()
            .border_color(st.c(|c| c.line))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(if blocked.is_some() && picked_n > 0 {
                        st.c(|c| c.bad)
                    } else {
                        st.c(|c| c.faint)
                    })
                    .child(blocked.clone().unwrap_or_else(|| {
                        crate::i18n::tr(
                            "You choose the folder next. The pictures go in a new folder there.",
                        )
                        .into()
                    })),
            )
            .child(div().flex_1())
            .child(
                dialog_button(st, "xi-cancel", crate::i18n::tr("Cancel"), false)
                    .on_click(cx.listener(|ws, _, window, cx| ws.close_export_images(window, cx))),
            )
            .child(
                dialog_button(st, "xi-export", go, true)
                    .when(blocked.is_some(), |b| b.opacity(0.45))
                    .on_click(cx.listener(|ws, _, window, cx| ws.run_export_images(window, cx))),
            );

        let panel = div()
            .id("export-images")
            .track_focus(&self.tools.dialog_focus)
            .on_key_down(cx.listener(Self::export_images_key))
            .w(px(900.0))
            .max_w(relative(0.96))
            .flex()
            .flex_col()
            .rounded(px(16.0))
            .bg(st.c(|c| c.raised))
            .shadow(st.modal())
            .border_1()
            .border_color(st.c(|c| c.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex().min_h_0().child(settings).child(pages_pane))
            .child(footer);
        Some(self.modal_layer(
            "export-images",
            serial,
            panel.into_any_element(),
            st,
            Self::close_export_images,
            cx,
        ))
    }

    fn export_images_tile(&self, page: u32, st: &Style, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = self.export_images.as_ref() else {
            return div().into_any_element();
        };
        let on = s.picked.contains(&page);
        let accent = st.c(|c| c.accent);
        let (w, h) = fit(s.sizes[page as usize]);
        let thumb = div()
            .w(px(w))
            .h(px(h))
            .rounded(px(2.0))
            .overflow_hidden()
            .bg(gpui::white())
            .shadow(st.elev())
            .when(!on, |d| d.opacity(0.35))
            .children(
                s.thumbs
                    .get(&page)
                    .cloned()
                    .map(|i| img(i).size_full().object_fit(ObjectFit::Contain)),
            );
        let check = div()
            .absolute()
            .top(px(4.0))
            .left(px(4.0))
            .size(px(20.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .when(on, |d| d.bg(accent))
            .when(!on, |d| {
                d.bg(st.c(|c| c.raised))
                    .border_1()
                    .border_color(st.c(|c| c.ring))
            })
            .when(on, |d| {
                d.child(
                    svg()
                        .path(crate::icons::icon("check"))
                        .size(px(13.0))
                        .text_color(st.c(|c| c.raised)),
                )
            });
        div()
            .id(("xi-tile", page as usize))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.0))
            .cursor_pointer()
            .on_click(
                cx.listener(move |ws, e: &ClickEvent, _, cx| ws.export_images_click(page, e, cx)),
            )
            .child(
                div()
                    .relative()
                    .w(px(BOX_W + 12.0))
                    .h(px(BOX_H + 12.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .border_2()
                    .border_color(if on {
                        accent
                    } else {
                        gpui::transparent_black()
                    })
                    .when(on, |d| d.bg(st.c(|c| c.raised)))
                    .child(thumb)
                    .child(check),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(if on {
                        st.c(|c| c.text)
                    } else {
                        st.c(|c| c.faint)
                    })
                    .child(format!("{}", page + 1)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{ImageKind, format_pages, free_folder, parse_pages, picture_name};
    use std::collections::BTreeSet;

    #[test]
    fn pages_read_as_people_write_them() {
        let set = |v: &[u32]| v.iter().copied().collect::<BTreeSet<u32>>();
        assert_eq!(parse_pages("1-3, 5", 10), Some(set(&[0, 1, 2, 4])));
        assert_eq!(parse_pages("8-", 10), Some(set(&[7, 8, 9])));
        assert_eq!(parse_pages("-2", 10), Some(set(&[0, 1])));
        assert_eq!(parse_pages("4-2", 10), Some(set(&[1, 2, 3])));
        assert_eq!(parse_pages("", 10), Some(set(&[])));
        assert_eq!(parse_pages("11", 10), None);
        assert_eq!(parse_pages("0", 10), None);
        assert_eq!(parse_pages("a", 10), None);
        // And written back the same way.
        assert_eq!(format_pages(&set(&[0, 1, 2, 4, 7, 8])), "1-3, 5, 8-9");
        assert_eq!(format_pages(&set(&[])), "");
    }

    #[test]
    fn pictures_sort_in_page_order() {
        assert_eq!(
            picture_name("Scan", 6, 40, ImageKind::Png),
            "Scan - page 007.png"
        );
        assert_eq!(
            picture_name("Scan", 0, 1200, ImageKind::Jpeg),
            "Scan - page 0001.jpg"
        );
    }

    #[test]
    fn a_second_export_gets_its_own_folder() {
        let root = std::env::temp_dir().join(format!("kitab-free-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = root.join("Scan pages");
        assert_eq!(free_folder(base.clone()), base);
        std::fs::create_dir(&base).unwrap();
        assert_eq!(free_folder(base.clone()), root.join("Scan pages (2)"));
        std::fs::create_dir(root.join("Scan pages (2)")).unwrap();
        assert_eq!(free_folder(base), root.join("Scan pages (3)"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
