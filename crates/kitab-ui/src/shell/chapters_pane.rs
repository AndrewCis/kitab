// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sidebar's Chapters pane (GitHub #86): every chapter of the series the
//! open comic is a chapter of, in order, the open one ringed and finished
//! ones ticked. Picking one opens it in the same tab, as going on past the
//! last page does. The list is read from the disk once per comic, off the
//! UI thread.

use super::{SidePane, Workspace, series};
use crate::icons::icon;
use crate::reader::Reader;
use crate::style::Style;
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, svg,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The chapters of the open comic's series, once looked up.
#[derive(Default)]
pub(super) struct Chapters {
    /// The comic they were looked up for.
    of: Option<PathBuf>,
    /// Each chapter with how far it has been read (empty: not a series, or
    /// not looked up yet).
    list: Vec<(PathBuf, f32)>,
    /// Counts lookups, so a slow one for an earlier comic is dropped.
    serial: u64,
}

impl Workspace {
    /// Whether the open comic is a chapter of a series: the Chapters pane
    /// shows for it.
    pub(super) fn has_chapters(&self, cx: &gpui::App) -> bool {
        self.active_reader().is_some_and(|r| {
            self.chapters.of.as_deref() == Some(r.read(cx).path.as_path())
                && !self.chapters.list.is_empty()
        })
    }

    /// The chapter after the open comic, when it is one of a series.
    pub(super) fn next_chapter(&self, cx: &gpui::App) -> Option<PathBuf> {
        if !self.has_chapters(cx) {
            return None;
        }
        let now = self.active_reader()?.read(cx).path.clone();
        let list = &self.chapters.list;
        let at = list.iter().position(|(p, _)| *p == now)?;
        list.get(at + 1).map(|(p, _)| p.clone())
    }

    /// The sidebar open on the Chapters pane.
    pub(super) fn show_chapters(&mut self, cx: &mut Context<Self>) {
        self.side_pane = SidePane::Chapters;
        let st = crate::style::Style::get(cx);
        let shown = if st.minimal && st.minimal_hides.sidebar {
            self.focus_sidebar
        } else {
            self.sidebar && !self.sidebar_closing
        };
        if !shown {
            self.toggle_sidebar(cx);
        }
        cx.notify();
    }

    /// The pane to show: Chapters falls back to Contents where there are
    /// none.
    pub(super) fn shown_pane(&self, cx: &gpui::App) -> SidePane {
        if self.side_pane == SidePane::Chapters && !self.has_chapters(cx) {
            SidePane::Contents
        } else {
            self.side_pane
        }
    }

    /// Look up `path`'s series' chapters, once per comic. A comic with no
    /// contents of its own shows them as soon as they come. The last list
    /// stays until the new one comes, so going on to the next chapter keeps
    /// the pane in place.
    pub(super) fn look_up_chapters(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.chapters.of.as_deref() == Some(path) {
            return;
        }
        self.chapters.of = Some(path.to_path_buf());
        self.chapters.serial += 1;
        if !series::is_comic(path) {
            self.chapters.list.clear();
            return;
        }
        let serial = self.chapters.serial;
        let library = self.library.clone();
        let current = path.to_path_buf();
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_spawn(async move {
                    let Some(chapters) = series::series_chapters(&current) else {
                        return Vec::new();
                    };
                    let key = |p: &Path| p.to_string_lossy().to_lowercase();
                    let read: HashMap<String, f32> = library
                        .shelf(
                            crate::library::ShelfKind::All,
                            crate::library::ShelfSort::Opened,
                        )
                        .into_iter()
                        .map(|i| (key(&i.path), i.progress))
                        .collect();
                    chapters
                        .into_iter()
                        .map(|p| {
                            let done = read.get(&key(&p)).copied().unwrap_or(0.0);
                            (p, done)
                        })
                        .collect()
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if ws.chapters.serial != serial {
                    return;
                }
                let found = !list.is_empty();
                ws.chapters.list = list;
                if !found {
                    cx.notify();
                    return;
                }
                let bare = ws
                    .active_reader()
                    .is_some_and(|r| r.read(cx).outline().is_empty());
                if bare && ws.side_pane == SidePane::Contents {
                    ws.side_pane = SidePane::Chapters;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn chapters_pane(
        &mut self,
        reader: &Entity<Reader>,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = reader.read(cx).path.clone();
        let query = self.side_search.query.clone();
        let mut col = div().flex().flex_col().gap(px(1.0)).p(px(8.0));
        let rows: Vec<(usize, PathBuf, f32)> = self
            .chapters
            .list
            .iter()
            .enumerate()
            .map(|(i, (p, done))| (i, p.clone(), *done))
            .filter(|(_, p, _)| super::side_search::matches(&name(p), &query))
            .collect();
        if rows.is_empty() {
            col = col.child(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_size(st.px(|m| m.ui_text))
                    .text_color(st.c(|c| c.faint))
                    .child(crate::i18n::tr("No chapters match.")),
            );
        }
        for (ix, path, done) in rows {
            let on = path == current;
            let finished = done >= 0.995;
            let reader = reader.clone();
            let open = path.clone();
            col = col.child(
                div()
                    .id(("chapter-row", ix))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(st.px(|m| m.list_row))
                    .px(px(8.0))
                    .rounded(st.px(|m| m.control_radius))
                    .text_size(st.px(|m| m.ui_text))
                    .text_color(if on {
                        st.c(|c| c.text)
                    } else {
                        st.c(|c| c.muted)
                    })
                    .when(on, |d| d.bg(st.c(|c| c.raised)).shadow(st.elev()))
                    .hover(|d| {
                        d.bg(if on { st.raised_hover() } else { st.hover_bg() })
                            .text_color(st.c(|c| c.text))
                    })
                    .when(!on, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.open_in_place(&reader, open.clone(), window, cx);
                            }))
                    })
                    .child(
                        svg()
                            .path(icon(if finished { "check" } else { "circle" }))
                            .size(px(13.0))
                            .flex_none()
                            .text_color(if finished || on {
                                st.c(|c| c.accent)
                            } else {
                                st.c(|c| c.ring)
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(name(&path)),
                    ),
            );
        }
        col.into_any_element()
    }
}

/// A chapter as listed: its file name without the extension.
fn name(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}
