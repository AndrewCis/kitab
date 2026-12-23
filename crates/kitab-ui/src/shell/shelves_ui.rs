// SPDX-License-Identifier: AGPL-3.0-or-later

//! Home's shelves (PLAN.md Phase 9): Recent, All, Favourites, In progress,
//! Finished and the user's collections, as chips under Home's header; the
//! card menu's Favourite, Finished and collection toggles; a small sheet to
//! name a collection; and the watched folders' scan.

use super::Workspace;
use super::tools_ui::dialog_button;
use crate::library::{CollectionInfo, RecentItem, ShelfKind, ShelfSort};
use crate::menu::MenuItem;
use crate::style::Style;
use crate::text_field::{FieldEvent, TextField};
use crate::tooltip::Tip;
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled,
    Subscription, Window, div, prelude::FluentBuilder, px,
};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct ShelfState {
    pub kind: ShelfKind,
    pub items: Option<Vec<RecentItem>>,
    pub collections: Vec<CollectionInfo>,
    pub naming: Option<NameSheet>,
    pub serial: u64,
    /// How many documents the library has (watched folders included), so
    /// Home knows "nothing yet" from "nothing opened yet".
    pub library_size: usize,
    /// The watched folders are being looked through.
    pub scanning: bool,
    /// The collections that follow folders are being synced (GitHub #38).
    pub syncing: bool,
    /// Each shelf as last loaded: going back to one shows it at once, and
    /// the fresh copy replaces it when it comes.
    pub cache: std::collections::HashMap<ShelfKind, Vec<RecentItem>>,
    /// The Series shelf's series by the chapter each card opens: its cover
    /// (the first chapter) and folder, for the card and its menu.
    pub series: std::collections::HashMap<PathBuf, super::series::Series>,
    /// The same for the series Recent shows as one card each (GitHub #86).
    pub recent_series: std::collections::HashMap<PathBuf, super::series::Series>,
    /// The library has a series: Home shows the Series chip. `None` until
    /// looked for (again after a scan finds new documents).
    pub has_series: Option<bool>,
    /// The newest comic on Recent when series were last looked for.
    pub series_looked_at: Option<PathBuf>,
    /// Counts loads, so a slow one that ends after a newer one began is
    /// dropped.
    pub load: u64,
}

/// Naming a collection: a new one (and the document to put in it), or a
/// rename.
pub(super) struct NameSheet {
    field: Entity<TextField>,
    rename: Option<i64>,
    add: Option<PathBuf>,
    /// The name that was refused, said under the field until it's changed.
    refused: bool,
    serial: u64,
    _sub: Subscription,
}

impl Workspace {
    /// Reload the collections, the shown shelf, and scan the watched folders
    /// for new documents (background).
    pub(crate) fn refresh_shelves(&mut self, cx: &mut Context<Self>) {
        let library = self.library.clone();
        let kind = self.shelves.kind;
        let sort = Style::get(cx).shelf_sort(kind);
        self.shelves.load += 1;
        let load = self.shelves.load;
        let look_for_series = self.shelves.has_series.is_none();
        cx.spawn(async move |this, cx| {
            let (collections, items, size, series) = cx
                .background_spawn(async move {
                    // A count, not the whole library, unless All is showing.
                    let size = library.library_size();
                    // The series, from every document (on the Series shelf,
                    // or once to know whether to show its chip).
                    let series = (kind == ShelfKind::Series || look_for_series).then(|| {
                        super::series::find_series(
                            &library.shelf(ShelfKind::All, ShelfSort::Opened),
                        )
                    });
                    let items = match kind {
                        ShelfKind::Recent => None,
                        ShelfKind::Series => {
                            Some(series.iter().flatten().map(|s| s.card.clone()).collect())
                        }
                        _ => Some(library.shelf(kind, sort)),
                    };
                    (library.collections(), items, size, series)
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                // Another shelf, or a newer load, since: this one is stale.
                if ws.shelves.load != load || ws.shelves.kind != kind {
                    return;
                }
                // A deleted collection's shelf falls back to Recent.
                if let ShelfKind::Collection(id) = ws.shelves.kind
                    && !collections.iter().any(|c| c.id == id)
                {
                    ws.shelves.kind = ShelfKind::Recent;
                }
                ws.shelves.collections = collections;
                ws.shelves.library_size = size;
                if let Some(series) = series {
                    ws.shelves.has_series = Some(!series.is_empty());
                    ws.shelves.series = series
                        .into_iter()
                        .map(|s| (s.card.path.clone(), s))
                        .collect();
                    // No series left: off the shelf that showed them.
                    if ws.shelves.kind == ShelfKind::Series && ws.shelves.series.is_empty() {
                        ws.shelves.kind = ShelfKind::All;
                        ws.refresh_shelves(cx);
                        return;
                    }
                }
                // Documents from watched folders, none opened yet: Home
                // shows them (All) rather than an empty Recent.
                if ws.shelves.kind == ShelfKind::Recent && ws.recent.is_empty() && size > 0 {
                    ws.shelves.kind = ShelfKind::All;
                    ws.refresh_shelves(cx);
                    return;
                }
                kitab_os::trace::mark(&format!(
                    "shelf {:?}: {} items",
                    ws.shelves.kind,
                    items.as_ref().map_or(0, Vec::len)
                ));
                if let Some(items) = &items {
                    ws.shelves.cache.insert(kind, items.clone());
                }
                let paths: Vec<PathBuf> = items
                    .iter()
                    .flatten()
                    .filter(|i| !i.missing)
                    .map(|i| i.path.clone())
                    .collect();
                ws.shelves.items = items;
                ws.prune_picked();
                cx.notify();
                ws.check_shelf_files(kind, load, paths, cx);
            });
        })
        .detach();
    }

    /// After a shelf shows: look for its files on disk, off the UI thread,
    /// and mark the ones that have gone.
    fn check_shelf_files(
        &mut self,
        kind: ShelfKind,
        load: u64,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let gone = cx
                .background_spawn(async move { crate::library::missing_paths(&paths) })
                .await;
            if gone.is_empty() {
                return;
            }
            let _ = this.update(cx, |ws, cx| {
                let mark = |items: &mut Vec<RecentItem>| {
                    for i in items.iter_mut() {
                        if gone.contains(&i.path) {
                            i.missing = true;
                        }
                    }
                };
                if let Some(items) = ws.shelves.cache.get_mut(&kind) {
                    mark(items);
                }
                if ws.shelves.load == load
                    && ws.shelves.kind == kind
                    && let Some(items) = ws.shelves.items.as_mut()
                {
                    mark(items);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Look in the watched folders and sync the collections that follow
    /// folders, then refresh what Home shows.
    pub(crate) fn scan_watched(&mut self, cx: &mut Context<Self>) {
        self.scan_watched_then(false, cx);
        self.sync_collections_then(false, cx);
    }

    /// Bring the collections that follow folders in step with them (GitHub
    /// #38); `say` reports the outcome even when nothing changed (Sync
    /// folders). Quiet otherwise, unless something changed or a folder
    /// couldn't be seen.
    pub(crate) fn sync_collections_then(&mut self, say: bool, cx: &mut Context<Self>) {
        if self.shelves.syncing {
            return;
        }
        self.shelves.syncing = true;
        cx.notify();
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let report = cx
                .background_spawn(async move { library.sync_collections() })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.shelves.syncing = false;
                let changed = report.added > 0 || report.removed > 0;
                if changed {
                    ws.refresh_shelves(cx);
                }
                if report.collections == 0 {
                    if say {
                        ws.toast(
                            crate::i18n::tr("No collections follow a folder."),
                            false,
                            None,
                            cx,
                        );
                    }
                    cx.notify();
                    return;
                }
                let new_docs = |n: usize| {
                    if n == 1 {
                        crate::i18n::tr("1 new document").to_string()
                    } else {
                        crate::i18n::trf("{n} new documents", &[("n", &n.to_string())])
                    }
                };
                let docs = |n: usize| {
                    if n == 1 {
                        crate::i18n::tr("1 document").to_string()
                    } else {
                        crate::i18n::trf("{n} documents", &[("n", &n.to_string())])
                    }
                };
                let mut text = match (report.added, report.removed) {
                    (0, 0) => crate::i18n::tr("Collections are up to date with their folders.")
                        .to_string(),
                    (a, 0) => crate::i18n::trf("Synced folders: {added}.", &[("added", &new_docs(a))]),
                    (0, r) => crate::i18n::trf(
                        "Synced folders: {removed} gone from their folders.",
                        &[("removed", &docs(r))],
                    ),
                    (a, r) => crate::i18n::trf(
                        "Synced folders: {added}, {removed} gone.",
                        &[("added", &new_docs(a)), ("removed", &docs(r))],
                    ),
                };
                if let Some(folder) = report.offline.first() {
                    let name = folder
                        .file_name()
                        .map_or_else(|| folder.display().to_string(), |n| {
                            n.to_string_lossy().into_owned()
                        });
                    let offline = if report.offline.len() == 1 {
                        crate::i18n::trf(
                            "{name} can't be seen right now (a drive or share that isn't connected?), so its collection was left as it was.",
                            &[("name", &name)],
                        )
                    } else {
                        crate::i18n::trf(
                            "{name} and {n} more folders can't be seen right now, so their collections were left as they were.",
                            &[("name", &name), ("n", &(report.offline.len() - 1).to_string())],
                        )
                    };
                    text = format!("{text} {offline}");
                }
                if changed || say || !report.offline.is_empty() {
                    ws.toast(text, false, None, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Look through the watched folders; `say` reports the outcome even
    /// when nothing was new (a folder just added, or Look again now).
    pub(crate) fn scan_watched_then(&mut self, say: bool, cx: &mut Context<Self>) {
        if self.shelves.scanning {
            return;
        }
        self.shelves.scanning = true;
        cx.notify();
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let added = cx
                .background_spawn(async move { library.scan_watched() })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.shelves.scanning = false;
                if added > 0 {
                    ws.shelves.has_series = None;
                    ws.refresh_shelves(cx);
                }
                if added > 0 || say {
                    let text = match added {
                        0 => {
                            crate::i18n::tr("No new documents in your watched folders.").to_string()
                        }
                        1 => crate::i18n::tr("Found 1 new document. It's on Home under All.")
                            .to_string(),
                        n => crate::i18n::trf(
                            "Found {n} new documents. They're on Home under All.",
                            &[("n", &n.to_string())],
                        ),
                    };
                    ws.toast(text, false, None, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_shelf(&mut self, kind: ShelfKind, cx: &mut Context<Self>) {
        self.shelves.kind = kind;
        // Shown as last seen straight away; the fresh copy follows.
        self.shelves.items = self.shelves.cache.get(&kind).cloned();
        self.refresh_shelves(cx);
    }

    fn shelf_name(&self, kind: ShelfKind) -> String {
        match kind {
            ShelfKind::Recent => crate::i18n::tr("Recent").into(),
            ShelfKind::All => crate::i18n::tr("All documents").into(),
            ShelfKind::Favourites => crate::i18n::tr("Favourites").into(),
            ShelfKind::InProgress => crate::i18n::tr("In progress").into(),
            ShelfKind::Finished => crate::i18n::tr("Finished").into(),
            ShelfKind::Series => crate::i18n::tr("Series").into(),
            ShelfKind::Collection(id) => self
                .shelves
                .collections
                .iter()
                .find(|c| c.id == id)
                .map_or_else(|| crate::i18n::tr("Collection").into(), |c| c.name.clone()),
        }
    }

    /// The chips under Home's header.
    pub(super) fn shelf_chips(&mut self, st: &Style, cx: &mut Context<Self>) -> AnyElement {
        let mut kinds = vec![
            (ShelfKind::Recent, crate::i18n::tr("Recent").to_string()),
            (ShelfKind::All, crate::i18n::tr("All").to_string()),
            (
                ShelfKind::Favourites,
                crate::i18n::tr("Favourites").to_string(),
            ),
            (
                ShelfKind::InProgress,
                crate::i18n::tr("In progress").to_string(),
            ),
            (ShelfKind::Finished, crate::i18n::tr("Finished").to_string()),
        ];
        // Comics in series (GitHub #60): one card each.
        if self.shelves.has_series == Some(true) {
            kinds.push((ShelfKind::Series, crate::i18n::tr("Series").to_string()));
        }
        kinds.extend(self.shelves.collections.iter().map(|c| {
            (
                ShelfKind::Collection(c.id),
                format!("{}  {}", c.name, c.count),
            )
        }));
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .px(px(40.0))
            .pt(px(18.0));
        for (i, (kind, label)) in kinds.into_iter().enumerate() {
            let on = self.shelves.kind == kind;
            let synced = matches!(kind, ShelfKind::Collection(id)
                if self.shelves.collections.iter().any(|c| c.id == id && c.synced));
            let mut chip = div()
                .id(("shelf", i))
                .debug_selector(move || format!("shelf-{i}"))
                .h(px(28.0))
                .px(px(12.0))
                // A long collection name ends in "…" inside its chip.
                .max_w(px(240.0))
                .min_w_0()
                .flex()
                .items_center()
                .rounded_full()
                .text_size(px(12.5))
                .cursor_pointer()
                .when(on, |d| {
                    d.bg(st.c(|c| c.raised))
                        .shadow(st.elev())
                        .text_color(st.c(|c| c.text))
                })
                .when(!on, |d| {
                    d.text_color(st.c(|c| c.muted))
                        .hover(|d| d.bg(st.hover_bg()))
                })
                .on_click(cx.listener(move |ws, _, _, cx| ws.show_shelf(kind, cx)))
                // A collection that follows a folder wears a link (GitHub #38).
                .when(synced, |d| {
                    d.gap(px(5.0))
                        .child(
                            gpui::svg()
                                .size(px(12.0))
                                .flex_none()
                                .path(crate::icons::icon("link"))
                                .text_color(st.c(|c| c.muted)),
                        )
                        .tip(crate::i18n::tr(
                            "Follows a folder: new files join it, files gone from the folder leave it",
                        ))
                })
                .child(div().min_w_0().truncate().child(label));
            if let ShelfKind::Collection(id) = kind {
                chip = chip.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |ws, e: &MouseDownEvent, window, cx| {
                        ws.collection_menu(id, e.position, window, cx)
                    }),
                );
            }
            row = row.child(chip);
        }
        row = row.child(
            div()
                .id("shelf-new")
                .h(px(28.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .rounded_full()
                .text_size(px(12.5))
                .text_color(st.c(|c| c.faint))
                .cursor_pointer()
                .hover(|d| d.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                .on_click(
                    cx.listener(|ws, _, window, cx| ws.name_collection(None, None, window, cx)),
                )
                .child(crate::i18n::tr("+ Collection")),
        );
        row = row.child(
            div()
                .id("shelf-from-folder")
                .h(px(28.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .rounded_full()
                .text_size(px(12.5))
                .text_color(st.c(|c| c.faint))
                .cursor_pointer()
                .hover(|d| d.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                .tip(crate::i18n::tr(
                    "A new collection with every document in a folder, kept in step with it",
                ))
                .on_click(cx.listener(|ws, _, _, cx| ws.collect_folder(None, cx)))
                .child(crate::i18n::tr("+ From folder")),
        );
        if self.shelves.collections.iter().any(|c| c.synced) {
            let syncing = self.shelves.syncing;
            row = row.child(
                div()
                    .id("shelf-sync")
                    .h(px(28.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded_full()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.faint))
                    .when(!syncing, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                            .on_click(
                                cx.listener(|ws, _, _, cx| ws.sync_collections_then(true, cx)),
                            )
                    })
                    .tip(crate::i18n::tr(
                        "Bring every collection that follows a folder up to date",
                    ))
                    .child(
                        gpui::svg()
                            .size(px(12.0))
                            .flex_none()
                            .path(crate::icons::icon("refresh"))
                            .text_color(st.c(|c| c.faint)),
                    )
                    .child(if syncing {
                        crate::i18n::tr("Syncing…")
                    } else {
                        crate::i18n::tr("Sync folders")
                    }),
            );
        }
        // Pushed right by growing, not by an auto margin: with one of those in
        // the row, taffy 0.9.0 leaves out the gap between all of its chips.
        let mut end = div().flex().flex_grow().justify_end().gap(px(6.0));
        let sorting = self.shelves.kind.sort_key().is_some();
        if sorting {
            let kind = self.shelves.kind;
            let sort = st.shelf_sort(kind);
            end = end.child(
                div()
                    .id("shelf-sort")
                    .debug_selector(|| "shelf-sort".into())
                    .h(px(28.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded_full()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.muted))
                    .cursor_pointer()
                    .hover(|d| d.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                    .tip(crate::i18n::tr("How this shelf is ordered"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ws, e: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            ws.sort_menu(kind, e.position, window, cx)
                        }),
                    )
                    .child(
                        gpui::svg()
                            .size(px(13.0))
                            .flex_none()
                            .path(crate::icons::icon("sort"))
                            .text_color(st.c(|c| c.muted)),
                    )
                    .child(sort.label()),
            );
        }
        let missing = self.shown_missing().len();
        if missing > 0 {
            end = end.child(
                div()
                    .id("shelf-clear-missing")
                    .h(px(28.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.faint))
                    .cursor_pointer()
                    .hover(|d| d.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                    .on_click(cx.listener(|ws, _, window, cx| ws.clear_missing(window, cx)))
                    .child(if missing == 1 {
                        crate::i18n::tr("Remove 1 missing file").to_string()
                    } else {
                        crate::i18n::trf("Remove {n} missing files", &[("n", &missing.to_string())])
                    }),
            );
        }
        row.when(sorting || missing > 0, |d| d.child(end))
            .into_any_element()
    }

    /// The shelf's orders, the current one ticked (GitHub #39).
    fn sort_menu(
        &mut self,
        kind: ShelfKind,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = kind.sort_key() else { return };
        let now = Style::get(cx).shelf_sort(kind);
        let items = ShelfSort::ALL
            .into_iter()
            .map(|sort| {
                let key = key.clone();
                MenuItem::new(
                    sort.label(),
                    self.on_ws(cx, move |ws, _, cx| {
                        let key = key.clone();
                        ws.change_style(
                            &move |s: &mut Style| {
                                let mut map = (*s.shelf_sort).clone();
                                if sort == ShelfSort::default() {
                                    map.remove(&key);
                                } else {
                                    map.insert(key.clone(), sort.id().to_string());
                                }
                                s.shelf_sort = std::sync::Arc::new(map);
                            },
                            cx,
                        );
                        // The cached copy is in the old order.
                        ws.shelves.cache.remove(&kind);
                        ws.refresh_shelves(cx);
                    }),
                )
                .checked(sort == now)
            })
            .collect();
        self.open_menu(at, true, 200.0, items, window, cx);
    }

    /// The books on the shelf Home shows whose files couldn't be found.
    fn shown_missing(&self) -> Vec<PathBuf> {
        let items = match self.shelves.kind {
            ShelfKind::Recent => Some(&self.recent),
            _ => self.shelves.items.as_ref(),
        };
        items
            .into_iter()
            .flatten()
            .filter(|i| i.missing)
            .map(|i| i.path.clone())
            .collect()
    }

    /// Take the shown books whose files are gone off Home (#4), after
    /// asking once. Files whose folder can't be seen right now (an
    /// unplugged drive, an offline share) stay: they may come back.
    fn clear_missing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.shown_missing();
        if paths.is_empty() {
            return;
        }
        let handle = window.window_handle();
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let gone = cx
                .background_spawn(async move { crate::library::gone_for_good(&paths) })
                .await;
            if gone.is_empty() {
                let _ = this.update(cx, |ws, cx| {
                    ws.toast(
                        crate::i18n::tr(
                            "The missing files' folders can't be seen right now (a drive or share that isn't connected?), so Kitab keeps them.",
                        ),
                        false,
                        None,
                        cx,
                    );
                });
                return;
            }
            let n = gone.len();
            let Ok(answer) = handle.update(cx, |_, window, cx| {
                window.prompt(
                    gpui::PromptLevel::Warning,
                    &if n == 1 {
                        crate::i18n::tr("Remove 1 missing file from Home?").to_string()
                    } else {
                        crate::i18n::trf(
                            "Remove {n} missing files from Home?",
                            &[("n", &n.to_string())],
                        )
                    },
                    Some(if n == 1 {
                        crate::i18n::tr(
                            "Kitab forgets its reading place, bookmarks and notes. Files on a drive that isn't connected are kept.",
                        )
                    } else {
                        crate::i18n::tr(
                            "Kitab forgets their reading places, bookmarks and notes. Files on a drive that isn't connected are kept.",
                        )
                    }),
                    &[crate::i18n::tr("Remove"), crate::i18n::tr("Cancel")],
                    cx,
                )
            }) else {
                return;
            };
            if answer.await.ok() != Some(0) {
                return;
            }
            let removed = cx
                .background_spawn(async move {
                    gone.iter().filter(|p| library.forget(p)).count()
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if removed > 0 {
                    ws.toast(
                        if removed == 1 {
                            crate::i18n::tr("Removed 1 missing file from Home.").to_string()
                        } else {
                            crate::i18n::trf(
                                "Removed {n} missing files from Home.",
                                &[("n", &removed.to_string())],
                            )
                        },
                        false,
                        None,
                        cx,
                    );
                }
                ws.refresh_recent(cx);
            });
        })
        .detach();
    }

    /// A shelf other than Recent, as a grid of cards.
    /// The shelf's title above its cards, or why it is empty (the cards
    /// themselves are rows of Home's list).
    pub(super) fn shelf_heading(&self, st: &Style) -> AnyElement {
        let name = self.shelf_name(self.shelves.kind);
        let col = div()
            .flex()
            .flex_col()
            .child(super::section_title(&name, st));
        match self.shelves.items.as_ref() {
            Some(items) if items.is_empty() => col
                .child(
                    div()
                        .px(px(40.0))
                        .pt(px(8.0))
                        .text_size(st.px(|m| m.ui_text))
                        .text_color(st.c(|c| c.faint))
                        .child(match self.shelves.kind {
                            ShelfKind::Favourites => crate::i18n::tr(
                                "No favourites yet. Right-click a book on Home and choose Favourite.",
                            ),
                            ShelfKind::InProgress => crate::i18n::tr("Nothing in progress."),
                            ShelfKind::Finished => crate::i18n::tr(
                                "Nothing finished yet. Books count as finished at the last page, or when you mark them.",
                            ),
                            ShelfKind::Collection(_) => crate::i18n::tr(
                                "This collection is empty. Right-click a book on Home to add it.",
                            ),
                            _ => crate::i18n::tr(
                                "No documents yet. Open some, or add a watched folder in Settings › Library.",
                            ),
                        }),
                )
                .into_any_element(),
            _ => col.into_any_element(),
        }
    }

    /// The card menu, once the document's flags are known.
    pub(super) fn card_menu_flags(
        &mut self,
        path: PathBuf,
        key: PathBuf,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let library = self.library.clone();
        let p = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let flags = cx
                .background_spawn(async move { library.doc_flags(&p) })
                .await;
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.card_menu(path, key, at, flags, window, cx);
            });
        })
        .detach();
    }

    /// Favourite, Finished and the collections, for the card menu.
    pub(super) fn shelf_items(
        &self,
        path: &std::path::Path,
        flags: Option<(bool, Vec<i64>)>,
        cx: &mut Context<Self>,
    ) -> Vec<MenuItem> {
        let Some((favourite, inside)) = flags else {
            return Vec::new();
        };
        let mut items = vec![MenuItem::Separator];
        let p = path.to_path_buf();
        items.push(
            MenuItem::new(
                "Favourite",
                self.on_ws(cx, move |ws, _, cx| {
                    let (library, p) = (ws.library.clone(), p.clone());
                    cx.spawn(async move |this, cx| {
                        cx.background_spawn(async move { library.set_favourite(&p, !favourite) })
                            .await;
                        // Recent shows the ribbon and progress too, not only the shelves.
                        let _ = this.update(cx, |ws, cx| {
                            ws.refresh_shelves(cx);
                            ws.refresh_recent(cx);
                        });
                    })
                    .detach();
                }),
            )
            .icon("bookmark")
            .checked(favourite),
        );
        let p = path.to_path_buf();
        items.push(
            MenuItem::new(
                "Mark finished",
                self.on_ws(cx, move |ws, _, cx| {
                    let (library, p) = (ws.library.clone(), p.clone());
                    cx.spawn(async move |this, cx| {
                        cx.background_spawn(async move { library.set_finished(&p, true) })
                            .await;
                        // Recent shows the ribbon and progress too, not only the shelves.
                        let _ = this.update(cx, |ws, cx| {
                            ws.refresh_shelves(cx);
                            ws.refresh_recent(cx);
                        });
                    })
                    .detach();
                }),
            )
            .icon("check"),
        );
        for c in &self.shelves.collections {
            let (id, on, p) = (c.id, inside.contains(&c.id), path.to_path_buf());
            items.push(
                MenuItem::new(
                    crate::i18n::trf("In {name}", &[("name", &c.name)]),
                    self.on_ws(cx, move |ws, _, cx| {
                        let (library, p) = (ws.library.clone(), p.clone());
                        cx.spawn(async move |this, cx| {
                            cx.background_spawn(
                                async move { library.set_in_collection(id, &p, !on) },
                            )
                            .await;
                            // Recent shows the ribbon and progress too, not only the shelves.
                            let _ = this.update(cx, |ws, cx| {
                                ws.refresh_shelves(cx);
                                ws.refresh_recent(cx);
                            });
                        })
                        .detach();
                    }),
                )
                .icon("folder-open")
                .checked(on),
            );
        }
        let p = path.to_path_buf();
        items.push(
            MenuItem::new(
                "New collection…",
                self.on_ws(cx, move |ws, window, cx| {
                    ws.name_collection(None, Some(p.clone()), window, cx)
                }),
            )
            .icon("plus"),
        );
        items
    }

    fn collection_menu(
        &mut self,
        id: i64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let synced = self
            .shelves
            .collections
            .iter()
            .any(|c| c.id == id && c.synced);
        let mut items = vec![
            MenuItem::new(
                "Add a folder…",
                self.on_ws(cx, move |ws, _, cx| ws.collect_folder(Some(id), cx)),
            )
            .icon("folder-open"),
        ];
        if synced {
            items.push(
                MenuItem::new(
                    "Sync folders now",
                    self.on_ws(cx, |ws, _, cx| ws.sync_collections_then(true, cx)),
                )
                .icon("refresh"),
            );
            items.push(
                MenuItem::new(
                    "Stop following its folder",
                    self.on_ws(cx, move |ws, _, cx| {
                        let library = ws.library.clone();
                        cx.spawn(async move |this, cx| {
                            cx.background_spawn(async move { library.unfollow_folders(id) })
                                .await;
                            let _ = this.update(cx, |ws, cx| {
                                ws.toast(
                                    crate::i18n::tr(
                                        "The collection keeps its documents but no longer follows its folder.",
                                    ),
                                    false,
                                    None,
                                    cx,
                                );
                                ws.refresh_shelves(cx);
                            });
                        })
                        .detach();
                    }),
                )
                .icon("link"),
            );
        }
        items.extend([
            MenuItem::new(
                "Rename…",
                self.on_ws(cx, move |ws, window, cx| {
                    ws.name_collection(Some(id), None, window, cx)
                }),
            )
            .icon("edit"),
            MenuItem::new(
                "Delete collection",
                self.on_ws(cx, move |ws, _, cx| {
                    let library = ws.library.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_spawn(async move { library.delete_collection(id) })
                            .await;
                        let _ = this.update(cx, |ws, cx| {
                            if let Some(key) = ShelfKind::Collection(id).sort_key()
                                && Style::get(cx).shelf_sort.contains_key(&key)
                            {
                                ws.change_style(
                                    &move |s: &mut Style| {
                                        let mut map = (*s.shelf_sort).clone();
                                        map.remove(&key);
                                        s.shelf_sort = std::sync::Arc::new(map);
                                    },
                                    cx,
                                );
                            }
                            ws.toast(
                                crate::i18n::tr(
                                    "Collection deleted. Its documents stay in your library.",
                                ),
                                false,
                                None,
                                cx,
                            );
                            ws.refresh_shelves(cx);
                        });
                    })
                    .detach();
                }),
            )
            .icon("trash"),
        ]);
        self.open_menu(at, false, 220.0, items, window, cx);
    }

    /// GitHub #10: pick a folder and put every document in it in a
    /// collection: `into`, or a new one named after the folder. The
    /// collection follows the folder from then on (GitHub #38); the folder
    /// isn't watched, its documents join the library like opened ones.
    pub(crate) fn collect_folder(&mut self, into: Option<i64>, cx: &mut Context<Self>) {
        self.menu = None;
        self.menu_closing = None;
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::i18n::tr("Add").into()),
        });
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            // The picker couldn't open (Linux without a desktop portal): say so.
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(mut picked))) = picked else {
                return;
            };
            let Some(dir) = picked.pop() else { return };
            let folder = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| dir.display().to_string());
            let _ = this.update(cx, |ws, cx| {
                ws.toast(
                    crate::i18n::trf("Looking in {folder}…", &[("folder", &folder)]),
                    false,
                    None,
                    cx,
                );
            });
            let name = folder.clone();
            let done = cx
                .background_spawn(async move {
                    let id = match into {
                        Some(id) => id,
                        None => library.create_collection(&name)?,
                    };
                    Some((id, library.collect_folder(&dir, id)))
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                let Some((id, n)) = done else {
                    ws.toast(
                        crate::i18n::tr("Kitab couldn't make that collection."),
                        true,
                        None,
                        cx,
                    );
                    return;
                };
                let name = ws
                    .shelves
                    .collections
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| c.name.clone())
                    .unwrap_or(folder);
                let what = match n {
                    0 => crate::i18n::trf(
                        "{name}: no documents Kitab reads in that folder.",
                        &[("name", &name)],
                    ),
                    1 => crate::i18n::trf("1 document in {name}.", &[("name", &name)]),
                    n => crate::i18n::trf(
                        "{n} documents in {name}.",
                        &[("n", &n.to_string()), ("name", &name)],
                    ),
                };
                ws.toast(what, false, None, cx);
                ws.shelves.kind = ShelfKind::Collection(id);
                ws.refresh_shelves(cx);
            });
        })
        .detach();
    }

    /// The name sheet: a new collection (with `add` in it), or a rename.
    pub(super) fn name_collection(
        &mut self,
        rename: Option<i64>,
        add: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.menu_closing = None;
        let current = rename
            .and_then(|id| self.shelves.collections.iter().find(|c| c.id == id))
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let field = cx.new(|cx| TextField::new(&current, false, "Collection name", cx));
        let sub = cx.subscribe_in(
            &field,
            window,
            |ws, _, e: &FieldEvent, window, cx| match e {
                FieldEvent::Submit => ws.finish_naming(window, cx),
                FieldEvent::Cancel => ws.close_naming(window, cx),
                FieldEvent::Changed => {
                    if let Some(s) = ws.shelves.naming.as_mut() {
                        s.refused = false;
                    }
                    cx.notify();
                }
            },
        );
        field.read(cx).focus(window);
        self.shelves.serial += 1;
        self.shelves.naming = Some(NameSheet {
            field,
            rename,
            add,
            refused: false,
            serial: self.shelves.serial,
            _sub: sub,
        });
        cx.notify();
    }

    /// Whether the naming sheet is open, and says the name was refused.
    #[cfg(test)]
    pub(super) fn naming_refused(&self) -> Option<bool> {
        self.shelves.naming.as_ref().map(|s| s.refused)
    }

    pub(super) fn close_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shelves.naming.is_none() {
            return;
        }
        self.exit_modal("name", window, cx, |ws, window, cx| {
            if ws.shelves.naming.take().is_some() {
                ws.refocus(window, cx);
                cx.notify();
            }
        });
    }

    fn finish_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.shelves.naming.as_ref() else {
            return;
        };
        let name = sheet.field.read(cx).text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let library = self.library.clone();
        // A rename can be refused (another collection has the name): the
        // sheet stays until it's known to be saved (GitHub #215).
        if let Some(id) = sheet.rename {
            let serial = sheet.serial;
            cx.spawn_in(window, async move |this, cx| {
                let saved = cx
                    .background_spawn(async move { library.rename_collection(id, &name) })
                    .await;
                let _ = this.update_in(cx, |ws, window, cx| {
                    let open = ws.shelves.naming.as_mut().filter(|s| s.serial == serial);
                    if !saved {
                        if let Some(s) = open {
                            s.refused = true;
                            cx.notify();
                        }
                        return;
                    }
                    if open.is_some() {
                        ws.shelves.naming = None;
                        ws.refocus(window, cx);
                    }
                    ws.shelves.kind = ShelfKind::Collection(id);
                    ws.refresh_shelves(cx);
                });
            })
            .detach();
            return;
        }
        let Some(sheet) = self.shelves.naming.take() else {
            return;
        };
        self.refocus(window, cx);
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_spawn(async move {
                    let id = library.create_collection(&name)?;
                    if let Some(p) = sheet.add {
                        library.set_in_collection(id, &p, true);
                    }
                    Some(id)
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(id) = made {
                    ws.shelves.kind = ShelfKind::Collection(id);
                }
                ws.refresh_shelves(cx);
            });
        })
        .detach();
    }

    pub(super) fn naming_view(&mut self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.shelves.naming.as_ref()?;
        let title = if s.rename.is_some() {
            crate::i18n::tr("Rename collection")
        } else {
            crate::i18n::tr("New collection")
        };
        let ready = !s.field.read(cx).text().trim().is_empty();
        let panel = div()
            .id("name-sheet")
            .w(px(380.0))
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
                    .child(title),
            )
            .child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(st.px(|m| m.control_radius))
                    .bg(st.c(|c| c.hover))
                    .border_1()
                    .border_color(st.c(|c| c.line))
                    .child(s.field.clone()),
            )
            .when(s.refused, |d| {
                d.child(div().text_size(px(12.0)).text_color(st.c(|c| c.bad)).child(
                    crate::i18n::tr("Not renamed: another collection may already have that name."),
                ))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        dialog_button(st, "name-cancel", crate::i18n::tr("Cancel"), false)
                            .on_click(cx.listener(|ws, _, window, cx| ws.close_naming(window, cx))),
                    )
                    .child(
                        dialog_button(
                            st,
                            "name-go",
                            if s.rename.is_some() {
                                crate::i18n::tr("Rename")
                            } else {
                                crate::i18n::tr("Create")
                            },
                            true,
                        )
                        .when(!ready, |b| b.opacity(0.45))
                        .on_click(cx.listener(|ws, _, window, cx| ws.finish_naming(window, cx))),
                    ),
            );
        let serial = s.serial;
        Some(self.modal_layer(
            "name",
            serial,
            panel.into_any_element(),
            st,
            Self::close_naming,
            cx,
        ))
    }
}
