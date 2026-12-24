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
use crate::library::RecentItem;
use crate::menu::MenuItem;
use crate::motion;
use crate::style::Style;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, ElementId, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, svg,
};
use kitab_os::trash::move_to_trash;
use std::collections::HashSet;
use std::path::PathBuf;

/// The cards picked on Home, by [`pick_key`].
#[derive(Default)]
pub(super) struct Picked {
    set: HashSet<PathBuf>,
    /// The last card picked or put back: Shift+click runs from it.
    anchor: Option<PathBuf>,
    /// The shelf they were picked on; another shelf lets them go.
    shelf: u64,
}

/// The bar's rise when the first card is picked, and its way out.
#[derive(Default)]
pub(super) struct BarMotion {
    /// What it last showed (cards picked, all of them) and Home's serial.
    shown: Option<(usize, bool, u64)>,
    /// Leaving, with what it showed.
    pub(super) leaving: Option<(usize, bool)>,
    serial: u64,
}

/// What a bulk action does to each book.
#[derive(Clone, Copy)]
enum Act {
    Favourite(bool),
    Finished,
    Collection(i64),
}

impl Workspace {
    pub(super) fn is_picked(&self, key: &std::path::Path) -> bool {
        self.home_pick.shelf == self.home_shelf_key() && self.home_pick.set.contains(key)
    }

    /// What picking `item`'s card holds on to.
    pub(super) fn item_key(&self, item: &RecentItem) -> PathBuf {
        pick_key(item, self.series_card(&item.path))
    }

    /// The series whose card was picked, by its key.
    fn picked_series(&self, key: &std::path::Path) -> Option<&series::Series> {
        let shelf = match self.shelves.kind {
            crate::library::ShelfKind::Series => &self.shelves.series,
            crate::library::ShelfKind::Recent => &self.shelves.recent_series,
            _ => return None,
        };
        shelf.values().find(|s| s.root == key)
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
        let keys: Vec<PathBuf> = slice.iter().map(|i| self.item_key(i)).collect();
        let at = |p: &std::path::Path| keys.iter().position(|k| k == p);
        if m.shift
            && let Some(a) = self.home_pick.anchor.as_deref().and_then(at)
            && let Some(b) = at(path)
        {
            let (lo, hi) = (a.min(b), a.max(b));
            let run = keys[lo..=hi].to_vec();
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

    /// The bar shows, or is on its way out.
    #[cfg(test)]
    pub(super) fn picks_bar(&self) -> bool {
        self.pick_bar_motion.shown.is_some() || self.pick_bar_motion.leaving.is_some()
    }

    fn pick_all(&mut self, cx: &mut Context<Self>) {
        let all: HashSet<PathBuf> = self.home_slice().iter().map(|i| self.item_key(i)).collect();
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

    /// Let go of picked cards the shelf no longer shows, so the bar never
    /// acts on a book that left it (GitHub #143).
    pub(super) fn prune_picked(&mut self) {
        if self.home_pick.shelf != self.home_shelf_key() || self.home_pick.set.is_empty() {
            return;
        }
        let shown: HashSet<PathBuf> = self.home_slice().iter().map(|i| self.item_key(i)).collect();
        self.home_pick.keep_shown(&shown);
    }

    /// The books the picked cards stand for, and the chapters of the picked
    /// series' cards (those the library knows are added off the UI thread).
    fn picked_books(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let mut books = Vec::new();
        let mut chapters = Vec::new();
        for p in &self.home_pick.set {
            match self.picked_series(p) {
                Some(s) => chapters.extend(s.chapters.iter().cloned()),
                None => books.push(p.clone()),
            }
        }
        (books, chapters)
    }

    /// The bulk action `act` on every picked book, then Home again.
    fn pick_act(&mut self, act: Act, cx: &mut Context<Self>) {
        let (books, chapters) = self.picked_books();
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move {
                for p in with_chapters(books, &chapters, &*library) {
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
            .any(|p| self.picked_series(p).is_some());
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
        let (books, chapters) = self.picked_books();
        let library = self.library.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            let all = cx
                .background_spawn({
                    let library = library.clone();
                    async move { with_chapters(books, &chapters, &*library) }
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
        let bar = &self.pick_bar_motion;
        let (n, all) = if self.picking() {
            let n = self.home_pick.set.len();
            let all = n == self.home_slice().len();
            let new = bar.shown.is_none() || bar.leaving.is_some();
            let serial = bar.serial + u64::from(new);
            self.pick_bar_motion = BarMotion {
                shown: Some((n, all, self.home_serial)),
                leaving: None,
                serial,
            };
            (n, all)
        } else {
            // Not when Home was left meanwhile: it's a new visit.
            if let Some((n, all, home)) = self.pick_bar_motion.shown.take()
                && home == self.home_serial
                && st.animations
            {
                self.pick_bar_motion.leaving = Some((n, all));
                let serial = self.pick_bar_motion.serial;
                self.after(motion::EXIT_BASE, cx, move |ws, _| {
                    if ws.pick_bar_motion.serial == serial {
                        ws.pick_bar_motion.leaving = None;
                    }
                });
            }
            self.pick_bar_motion.leaving?
        };
        let leaving = self.pick_bar_motion.leaving.is_some();
        let serial = self.pick_bar_motion.serial;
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
            .map(|c| (c.id, c.name.clone()))
            .collect();
        let bar = div()
            .id("home-pick-bar")
            .debug_selector(|| "home-pick-bar".into())
            .relative()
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
                                    .icon("folder-open")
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
            )
            // On its way out nothing is picked: its buttons do nothing.
            .when(leaving, |d| d.child(div().absolute().inset_0().occlude()));
        let from = motion::From::Below(10.0);
        let bar = if leaving {
            let id = ElementId::NamedInteger("pick-bar-out".into(), serial);
            motion::exit(bar, id, from, motion::EXIT_BASE)
        } else {
            let id = ElementId::NamedInteger("pick-bar-in".into(), serial);
            let delay = std::time::Duration::ZERO;
            motion::enter(bar, id, st.animations, from, motion::BASE, delay)
        };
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

/// The key a card is picked by: its file, but a series' card by the series'
/// folder. Recent can show a chapter's own card beside the card of its series
/// that opens the same file; picking one must not pick the other (GitHub #197).
fn pick_key(item: &RecentItem, series: Option<&series::Series>) -> PathBuf {
    match series {
        // The "Chapter 3 of 4" line tells the two apart.
        Some(s) if s.card.author == item.author => s.root.clone(),
        _ => item.path.clone(),
    }
}

impl Picked {
    /// Only the picked cards in `shown` stay, the Shift+click start too.
    fn keep_shown(&mut self, shown: &HashSet<PathBuf>) {
        self.set.retain(|p| shown.contains(p));
        if self.anchor.as_ref().is_some_and(|a| !shown.contains(a)) {
            self.anchor = None;
        }
    }
}

/// `books`, and the picked series' `chapters` the library knows. Only those:
/// another series in a folder inside is left alone (GitHub #169).
fn with_chapters(
    mut books: Vec<PathBuf>,
    chapters: &[PathBuf],
    library: &dyn crate::library::Library,
) -> Vec<PathBuf> {
    if !chapters.is_empty() {
        let chapters: HashSet<String> = chapters.iter().map(|p| series::path_key(p)).collect();
        let known = library.shelf(
            crate::library::ShelfKind::All,
            crate::library::ShelfSort::Opened,
        );
        for item in known {
            if chapters.contains(&series::path_key(&item.path)) {
                books.push(item.path);
            }
        }
    }
    let mut seen = HashSet::new();
    books.retain(|p| seen.insert(p.clone()));
    books
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Library, ShelfKind, ShelfSort};

    struct All(Vec<RecentItem>);

    impl Library for All {
        fn opened(
            &self,
            _: &std::path::Path,
            _: &kitab_core::DocInfo,
            _: bool,
        ) -> Option<kitab_core::ReadingState> {
            None
        }
        fn mark_opened(&self, _: &std::path::Path) {}
        fn save_state(&self, _: &std::path::Path, _: kitab_core::ReadingState) {}
        fn recent(&self, _: usize) -> Vec<RecentItem> {
            Vec::new()
        }
        fn save_session(&self, _: Vec<crate::library::SessionTab>) {}
        fn end_session(&self) {}
        fn last_session(&self) -> Vec<crate::library::SessionTab> {
            Vec::new()
        }
        fn shelf(&self, _: ShelfKind, _: ShelfSort) -> Vec<RecentItem> {
            self.0.clone()
        }
    }

    /// GitHub #197: the chapter the series' card opens has no card of its own.
    #[test]
    fn a_series_shows_the_chapter_it_opens_once() {
        let tmp = std::env::temp_dir().join(format!("kitab-pick-one-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = tmp.join("Orchard");
        std::fs::create_dir_all(&dir).unwrap();
        let files = ["Orchard 01.cbz", "Orchard 02.cbz", "Afterword.cbz"].map(|f| dir.join(f));
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        // Afterword read last: the series' card opens it.
        let recent = vec![item(files[2].clone(), 3), item(files[0].clone(), 2)];
        let (shown, found) = series::group_recent(recent.clone(), &recent);
        assert_eq!(shown.len(), 1);
        assert_eq!(pick_key(&shown[0], found.get(&shown[0].path)), dir);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn item(path: PathBuf, at: i64) -> RecentItem {
        RecentItem {
            path,
            title: String::new(),
            author: None,
            format: kitab_core::Format::Cbz,
            progress: 0.5,
            last_opened_ms: at,
            missing: false,
            favourite: false,
            finished: false,
        }
    }

    /// GitHub #169: a series in a folder inside another, not one of its
    /// seasons, is left alone when the outer one is picked.
    #[test]
    fn a_series_card_stands_for_its_own_chapters_only() {
        let tmp = std::env::temp_dir().join(format!("kitab-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let outer = tmp.join("Orchard");
        let inner = outer.join("Sketchbook");
        std::fs::create_dir_all(&inner).unwrap();
        let files = [
            outer.join("Orchard 01.cbz"),
            outer.join("Orchard 02.cbz"),
            inner.join("Meadow 01.cbz"),
            inner.join("Meadow 02.cbz"),
        ];
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        let items: Vec<RecentItem> = files.iter().map(|f| item(f.clone(), 1)).collect();
        let found = series::find_series(&items);
        let orchard = found.iter().find(|s| s.root == outer).unwrap();
        let mut acted = with_chapters(Vec::new(), &orchard.chapters, &All(items));
        acted.sort();
        assert_eq!(acted, files[..2]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// GitHub #143.
    #[test]
    fn a_card_that_left_the_shelf_is_let_go() {
        let mut picked = Picked {
            set: ["a", "b"].map(PathBuf::from).into(),
            anchor: Some("b".into()),
            shelf: 1,
        };
        picked.keep_shown(&["a", "c"].map(PathBuf::from).into());
        assert_eq!(picked.set, ["a"].map(PathBuf::from).into());
        assert_eq!(picked.anchor, None);
    }
}
