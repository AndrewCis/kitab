// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sidebar's Attachments pane (GitHub #223), for a PDF that has some:
//! a card per file with its size and page, Save… on each and Save all… over
//! them. Files are saved, never opened from here.

use super::Workspace;
use crate::icons::icon;
use crate::reader::{Reader, human_size};
use crate::style::Style;
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px, svg,
};
use kitab_core::Attachment;
use std::path::{Path, PathBuf};

/// A path in `dir` for a file called `name` that isn't taken: "a.txt", then
/// "a (2).txt" and so on.
fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let as_path = Path::new(name);
    let stem = as_path
        .file_stem()
        .map_or_else(|| name.into(), |s| s.to_string_lossy());
    let ext = as_path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2u32..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

impl Workspace {
    pub(super) fn attachments_pane(
        &mut self,
        reader: &Entity<Reader>,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let files = reader.read(cx).attachments().to_vec();
        let mut col = div().flex().flex_col().gap(px(10.0)).p(px(10.0));
        if files.is_empty() {
            return col
                .child(
                    div()
                        .px(px(6.0))
                        .text_size(st.px(|m| m.ui_text))
                        .text_color(st.c(|c| c.faint))
                        .child(crate::i18n::tr("This document has no attachments.")),
                )
                .into_any_element();
        }
        let link = |id: &'static str, ix: usize, text: &'static str| {
            div()
                .id((id, ix))
                .debug_selector(move || format!("{id}-{ix}"))
                .text_size(px(11.5))
                .text_color(st.c(|c| c.accent))
                .cursor_pointer()
                .hover(|d| d.underline())
                .child(text)
        };
        if files.len() > 1 {
            let r = reader.clone();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(6.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(st.c(|c| c.muted))
                            .child(crate::i18n::trf(
                                "{n} files",
                                &[("n", &files.len().to_string())],
                            )),
                    )
                    .child(
                        link("attachments-all", 0, crate::i18n::tr("Save all…")).on_click(
                            cx.listener(move |ws, _, _, cx| ws.save_attachments(r.clone(), cx)),
                        ),
                    ),
            );
        }
        for (ix, a) in files.into_iter().enumerate() {
            let page = a.page;
            let mut facts: Vec<String> = a.size.map(human_size).into_iter().collect();
            if let Some(p) = page {
                facts.push(crate::i18n::trf(
                    "page {page}",
                    &[("page", &(p + 1).to_string())],
                ));
            }
            let (jump, r) = (reader.clone(), reader.clone());
            col = col.child(
                div()
                    .id(("attachment", ix))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(st.c(|c| c.raised))
                    .shadow(st.elev())
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                svg()
                                    .path(icon("paperclip"))
                                    .mt(px(2.0))
                                    .size(px(13.0))
                                    .flex_none()
                                    .text_color(st.c(|c| c.muted)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(st.px(|m| m.ui_text))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(st.c(|c| c.text))
                                    .child(a.name.clone()),
                            ),
                    )
                    .when(!facts.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(st.c(|c| c.muted))
                                .child(facts.join(" · ")),
                        )
                    })
                    .children(a.description.clone().map(|text| {
                        div()
                            .text_size(px(11.5))
                            .text_color(st.c(|c| c.faint))
                            .line_clamp(4)
                            .child(text)
                    }))
                    .child(
                        div()
                            .flex()
                            .gap(px(14.0))
                            .pt(px(2.0))
                            .child(
                                link("attachment-save", ix, crate::i18n::tr("Save…")).on_click(
                                    cx.listener(move |ws, _, _, cx| {
                                        ws.save_attachment(r.clone(), a.clone(), cx)
                                    }),
                                ),
                            )
                            .when_some(page, |d, p| {
                                d.child(
                                    link("attachment-go", ix, crate::i18n::tr("Go to page"))
                                        .on_click(move |_, _, cx| {
                                            jump.update(cx, |r, cx| r.jump_to(p, cx))
                                        }),
                                )
                            }),
                    ),
            );
        }
        col.into_any_element()
    }

    fn save_attachment(&mut self, reader: Entity<Reader>, a: Attachment, cx: &mut Context<Self>) {
        let r = reader.read(cx);
        let (src, unlock) = (r.path.clone(), r.unlock());
        let dir = src.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(&a.name));
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(out))) = picked else { return };
            let result = cx
                .background_spawn(async move {
                    engine
                        .save_attachment(&src, unlock.as_deref(), &a, &out)
                        .map(|()| out)
                        .map_err(|e| {
                            crate::i18n::trf(
                                "Couldn't save the attachment: {error}",
                                &[("error", &e)],
                            )
                        })
                })
                .await;
            let _ = this.update(cx, |ws, cx| ws.report(result, crate::i18n::tr("Saved"), cx));
        })
        .detach();
    }

    /// Save all…: every file into a folder, none over one already there.
    fn save_attachments(&mut self, reader: Entity<Reader>, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::i18n::tr("Save here").into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(dirs))) = picked else { return };
            let Some(dir) = dirs.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |ws, cx| ws.save_attachments_in(dir, &reader, cx));
        })
        .detach();
    }

    pub(super) fn save_attachments_in(
        &mut self,
        dir: PathBuf,
        reader: &Entity<Reader>,
        cx: &mut Context<Self>,
    ) {
        let r = reader.read(cx);
        let (src, unlock, files) = (r.path.clone(), r.unlock(), r.attachments().to_vec());
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let total = files.len();
            let (saved, last) = cx
                .background_spawn(async move {
                    let mut saved = 0;
                    let mut last = None;
                    for a in &files {
                        let out = free_path(&dir, &a.name);
                        match engine.save_attachment(&src, unlock.as_deref(), a, &out) {
                            Ok(()) => {
                                saved += 1;
                                last = Some(out);
                            }
                            Err(e) => log::warn!("attachment: {e}"),
                        }
                    }
                    (saved, last)
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                let text = crate::i18n::trf(
                    "Saved {n} of {total} files",
                    &[("n", &saved.to_string()), ("total", &total.to_string())],
                );
                // A PDF among them would make the toast's button open it.
                let show =
                    last.filter(|p| !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")));
                ws.toast(text, saved < total, show, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::free_path;

    #[test]
    fn saving_all_never_replaces_a_file() {
        let dir = std::env::temp_dir().join(format!("kitab-free-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, "a.txt"), dir.join("a.txt"));
        std::fs::write(dir.join("a.txt"), "").unwrap();
        assert_eq!(free_path(&dir, "a.txt"), dir.join("a (2).txt"));
        std::fs::write(dir.join("a (2).txt"), "").unwrap();
        assert_eq!(free_path(&dir, "a.txt"), dir.join("a (3).txt"));
        std::fs::write(dir.join("README"), "").unwrap();
        assert_eq!(free_path(&dir, "README"), dir.join("README (2)"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
