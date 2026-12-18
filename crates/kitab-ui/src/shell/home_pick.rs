// SPDX-License-Identifier: AGPL-3.0-or-later

//! Picking several books on Home at once (GitHub #84). Ctrl+click picks a
//! card or puts it back, Shift+click picks the run from the last one, and
//! while any are picked a plain click picks too. A bar floats over the
//! cards with what can be done to them all: favourite, mark finished, put in
//! a collection, remove from Home, move to the Recycle Bin. Esc, the bar's
//! close button or another shelf lets them go. A series' card stands for
//! every chapter of it Kitab knows.

use super::{Workspace, series};
use crate::icons::icon;
use crate::menu::MenuItem;
use crate::style::Style;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, svg,
};
use kitab_os::trash::move_to_trash;
use std::collections::HashSet;
use std::path::PathBuf;

/// The cards picked on Home, by the path each opens.
#[derive(Default)]
pub(super) struct Picked {
    set: HashSet<PathBuf>,
    /// The last card picked or put back: Shift+click runs from it.
    anchor: Option<PathBuf>,
    /// The shelf they were picked on; another shelf lets them go.
    shelf: u64,
}

/// What a bulk action does to each book.
#[derive(Clone, Copy)]
enum Act {
    Favourite(bool),
    Finished,
    Collection(i64),
}

impl Workspace {
    pub(super) fn is_picked(&self, path: &std::path::Path) -> bool {
        self.home_pick.shelf == self.home_shelf_key() && self.home_pick.set.contains(path)
    }

    fn picking(&self) -> bool {
        self.home_pick.shelf == self.home_shelf_key() && !self.home_pick.set.is_empty()
    }

    /// A card's click: picks with Ctrl or Shift, or with others picked;
    /// `false` when it should open as usual.
    pub(super) fn pick_click(
        &mut self,
        path: &std::path::Path,
        e: &ClickEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = e.modifiers();
        let shelf = self.home_shelf_key();
        if self.home_pick.shelf != shelf {
            self.home_pick = Picked {
                shelf,
                ..Default::default()
            };
        }
        if !(m.secondary() || m.shift || !self.home_pick.set.is_empty()) {
            return false;
        }
        let slice = self.home_slice();
        let at = |p: &std::path::Path| slice.iter().position(|i| i.path == p);
        if m.shift
            && let Some(a) = self.home_pick.anchor.as_deref().and_then(at)
            && let Some(b) = at(path)
        {
            let (lo, hi) = (a.min(b), a.max(b));
            let run: Vec<PathBuf> = slice[lo..=hi].iter().map(|i| i.path.clone()).collect();
            self.home_pick.set.extend(run);
        } else if !self.home_pick.set.remove(path) {
            self.home_pick.set.insert(path.to_path_buf());
        }
        self.home_pick.anchor = Some(path.to_path_buf());
        cx.notify();
        true
    }

    /// "Select" on a card's menu: picks it, or puts it back.
    pub(super) fn pick_toggle(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let shelf = self.home_shelf_key();
        if self.home_pick.shelf != shelf {
            self.home_pick = Picked {
                shelf,
                ..Default::default()
            };
        }
        if !self.home_pick.set.remove(path) {
            self.home_pick.set.insert(path.to_path_buf());
        }
        self.home_pick.anchor = Some(path.to_path_buf());
        cx.notify();
    }

    pub(super) fn pick_none(&mut self, cx: &mut Context<Self>) {
        if !self.home_pick.set.is_empty() {
            self.home_pick.set.clear();
            self.home_pick.anchor = None;
            cx.notify();
        }
    }

    fn pick_all(&mut self, cx: &mut Context<Self>) {
        let all: HashSet<PathBuf> = self.home_slice().iter().map(|i| i.path.clone()).collect();
        self.home_pick.set = all;
        self.home_pick.shelf = self.home_shelf_key();
        cx.notify();
    }

    /// Esc on Home lets the picked cards go.
    pub(super) fn home_pick_key(
        &mut self,
        e: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if e.keystroke.key == "escape" && self.active.is_none() && self.picking() {
            self.pick_none(cx);
            cx.stop_propagation();
        }
    }

    /// The books the picked cards stand for: a series' card for each
    /// chapter of it Kitab knows (the library is asked off the UI thread).
    fn picked_books(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let mut books = Vec::new();
        let mut roots = Vec::new();
        for p in &self.home_pick.set {
            match self.series_card(p) {
                Some(s) => roots.push(s.root.clone()),
                None => books.push(p.clone()),
            }
        }
        (books, roots)
    }

    /// The bulk action `act` on every picked book, then Home again.
    fn pick_act(&mut self, act: Act, cx: &mut Context<Self>) {
        let (books, roots) = self.picked_books();
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move {
                for p in with_chapters(books, &roots, &*library) {
                    match act {
                        Act::Favourite(on) => library.set_favourite(&p, on),
                        Act::Finished => library.set_finished(&p, true),
                        Act::Collection(id) => library.set_in_collection(id, &p, true),
                    }
                }
            })
            .await;
            let _ = this.update(cx, |ws, cx| {
                ws.pick_none(cx);
                ws.refresh_shelves(cx);
                ws.refresh_recent(cx);
            });
        })
        .detach();
    }

    /// Remove from Home (`bin` false) or move to the Recycle Bin, after
    /// asking once for them all.
    fn pick_remove(&mut self, bin: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.home_pick.set.len();
        let what = if n == 1 {
            crate::i18n::tr("1 book").to_string()
        } else {
            crate::i18n::trf("{n} books", &[("n", &n.to_string())])
        };
        let series = self
            .home_pick
            .set
            .iter()
            .any(|p| self.series_card(p).is_some());
        let trash = crate::i18n::trash_name();
        let (title, detail, yes) = if bin {
            (
                crate::i18n::trf(
                    "Move {what} to the {trash}?",
                    &[("what", &what), ("trash", trash)],
                ),
                if series {
                    crate::i18n::trf(
                        "The files go to the {trash}, where you can put them back from. Kitab forgets their reading places, bookmarks and notes. A series' card moves every chapter of it Kitab knows.",
                        &[("trash", trash)],
                    )
                } else {
                    crate::i18n::trf(
                        "The files go to the {trash}, where you can put them back from. Kitab forgets their reading places, bookmarks and notes.",
                        &[("trash", trash)],
                    )
                },
                crate::i18n::tr("Move"),
            )
        } else {
            (
                crate::i18n::trf("Remove {what} from Home?", &[("what", &what)]),
                if series {
                    crate::i18n::tr(
                        "Kitab forgets their reading places, and the bookmarks and notes it kept for them. The files themselves aren't touched. A series' card removes every chapter of it Kitab knows.",
                    )
                    .to_string()
                } else {
                    crate::i18n::tr(
                        "Kitab forgets their reading places, and the bookmarks and notes it kept for them. The files themselves aren't touched.",
                    )
                    .to_string()
                },
                crate::i18n::tr("Remove"),
            )
        };
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &title,
            Some(&detail),
            &[yes, crate::i18n::tr("Cancel")],
            cx,
        );
        let (books, roots) = self.picked_books();
        let library = self.library.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            let all = cx
                .background_spawn({
                    let library = library.clone();
                    async move { with_chapters(books, &roots, &*library) }
                })
                .await;
            // A tab on a file going to the bin lets go of it first.
            if bin {
                let all = all.clone();
                let _ = this.update_in(cx, |ws, window, cx| {
                    while let Some(ix) = ws.tabs.iter().position(|t| all.contains(&t.read(cx).path))
                    {
                        ws.force_close_tab(ix, window, cx);
                    }
                    ws.closed.retain(|p| !all.contains(p));
                });
            }
            let failed = cx
                .background_spawn(async move {
                    let mut failed = 0;
                    for p in &all {
                        if bin && move_to_trash(p).is_err() {
                            failed += 1;
                            continue;
                        }
                        library.forget(p);
                    }
                    (all.len(), failed)
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                let (total, failed) = failed;
                let done = total - failed;
                let files = |k: usize| {
                    if k == 1 {
                        crate::i18n::tr("1 file").to_string()
                    } else {
                        crate::i18n::trf("{n} files", &[("n", &k.to_string())])
                    }
                };
                let trash = crate::i18n::trash_name();
                let msg = match (bin, failed) {
                    (false, _) => crate::i18n::trf(
                        "Removed {files} from Home. The files themselves are untouched.",
                        &[("files", &files(done))],
                    ),
                    (true, 0) => crate::i18n::trf(
                        "Moved {files} to the {trash}.",
                        &[("files", &files(done)), ("trash", trash)],
                    ),
                    (true, f) => crate::i18n::trf(
                        "Moved {done} to the {trash}; {failed} couldn't be moved.",
                        &[
                            ("done", &files(done)),
                            ("trash", trash),
                            ("failed", &files(f)),
                        ],
                    ),
                };
                ws.toast(msg, bin && failed > 0, None, cx);
                ws.pick_none(cx);
                ws.refresh_shelves(cx);
                ws.refresh_recent(cx);
            });
        })
        .detach();
    }

    /// The bar over the cards while any are picked.
    pub(super) fn pick_bar(&mut self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.picking() {
            return None;
        }
        let n = self.home_pick.set.len();
        let all = n == self.home_slice().len();
        let tool = |id: &'static str, label: &'static str, ico: &'static str| {
            crate::kbd::stop(div().id(id), st)
                .h(st.px(|m| m.control_height))
                .px(px(10.0))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .rounded(st.px(|m| m.control_radius))
                .text_size(st.px(|m| m.ui_text))
                .text_color(st.c(|c| c.muted))
                .cursor_pointer()
                .hover(|b| b.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                .child(
                    svg()
                        .path(icon(ico))
                        .size(px(14.0))
                        .text_color(st.c(|c| c.muted)),
                )
                .child(label)
        };
        let collections: Vec<(i64, String)> = self
            .shelves
            .collections
            .iter()
            .take(12)
            .map(|c| (c.id, c.name.clone()))
            .collect();
        let bar = div()
            .id("home-pick-bar")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .gap(px(2.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(12.0))
            .bg(st.c(|c| c.raised))
            .border_1()
            .border_color(st.c(|c| c.line))
            .shadow(st.modal())
            .child(
                div()
                    .px(px(8.0))
                    .flex_none()
                    .text_size(st.px(|m| m.ui_text))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(st.c(|c| c.text))
                    .child(crate::i18n::trf("{n} selected", &[("n", &n.to_string())])),
            )
            .when(!all, |d| {
                d.child(
                    tool("pick-all", crate::i18n::tr("Select all"), "select-all")
                        .tip(crate::i18n::tr("Select every card on this shelf"))
                        .on_click(cx.listener(|ws, _, _, cx| ws.pick_all(cx))),
                )
            })
            .child(
                div()
                    .w(px(1.0))
                    .h(px(18.0))
                    .mx(px(4.0))
                    .bg(st.c(|c| c.line)),
            )
            .child(
                tool("pick-fav", crate::i18n::tr("Favourite"), "bookmark")
                    .on_click(cx.listener(|ws, _, _, cx| ws.pick_act(Act::Favourite(true), cx))),
            )
            .child(
                tool("pick-done", crate::i18n::tr("Mark finished"), "check")
                    .on_click(cx.listener(|ws, _, _, cx| ws.pick_act(Act::Finished, cx))),
            )
            .when(!collections.is_empty(), |d| {
                d.child(
                    tool("pick-coll", crate::i18n::tr("Add to…"), "plus").on_click(cx.listener(
                        move |ws, e: &ClickEvent, window, cx| {
                            let items = collections
                                .iter()
                                .map(|(id, name)| {
                                    let id = *id;
                                    MenuItem::new(
                                        crate::i18n::trf("In {name}", &[("name", name)]),
                                        ws.on_ws(cx, move |ws, _, cx| {
                                            ws.pick_act(Act::Collection(id), cx)
                                        }),
                                    )
                                })
                                .collect();
                            ws.open_menu(e.position(), false, 220.0, items, window, cx);
                        },
                    )),
                )
            })
            .child(
                div()
                    .w(px(1.0))
                    .h(px(18.0))
                    .mx(px(4.0))
                    .bg(st.c(|c| c.line)),
            )
            .child(
                tool("pick-forget", crate::i18n::tr("Remove from Home"), "minus")
                    .on_click(cx.listener(|ws, _, window, cx| ws.pick_remove(false, window, cx))),
            )
            .child(
                tool("pick-bin", crate::i18n::tr("Delete"), "trash")
                    .tip(crate::i18n::trf(
                        "Move to the {trash}",
                        &[("trash", crate::i18n::trash_name())],
                    ))
                    .on_click(cx.listener(|ws, _, window, cx| ws.pick_remove(true, window, cx))),
            )
            .child(
                crate::kbd::stop(div().id("pick-close"), st)
                    .size(st.px(|m| m.control_height))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(st.px(|m| m.control_radius))
                    .cursor_pointer()
                    .hover(|b| b.bg(st.hover_bg()))
                    .tip(crate::i18n::tr("Clear selection  Esc"))
                    .on_click(cx.listener(|ws, _, _, cx| ws.pick_none(cx)))
                    .child(
                        svg()
                            .path(icon("close"))
                            .size(px(14.0))
                            .text_color(st.c(|c| c.muted)),
                    ),
            );
        Some(
            div()
                .absolute()
                .bottom(px(20.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(bar)
                .into_any_element(),
        )
    }
}

/// `books`, and every document the library knows in each series root of
/// `roots` (its chapters, its season folders' too).
fn with_chapters(
    mut books: Vec<PathBuf>,
    roots: &[PathBuf],
    library: &dyn crate::library::Library,
) -> Vec<PathBuf> {
    if !roots.is_empty() {
        let known = library.shelf(
            crate::library::ShelfKind::All,
            crate::library::ShelfSort::Opened,
        );
        for item in known {
            if series::is_comic(&item.path) && roots.iter().any(|r| item.path.starts_with(r)) {
                books.push(item.path);
            }
        }
    }
    let mut seen = HashSet::new();
    books.retain(|p| seen.insert(p.clone()));
    books
}
