// SPDX-License-Identifier: AGPL-3.0-or-later

//! "Save diagram as…" for a Mermaid diagram (GitHub #41): one small dialog
//! with the format (PNG or SVG), the size of a PNG, its colours and its
//! background, then the system Save dialog. DESIGN.md § Mermaid diagrams.

use super::Workspace;
use super::tools_ui::{dialog_button, stem};
use crate::icons::icon;
use crate::reader::{Colours, Reader, diagram_png, diagram_svg, export_theme};
use crate::style::Style;
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, svg,
};

/// PNG sizes offered: pixels per diagram pixel.
const SIZES: [u32; 3] = [1, 2, 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiagramFormat {
    Png,
    Svg,
}

impl DiagramFormat {
    fn extension(self) -> &'static str {
        match self {
            DiagramFormat::Png => "png",
            DiagramFormat::Svg => "svg",
        }
    }
}

pub(super) struct SaveDiagramDialog {
    pub reader: Entity<Reader>,
    pub src: String,
    pub title: String,
    /// The diagram's natural size, for the PNG's pixel count.
    pub natural: Option<(f32, f32)>,
    pub format: DiagramFormat,
    pub size: u32,
    pub colours: Colours,
    pub transparent: bool,
    pub serial: u64,
}

const FORMATS: [DiagramFormat; 2] = [DiagramFormat::Png, DiagramFormat::Svg];

/// A file name from the diagram's heading: what Windows, macOS and Linux
/// all accept, not too long.
fn file_part(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    let mut out = words.join(" ");
    if out.chars().count() > 60 {
        out = out
            .chars()
            .take(60)
            .collect::<String>()
            .trim_end()
            .to_string();
    }
    out.trim_end_matches('.').to_string()
}

impl Workspace {
    pub(super) fn open_save_diagram(
        &mut self,
        reader: Entity<Reader>,
        src: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let natural = reader.read(cx).diagram_size(&src);
        self.menu = None;
        self.menu_closing = None;
        self.menu_serial += 1;
        self.tools.diagram = Some(SaveDiagramDialog {
            reader,
            src,
            title,
            natural,
            format: DiagramFormat::Png,
            size: 2,
            colours: Colours::Theme,
            transparent: false,
            serial: self.menu_serial,
        });
        window.focus(&self.tools.dialog_focus);
        cx.notify();
    }

    pub(super) fn close_save_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tools.diagram.is_none() {
            return;
        }
        self.exit_modal("save-diagram", window, cx, |ws, window, cx| {
            if ws.tools.diagram.take().is_some() {
                ws.refocus(window, cx);
                cx.notify();
            }
        });
    }

    fn save_diagram_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.tools.diagram.as_mut() else {
            return;
        };
        match e.keystroke.key.as_str() {
            "enter" => {
                self.confirm_save_diagram(window, cx);
                cx.stop_propagation();
                return;
            }
            "left" | "right" => {
                d.format = match d.format {
                    DiagramFormat::Png => DiagramFormat::Svg,
                    DiagramFormat::Svg => DiagramFormat::Png,
                };
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The image menu's Save image as…: a copy of the file, where the
    /// system Save dialog says.
    pub(crate) fn save_image_copy(&mut self, from: std::path::PathBuf, cx: &mut Context<Self>) {
        let dir = from.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let name = from
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(mut out))) = picked else {
                return;
            };
            if out.extension().is_none()
                && let Some(ext) = from.extension()
            {
                out.set_extension(ext);
            }
            let result = cx
                .background_spawn(async move {
                    if out == from {
                        return Ok(out);
                    }
                    std::fs::copy(&from, &out).map(|_| out).map_err(|e| {
                        crate::i18n::trf(
                            "Couldn't save the image: {error}",
                            &[("error", &e.to_string())],
                        )
                    })
                })
                .await;
            let _ = this.update(cx, |ws, cx| ws.report(result, crate::i18n::tr("Saved"), cx));
        })
        .detach();
    }

    /// Save picture as… (GitHub #81): a picture from a page, as PNG at its
    /// own resolution, next to the document by default.
    pub(crate) fn save_picture(
        &mut self,
        reader: Entity<Reader>,
        page: u32,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let r = reader.read(cx);
        let Some(doc) = r.doc_handle() else { return };
        let name = format!(
            "{} - page {} picture {}.png",
            stem(&r.path),
            page + 1,
            index + 1
        );
        let dir = r.path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let engine = self.engine.clone();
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
            let result = cx
                .background_spawn(async move {
                    let (png, ..) = engine
                        .page_picture(doc, page, index)
                        .ok_or_else(|| crate::i18n::tr("Couldn't read the picture.").to_string())?;
                    std::fs::write(&out, png).map(|_| out).map_err(|e| {
                        crate::i18n::trf(
                            "Couldn't save the picture: {error}",
                            &[("error", &e.to_string())],
                        )
                    })
                })
                .await;
            let _ = this.update(cx, |ws, cx| ws.report(result, crate::i18n::tr("Saved"), cx));
        })
        .detach();
    }

    fn confirm_save_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.tools.diagram.as_ref() else {
            return;
        };
        let (src, format, size, colours, transparent) =
            (d.src.clone(), d.format, d.size, d.colours, d.transparent);
        let path = d.reader.read(cx).path.clone();
        let part = file_part(&d.title);
        let name = if part.is_empty() {
            format!("{} - diagram.{}", stem(&path), format.extension())
        } else {
            format!("{} - {part}.{}", stem(&path), format.extension())
        };
        let dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let (theme, bg) = export_theme(Style::get(cx), colours);
        self.close_save_diagram(window, cx);
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            // The picker couldn't open (Linux without a desktop portal): say so.
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(mut out))) = picked else {
                return;
            };
            if out.extension().is_none() {
                out.set_extension(format.extension());
            }
            let result = cx
                .background_spawn(async move {
                    let bg = (!transparent).then_some(bg.as_str());
                    let bytes = match format {
                        DiagramFormat::Png => {
                            diagram_png(&src, &theme, size as f32, bg).map(|(bytes, ..)| bytes)
                        }
                        DiagramFormat::Svg => diagram_svg(&src, &theme, bg).map(String::into_bytes),
                    }
                    .map_err(|e| {
                        crate::i18n::trf(
                            "Couldn't save the diagram: {error}",
                            &[("error", &e.to_string())],
                        )
                    })?;
                    std::fs::write(&out, bytes).map_err(|e| {
                        crate::i18n::trf(
                            "Couldn't save the diagram: {error}",
                            &[("error", &e.to_string())],
                        )
                    })?;
                    Ok(out)
                })
                .await;
            let _ = this.update(cx, |ws, cx| ws.report(result, crate::i18n::tr("Saved"), cx));
        })
        .detach();
    }

    pub(super) fn save_diagram_view(
        &mut self,
        st: &Style,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let d = self.tools.diagram.as_ref()?;
        let (format, size, colours, transparent, serial) =
            (d.format, d.size, d.colours, d.transparent, d.serial);
        let file = d
            .reader
            .read(cx)
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let about = crate::i18n::trf(
            "The diagram under “{title}” in {file}.",
            &[("title", &d.title), ("file", &file)],
        );
        let note = match (format, d.natural) {
            (DiagramFormat::Png, Some((w, h))) => {
                let s = crate::reader::diagram_save_scale(w, h, size as f32);
                crate::i18n::trf(
                    "{w} × {h} pixels",
                    &[
                        ("w", &((w * s).ceil() as u32).to_string()),
                        ("h", &((h * s).ceil() as u32).to_string()),
                    ],
                )
            }
            (DiagramFormat::Png, None) => String::new(),
            (DiagramFormat::Svg, _) => {
                crate::i18n::tr("Text stays text; lines stay sharp at any size.").into()
            }
        };

        let label = |text: &'static str| {
            div()
                .w(px(86.0))
                .flex_none()
                .text_size(px(12.5))
                .text_color(st.c(|c| c.muted))
                .child(text)
        };

        let mut cards = div().flex_1().min_w_0().flex().gap(px(8.0));
        for (ix, f) in FORMATS.into_iter().enumerate() {
            let (name, glyph, sub) = match f {
                DiagramFormat::Png => ("PNG", "image", crate::i18n::tr("Opens anywhere")),
                DiagramFormat::Svg => ("SVG", "code", crate::i18n::tr("Sharp at any size")),
            };
            let on = f == format;
            cards = cards.child(
                crate::kbd::stop_fill(div().id(("diagram-format", ix)), st, st.c(|c| c.raised))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(10.0))
                    // The chosen card's 2 px ring takes 1 px of padding, so
                    // nothing inside moves when the choice changes.
                    .when(!on, |c| {
                        c.px(px(11.0))
                            .py(px(7.0))
                            .border_1()
                            .border_color(st.c(|c| c.line))
                            .cursor_pointer()
                            .hover(|c| c.bg(st.hover_bg()))
                    })
                    .when(on, |c| {
                        c.px(px(10.0))
                            .py(px(6.0))
                            .bg(st.c(|c| c.raised))
                            .shadow(st.elev())
                            .border_2()
                            .border_color(st.c(|c| c.accent))
                    })
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        if let Some(d) = ws.tools.diagram.as_mut() {
                            d.format = f;
                            cx.notify();
                        }
                    }))
                    .child(
                        svg()
                            .flex_none()
                            .path(icon(glyph))
                            .size(px(18.0))
                            .text_color(if on {
                                st.c(|c| c.accent)
                            } else {
                                st.c(|c| c.muted)
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(st.px(|m| m.ui_text))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(st.c(|c| c.text))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(st.c(|c| c.faint))
                                    .child(sub),
                            ),
                    ),
            );
        }

        // A segmented row of choices; `pick` sets the one at `ix`.
        let segmented = |id: &'static str,
                         options: &[&'static str],
                         chosen: usize,
                         pick: fn(&mut SaveDiagramDialog, usize),
                         cx: &mut Context<Self>| {
            let mut group = div()
                .p(px(2.0))
                .flex()
                .gap(px(2.0))
                .rounded(st.px(|m| m.control_radius))
                .bg(st.c(|c| c.hover))
                .shadow(st.well());
            for (ix, text) in options.iter().enumerate() {
                let on = ix == chosen;
                group = group.child(
                    crate::kbd::stop_fill(div().id((id, ix)), st, st.c(|c| c.hover))
                        .h(px(26.0))
                        .px(px(12.0))
                        .flex()
                        .items_center()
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
                            if let Some(d) = ws.tools.diagram.as_mut() {
                                pick(d, ix);
                                cx.notify();
                            }
                        }))
                        .child(*text),
                );
            }
            group
        };
        let row = |name: &'static str, control: gpui::Div| {
            div()
                .flex()
                .items_center()
                .child(label(name))
                .child(control)
        };

        let size_row = (format == DiagramFormat::Png).then(|| {
            let chosen = SIZES.iter().position(|s| *s == size).unwrap_or(1);
            row(
                crate::i18n::tr("Size"),
                segmented(
                    "diagram-size",
                    &["1×", "2×", "4×"],
                    chosen,
                    |d, ix| d.size = SIZES[ix],
                    cx,
                ),
            )
        });
        let colours_row = row(
            crate::i18n::tr("Colours"),
            segmented(
                "diagram-colours",
                &[crate::i18n::tr("This theme"), crate::i18n::tr("Light")],
                usize::from(colours == Colours::Light),
                |d, ix| {
                    d.colours = if ix == 0 {
                        Colours::Theme
                    } else {
                        Colours::Light
                    }
                },
                cx,
            ),
        );
        let background_row = row(
            crate::i18n::tr("Background"),
            segmented(
                "diagram-background",
                &[crate::i18n::tr("Filled"), crate::i18n::tr("Transparent")],
                usize::from(transparent),
                |d, ix| d.transparent = ix == 1,
                cx,
            ),
        );

        let panel = div()
            .id("save-diagram-dialog")
            .track_focus(&self.tools.dialog_focus)
            .on_key_down(cx.listener(Self::save_diagram_key))
            .relative()
            .w(px(460.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(22.0))
            .rounded(px(16.0))
            .bg(st.c(|c| c.raised))
            .shadow(st.modal())
            .border_1()
            .border_color(st.c(|c| c.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                            .child(crate::i18n::tr("Save diagram")),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(st.c(|c| c.muted))
                            .child(about),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(label(crate::i18n::tr("Format")))
                    .child(cards),
            )
            .children(size_row)
            .child(colours_row)
            .child(background_row)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(st.c(|c| c.faint))
                    .child(note),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        dialog_button(st, "save-diagram-cancel", crate::i18n::tr("Cancel"), false)
                            .on_click(
                                cx.listener(|ws, _, window, cx| ws.close_save_diagram(window, cx)),
                            ),
                    )
                    .child(
                        dialog_button(st, "save-diagram-ok", crate::i18n::tr("Save…"), true)
                            .on_click(
                                cx.listener(|ws, _, window, cx| {
                                    ws.confirm_save_diagram(window, cx)
                                }),
                            ),
                    ),
            );
        Some(self.modal_layer(
            "save-diagram",
            serial,
            panel.into_any_element(),
            st,
            Self::close_save_diagram,
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::file_part;

    #[test]
    fn file_names_come_from_the_heading() {
        assert_eq!(file_part("Flowchart"), "Flowchart");
        assert_eq!(file_part("A/B: what? <now>"), "A B what now");
        assert_eq!(file_part("Ends with a dot."), "Ends with a dot");
        assert_eq!(file_part(&"x".repeat(100)).len(), 60);
    }
}
