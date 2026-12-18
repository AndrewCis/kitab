// SPDX-License-Identifier: AGPL-3.0-or-later

//! Custom zoom (Ctrl+Shift+Y, View › Custom zoom…, the palette): type the
//! zoom as a percentage, or pick a common one, as SumatraPDF's Zoom dialog
//! does (GitHub #47). It sets `ZoomMode::Custom`, the same zoom Ctrl+= and
//! Ctrl+- step through, so the tab keeps it.

use super::Workspace;
use super::tools_ui::dialog_button;
use crate::reader::Reader;
use crate::settings_view::{Click, segmented};
use crate::style::Style;
use crate::text_field::{FieldEvent, TextField};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Window, div, prelude::FluentBuilder, px,
};
use kitab_core::ZoomMode;

/// The zoom the dialog takes, in percent: the range Ctrl+= and Ctrl+- cover.
pub(crate) const MIN_PERCENT: f32 = 10.0;
pub(crate) const MAX_PERCENT: f32 = 640.0;
/// The ones a click picks.
const PRESETS: [u32; 7] = [50, 75, 100, 125, 150, 200, 400];

pub(super) struct ZoomSheet {
    reader: Entity<Reader>,
    field: Entity<TextField>,
    /// Go to line in a text file's editor (Ctrl+G there), with its number
    /// of lines, instead of a zoom.
    lines: Option<usize>,
    serial: u64,
    _sub: Subscription,
}

/// The typed zoom as a factor (1.0 = 100 %), or why not (an empty reason:
/// nothing typed yet). "150", "150 %" and "150,5" all read.
pub(crate) fn parse_percent(text: &str) -> Result<f32, String> {
    let t = text.trim().trim_end_matches('%').trim().replace(',', ".");
    if t.is_empty() {
        return Err(String::new());
    }
    let range = || {
        crate::i18n::trf(
            "A zoom from {min} % to {max} %.",
            &[
                ("min", &format!("{MIN_PERCENT:.0}")),
                ("max", &format!("{MAX_PERCENT:.0}")),
            ],
        )
    };
    let Ok(p) = t.parse::<f32>() else {
        return Err(range());
    };
    if !p.is_finite() || !(MIN_PERCENT..=MAX_PERCENT).contains(&p) {
        return Err(range());
    }
    Ok(p / 100.0)
}

/// The typed line (from 1), or why not (empty: nothing typed yet).
pub(crate) fn parse_line(text: &str, lines: usize) -> Result<usize, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(String::new());
    }
    match t.parse::<usize>() {
        Ok(n) if (1..=lines).contains(&n) => Ok(n),
        _ => Err(crate::i18n::trf(
            "A line from 1 to {lines}.",
            &[("lines", &lines.to_string())],
        )),
    }
}

impl Workspace {
    /// Go to line (Ctrl+G in the editor, its right-click menu): the dialog
    /// for the active tab, with the caret's line typed in.
    pub(super) fn open_go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reader) = self.active_reader().cloned() else {
            return;
        };
        let Some((lines, now)) = reader.read(cx).editor_lines() else {
            return;
        };
        self.open_sheet(
            reader,
            now.to_string(),
            crate::i18n::tr("Line number"),
            Some(lines),
            window,
            cx,
        );
    }

    /// Open the dialog for the active tab, with its zoom now typed in.
    pub(super) fn open_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reader) = self.active_reader().cloned() else {
            return;
        };
        let r = reader.read(cx);
        if r.status != crate::reader::Status::Open {
            return;
        }
        // A book or a text file zooms its text size, not the page.
        if r.is_book() || r.is_code() {
            self.toast(
                crate::shortcuts::for_os(crate::i18n::tr(
                    "Zoom changes the text size here: use Ctrl+= and Ctrl+-.",
                )),
                false,
                None,
                cx,
            );
            return;
        }
        let now = r.zoom_percent().to_string();
        self.open_sheet(reader, now, crate::i18n::tr("Zoom in %"), None, window, cx);
    }

    fn open_sheet(
        &mut self,
        reader: Entity<Reader>,
        now: String,
        hint: &str,
        lines: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.menu_closing = None;
        let field = cx.new(|cx| {
            let mut f = TextField::new(&now, false, hint, cx);
            f.select_all(cx);
            f
        });
        let sub = cx.subscribe_in(
            &field,
            window,
            |ws, _, e: &FieldEvent, window, cx| match e {
                FieldEvent::Submit => ws.apply_zoom(window, cx),
                FieldEvent::Cancel => ws.close_zoom(window, cx),
                FieldEvent::Changed => cx.notify(),
            },
        );
        field.read(cx).focus(window);
        self.zoom_serial += 1;
        self.zoom_sheet = Some(ZoomSheet {
            reader,
            field,
            lines,
            serial: self.zoom_serial,
            _sub: sub,
        });
        cx.notify();
    }

    pub(super) fn close_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.zoom_sheet.is_none() {
            return;
        }
        self.exit_modal("zoom", window, cx, |ws, window, cx| {
            if ws.zoom_sheet.take().is_some() {
                ws.refocus(window, cx);
                cx.notify();
            }
        });
    }

    /// Zoom the tab to `factor` and close the dialog.
    fn zoom_to(&mut self, factor: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.zoom_sheet.as_ref() else {
            return;
        };
        let reader = sheet.reader.clone();
        reader.update(cx, |r, cx| r.set_zoom_mode(ZoomMode::Custom(factor), cx));
        self.close_zoom(window, cx);
    }

    /// Enter or OK: the typed zoom, if it is one.
    fn apply_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.zoom_sheet.as_ref() else {
            return;
        };
        if let Some(lines) = sheet.lines {
            if let Ok(line) = parse_line(&sheet.field.read(cx).text(), lines) {
                let reader = sheet.reader.clone();
                self.close_zoom(window, cx);
                reader.update(cx, |r, cx| r.editor_go_to_line(line, window, cx));
            }
            return;
        }
        if let Ok(factor) = parse_percent(&sheet.field.read(cx).text()) {
            self.zoom_to(factor, window, cx);
        }
    }

    pub(super) fn zoom_view(&mut self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.zoom_sheet.as_ref()?;
        let text = s.field.read(cx).text();
        let lines = s.lines;
        let typed = match lines {
            Some(n) => parse_line(&text, n).map(|_| ()),
            None => parse_percent(&text).map(|_| ()),
        };
        let note = typed.as_ref().err().cloned().unwrap_or_default();
        let bad = !note.is_empty();
        let ready = typed.is_ok();
        let now = s.reader.read(cx).zoom_percent();
        let ws = cx.weak_entity();
        let presets = PRESETS
            .iter()
            .map(|&p| {
                let ws = ws.clone();
                let click: Click = Box::new(move |window, cx| {
                    let _ = ws.update(cx, |ws, cx| ws.zoom_to(p as f32 / 100.0, window, cx));
                });
                (SharedString::from(format!("{p} %")), now == p, click)
            })
            .collect::<Vec<_>>();
        let panel = div()
            .id("zoom-sheet")
            .w(px(420.0))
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
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(st.c(|c| c.text))
                    .child(if lines.is_some() {
                        crate::i18n::tr("Go to line")
                    } else {
                        crate::i18n::tr("Custom zoom")
                    }),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.muted))
                    .child(match lines {
                        Some(n) => crate::i18n::trf(
                            "Type a line from 1 to {n}.",
                            &[("n", &n.to_string())],
                        ),
                        None => crate::i18n::trf(
                            "Type a zoom from {min} % to {max} %, or pick one. 100 % is the page's actual size.",
                            &[
                                ("min", &format!("{MIN_PERCENT:.0}")),
                                ("max", &format!("{MAX_PERCENT:.0}")),
                            ],
                        ),
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(st.px(|m| m.control_radius))
                            .bg(st.c(|c| c.hover))
                            .border_1()
                            .border_color(if bad {
                                st.c(|c| c.bad)
                            } else {
                                st.c(|c| c.line)
                            })
                            .child(s.field.clone()),
                    )
                    .when(lines.is_none(), |d| {
                        d.child(
                            div()
                                .text_size(px(13.0))
                                .text_color(st.c(|c| c.muted))
                                .child("%"),
                        )
                    }),
            )
            .when(lines.is_none(), |d| d.child(segmented(presets, st)))
            .when(bad, |d| {
                d.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(st.c(|c| c.bad))
                        .child(note),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        dialog_button(st, "zoom-cancel", crate::i18n::tr("Cancel"), false)
                            .on_click(cx.listener(|ws, _, window, cx| ws.close_zoom(window, cx))),
                    )
                    .child(
                        dialog_button(
                            st,
                            "zoom-ok",
                            if lines.is_some() {
                                crate::i18n::tr("Go")
                            } else {
                                crate::i18n::tr("Zoom")
                            },
                            true,
                        )
                            .when(!ready, |b| b.opacity(0.45))
                            .on_click(cx.listener(|ws, _, window, cx| ws.apply_zoom(window, cx))),
                    ),
            );
        let serial = s.serial;
        Some(self.modal_layer(
            "zoom",
            serial,
            panel.into_any_element(),
            st,
            Self::close_zoom,
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_line, parse_percent};

    #[test]
    fn reads_a_line_number() {
        assert_eq!(parse_line(" 12 ", 40), Ok(12));
        assert_eq!(parse_line("1", 1), Ok(1));
        assert_eq!(parse_line("", 40), Err(String::new()));
        for t in ["0", "41", "x", "-3", "2.5"] {
            assert_eq!(parse_line(t, 40), Err("A line from 1 to 40.".into()), "{t}");
        }
    }

    #[test]
    fn reads_a_percentage() {
        assert_eq!(parse_percent("150"), Ok(1.5));
        assert_eq!(parse_percent(" 150 % "), Ok(1.5));
        assert_eq!(parse_percent("87,5"), Ok(0.875));
        assert_eq!(parse_percent("10"), Ok(0.1));
        assert_eq!(parse_percent("640"), Ok(6.4));
    }

    #[test]
    fn says_what_it_takes() {
        assert_eq!(parse_percent(""), Err(String::new()));
        assert_eq!(parse_percent("  % "), Err(String::new()));
        for t in ["9", "641", "abc", "NaN", "inf", "-50"] {
            assert!(parse_percent(t).unwrap_err().contains("10 %"), "{t}");
        }
    }
}
