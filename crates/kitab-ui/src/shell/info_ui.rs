// SPDX-License-Identifier: AGPL-3.0-or-later

//! Document info (the page and tab menus' Document info…): what Kitab knows
//! about the open file in one place: title, author, format, pages and paper,
//! size, security, the file's own details (a PDF's subject, keywords, the
//! apps that made it, its dates) and where it is. Copy puts it all on the
//! clipboard as "Label: value" lines.

use super::Workspace;
use super::tools_ui::dialog_button;
use crate::reader::Reader;
use crate::style::Style;
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div, px,
};

pub(super) struct InfoSheet {
    title: String,
    rows: Vec<(String, String)>,
    serial: u64,
}

impl Workspace {
    /// Open Document info for `reader`'s file.
    pub(super) fn open_doc_info(
        &mut self,
        reader: Entity<Reader>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = reader.read(cx);
        if r.status != crate::reader::Status::Open {
            return;
        }
        let rows = r.info_rows();
        let title = r.title().to_string();
        let job = r.details_job();
        self.menu = None;
        self.menu_closing = None;
        self.info_serial += 1;
        let serial = self.info_serial;
        self.info_sheet = Some(InfoSheet {
            title,
            rows,
            serial,
        });
        window.focus(&self.tools.dialog_focus);
        cx.notify();
        // The file's own details and dates read off the UI thread, then go
        // in before its location.
        cx.spawn(async move |this, cx| {
            let more = cx.background_spawn(async move { job() }).await;
            let _ = this.update(cx, |ws, cx| {
                let Some(sheet) = ws.info_sheet.as_mut().filter(|s| s.serial == serial) else {
                    return;
                };
                let at = sheet
                    .rows
                    .iter()
                    .position(|(l, _)| l == "Location")
                    .unwrap_or(sheet.rows.len());
                sheet.rows.splice(at..at, more);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn close_doc_info(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.info_sheet.is_none() {
            return;
        }
        self.exit_modal("doc-info", window, cx, |ws, window, cx| {
            if ws.info_sheet.take().is_some() {
                ws.refocus(window, cx);
                cx.notify();
            }
        });
    }

    fn copy_doc_info(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.info_sheet.as_ref() else {
            return;
        };
        let text = sheet
            .rows
            .iter()
            .map(|(l, v)| format!("{}: {v}", crate::i18n::tr_any(l)))
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.close_doc_info(window, cx);
        self.toast(
            crate::i18n::tr("Copied the document's info."),
            false,
            None,
            cx,
        );
    }

    pub(super) fn doc_info_view(
        &mut self,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = self.info_sheet.as_ref()?;
        let rows = s.rows.iter().map(|(label, value)| {
            div()
                .flex()
                .gap(px(14.0))
                .py(px(5.0))
                .child(
                    div()
                        .w(px(110.0))
                        .flex_none()
                        .text_size(px(12.5))
                        .text_color(st.c(|c| c.muted))
                        .child(crate::i18n::tr_any(label).to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .text_color(st.c(|c| c.text))
                        .child(value.clone()),
                )
        });
        let panel = div()
            .id("doc-info-sheet")
            .track_focus(&self.tools.dialog_focus)
            .w(px(520.0))
            .max_h(px(640.0))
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
                    .truncate()
                    .child(crate::i18n::trf(
                        "Document info: {title}",
                        &[("title", &s.title)],
                    )),
            )
            .child(
                div()
                    .id("doc-info-rows")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        dialog_button(st, "doc-info-copy", crate::i18n::tr("Copy"), false)
                            .on_click(
                                cx.listener(|ws, _, window, cx| ws.copy_doc_info(window, cx)),
                            ),
                    )
                    .child(
                        dialog_button(st, "doc-info-close", crate::i18n::tr("Close"), true)
                            .on_click(
                                cx.listener(|ws, _, window, cx| ws.close_doc_info(window, cx)),
                            ),
                    ),
            );
        let serial = s.serial;
        Some(self.modal_layer(
            "doc-info",
            serial,
            panel.into_any_element(),
            st,
            Self::close_doc_info,
            cx,
        ))
    }
}
