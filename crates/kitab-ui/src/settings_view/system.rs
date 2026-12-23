// SPDX-License-Identifier: AGPL-3.0-or-later

//! Settings › File types, Advanced and About (DESIGN.md § Settings modal).
//! What they show is loaded off the UI thread by the workspace
//! (`shell/system.rs`) into [`SystemInfo`].

use super::{Click, change, group, icon_row, switch};
use crate::shell::Workspace;
use crate::style::Style;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, WeakEntity, div, prelude::FluentBuilder, px, svg,
};
use kitab_os::assoc::{FILE_TYPES, TypeStatus};
use kitab_os::update::{REPO, Release};

/// What File types, Advanced and About show, kept by the workspace.
#[derive(Default)]
pub struct SystemInfo {
    /// Per FILE_TYPES entry; loaded when File types opens.
    pub types: Option<Vec<TypeStatus>>,
    /// The library database's size; loaded when Advanced opens.
    pub db_size: Option<u64>,
    /// Watched folders; loaded when Library opens.
    pub watched: Option<Vec<std::path::PathBuf>>,
    /// Certificates trusted for signatures; loaded when Signing opens.
    pub trusted: Option<Vec<crate::engine::TrustedCert>>,
    pub update: UpdateState,
    /// The update dialog is open.
    pub update_open: bool,
    pub update_serial: u64,
    /// The update downloading or downloaded was started by Install updates
    /// automatically, not by Install.
    pub update_auto: bool,
    /// Clear reading history is waiting for its confirmation.
    pub confirm_clear: bool,
    /// Removing this watched folder is waiting for its confirmation.
    pub confirm_unwatch: Option<std::path::PathBuf>,
    /// Restore default settings is waiting for its confirmation.
    pub confirm_reset: bool,
    /// A backup being written or read (GitHub #40).
    pub backup_busy: bool,
    /// A restore is ready and happens at the next start.
    pub restore_ready: Option<crate::library::RestoreInfo>,
    /// The `kitab` command in terminals; loaded when Advanced opens.
    pub cli: Option<CliStatus>,
}

/// Where the `kitab` command stands (Settings › Advanced › Command line).
#[derive(Debug, Clone, Copy, Default)]
pub struct CliStatus {
    /// This install has the command (Windows: bin\kitab.exe next to Kitab).
    pub available: bool,
    /// A terminal finds it through Kitab's entry (`kitab_os::cli_path`).
    pub on_path: bool,
}

/// Where the update check stands.
#[derive(Debug, Clone, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// Install was pressed: downloading and checking it.
    Downloading(Release),
    /// Downloaded and checked: it goes in when Kitab quits (or Restart now).
    Ready(Release),
    Failed(String),
}

impl UpdateState {
    /// The newer release, while there is one to show.
    pub fn release(&self) -> Option<&Release> {
        match self {
            Self::Available(r) | Self::Downloading(r) | Self::Ready(r) => Some(r),
            _ => None,
        }
    }
}

/// A format's icon, the same as its tab's.
fn type_icon(t: &kitab_os::assoc::FileType) -> &'static str {
    let ext = t.extensions.first().copied().unwrap_or("pdf");
    crate::shell::format_icon(std::path::Path::new(&format!("x.{ext}")))
}

/// Element ids for each file type's row button.
const TYPE_IDS: [&str; 8] = [
    "type-0", "type-1", "type-2", "type-3", "type-4", "type-5", "type-6", "type-7",
];

/// A secondary button for a well row ("Make default…", "Clear").
pub(super) fn button(
    id: &'static str,
    label: &str,
    danger: bool,
    st: &Style,
    on_click: Click,
) -> AnyElement {
    crate::kbd::stop_solid(div().id(id), st)
        .flex_none()
        .h(px(28.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(px(7.0))
        .bg(st.c(|c| c.raised))
        .shadow(st.elev())
        .text_size(px(12.5))
        .text_color(if danger {
            st.c(|c| c.bad)
        } else {
            st.c(|c| c.text)
        })
        .cursor_pointer()
        .hover(|b| b.bg(st.raised_hover()))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(crate::i18n::tr_any(label).to_string())
        .into_any_element()
}

/// Run `f` on the workspace from a click.
pub(super) fn act(
    ws: &WeakEntity<Workspace>,
    f: fn(&mut Workspace, &mut gpui::Context<Workspace>),
) -> Click {
    let ws = ws.clone();
    Box::new(move |_, cx| {
        let _ = ws.update(cx, f);
    })
}

/// [`act`] for what needs the window too.
fn act_window(
    ws: &WeakEntity<Workspace>,
    f: fn(&mut Workspace, &mut gpui::Window, &mut gpui::Context<Workspace>),
) -> Click {
    let ws = ws.clone();
    Box::new(move |window, cx| {
        let _ = ws.update(cx, |ws, cx| f(ws, window, cx));
    })
}

/// A small status label at the end of a row.
fn status(text: &str, on: bool, st: &Style) -> AnyElement {
    div()
        .flex_none()
        .px(px(8.0))
        .h(px(22.0))
        .flex()
        .items_center()
        .rounded_full()
        .text_size(px(11.5))
        .when(on, |d| {
            d.text_color(st.c(|c| c.accent))
                .border_1()
                .border_color(st.c(|c| c.accent))
        })
        .when(!on, |d| d.text_color(st.c(|c| c.faint)))
        .child(crate::i18n::tr_any(text).to_string())
        .into_any_element()
}

fn rows(items: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(items)
        .into_any_element()
}

// ── Shortcuts ──

// ── File types ───────────────────────────────────────────────────────────

/// File types › File icons › Icon style (DESIGN.md § Document icons): a
/// drop-down whose menu shows each style, the chosen one's icons under it.
/// Greyed where the icons are fixed in the package (Store, Mac, Flatpak).
fn icon_style(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    use kitab_os::assoc::IconStyle;
    let can = kitab_os::assoc::icon_styles_supported();
    let style = if can {
        st.doc_icons
    } else {
        IconStyle::Classic
    };
    let subtitle = if cfg!(windows) {
        crate::i18n::tr("How PDFs, books and the other files Kitab opens look in File Explorer.")
    } else if cfg!(target_os = "macos") {
        crate::i18n::tr("How PDFs, books and the other files Kitab opens look in Finder.")
    } else {
        crate::i18n::tr(
            "How PDFs, books and the other files Kitab opens look in your file manager.",
        )
    };
    let note = if can && cfg!(windows) {
        crate::i18n::tr(
            "For the file types Kitab is set up for. File Explorer shows the new icons at once.",
        )
    } else if can {
        crate::i18n::tr(
            "For the file types Kitab is set up for. Some file managers show them only in a new window.",
        )
    } else if cfg!(target_os = "macos") {
        crate::i18n::tr("On a Mac the icons are part of the signed app, so they stay Classic.")
    } else if kitab_os::update::managed_by() == Some("Flatpak") {
        crate::i18n::tr("The icons of a Flatpak are part of its package, so they stay Classic.")
    } else {
        crate::i18n::tr(
            "The icons of the Microsoft Store version are part of its package, so they stay Classic.",
        )
    };
    let ws2 = ws.clone();
    let spot = super::DropAnchor::default();
    let picker = crate::kbd::stop_solid(div().id("icon-style"), st)
        .relative()
        .h(st.px(|m| m.control_height) + px(4.0))
        .pl(px(3.0))
        .pr(px(10.0))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .rounded(st.px(|m| m.control_radius))
        .bg(st.c(|c| c.raised))
        .shadow(st.well())
        .border_1()
        .border_color(st.c(|c| c.line))
        .text_size(st.px(|m| m.ui_text))
        .text_color(st.c(|c| c.text))
        .child(super::doc_icon_strip(style, 16, st))
        .child(crate::i18n::tr_any(style.name()).to_string())
        .child(
            svg()
                .path(crate::icons::icon("chevron-down"))
                .size(px(12.0))
                .flex_none()
                .text_color(st.c(|c| c.muted)),
        )
        .child(spot.probe())
        .when(can, |d| {
            d.cursor_pointer()
                .hover(|d| d.bg(st.raised_hover()))
                .on_click(move |e: &gpui::ClickEvent, window, cx| {
                    let at = spot.at(e);
                    let _ = ws2.update(cx, |ws, cx| ws.icon_style_menu(at, window, cx));
                })
        })
        .when(!can, |d| d.opacity(0.5));
    let well = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(12.0))
        .bg(st.c(|c| c.panel))
        .shadow(st.well())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(16.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(st.px(|m| m.ui_text))
                                .text_color(st.c(|c| c.text))
                                .child(crate::i18n::tr("Icon style")),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(st.c(|c| c.muted))
                                .child(subtitle),
                        ),
                )
                .child(picker),
        )
        .child(
            div()
                .flex()
                .justify_center()
                .child(super::doc_icon_strip(style, 48, st)),
        )
        .child(
            div()
                .flex()
                .justify_center()
                .items_start()
                .gap(px(8.0))
                .text_size(px(12.0))
                .text_color(st.c(|c| c.muted))
                .when(!can, |d| {
                    d.child(
                        svg()
                            .path(crate::icons::icon("info"))
                            .size(px(14.0))
                            .flex_none()
                            .mt(px(1.0))
                            .text_color(st.c(|c| c.muted)),
                    )
                })
                .child(note),
        );
    group("File icons", None, well, st)
}

/// Settings › File types › Thumbnails: Kitab draws Explorer's page previews.
fn thumbnails_switch(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    switch(
        "file-thumbnails",
        st.file_thumbnails,
        st,
        change(ws, |s: &mut Style| s.file_thumbnails = !s.file_thumbnails),
    )
}

pub(super) fn file_types(ws: &WeakEntity<Workspace>, info: &SystemInfo, st: &Style) -> AnyElement {
    // Flatpak and the Microsoft Store register Kitab's file types (and, on
    // Windows, its thumbnails) themselves when they install it.
    if let Some(by) = kitab_os::update::managed_by() {
        let store = by != "Flatpak";
        let (title, about) = if store {
            (
                crate::i18n::tr("The Microsoft Store set up Kitab's file types"),
                crate::i18n::tr(
                    "Explorer shows page thumbnails drawn by Kitab. To open PDFs and ebooks in Kitab by default, pick it in Default apps, or with Open with in File Explorer.",
                ),
            )
        } else {
            (
                crate::i18n::tr("Flatpak set up Kitab's file types"),
                crate::i18n::tr(
                    "To open PDFs and ebooks in Kitab by default, choose it in your system's Default Applications settings, or with Open With in your file manager.",
                ),
            )
        };
        let control = if store {
            button(
                "assoc-apps",
                "Open Default apps",
                false,
                st,
                act(ws, |ws, cx| ws.open_default_apps(cx)),
            )
        } else {
            div().into_any_element()
        };
        return div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .child(icon_style(ws, st))
            .child(group(
                "Default app",
                None,
                rows(vec![icon_row(Some("file"), title, about, control, st)]),
                st,
            ))
            // The package always brings the thumbnails; Kitab can still
            // decline to draw them (GitHub #97).
            .when(store, |d| {
                d.child(group(
                    "Thumbnails",
                    Some(crate::i18n::tr(
                        "Page previews of PDFs, books and Markdown in File Explorer, drawn by Kitab. Turn them off to see each file type's icon; previews Windows has already kept can stay until it clears them (Disk Cleanup › Thumbnails).",
                    )),
                    icon_row(
                        Some("image"),
                        crate::i18n::tr("File Explorer thumbnails"),
                        "",
                        thumbnails_switch(ws, st),
                        st,
                    ),
                    st,
                ))
            })
            .into_any_element();
    }
    let windows = cfg!(windows);
    let mut list = Vec::new();
    for (i, t) in FILE_TYPES.iter().enumerate() {
        let s = info.types.as_ref().and_then(|v| v.get(i)).copied();
        let exts = t
            .extensions
            .iter()
            .map(|e| format!(".{e}"))
            .collect::<Vec<_>>()
            .join("  ");
        // A type that isn't set up gets its own Set up; one set up but owned
        // by another app gets Make default (Windows asks in Default apps).
        let set_up: Click = {
            let ws = ws.clone();
            Box::new(move |_, cx| {
                let _ = ws.update(cx, |ws, cx| ws.set_up_type(i, cx));
            })
        };
        let control = match s {
            None => status("…", false, st),
            Some(s) if s.default == Some(true) => status(crate::i18n::tr("Default"), true, st),
            Some(s) if !s.registered => button(
                TYPE_IDS[i % TYPE_IDS.len()],
                crate::i18n::tr("Set up"),
                false,
                st,
                set_up,
            ),
            Some(s) if s.default.is_none() => status(crate::i18n::tr("Set up"), false, st),
            Some(_) => div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(status(crate::i18n::tr("Another app"), false, st))
                .child(button(
                    TYPE_IDS[i % TYPE_IDS.len()],
                    crate::i18n::tr("Make default"),
                    false,
                    st,
                    set_up,
                ))
                .into_any_element(),
        };
        list.push(icon_row(
            Some(type_icon(t)),
            t.description,
            &exts,
            control,
            st,
        ));
    }
    let defaults = !kitab_os::assoc::DEFAULTS_PAGE.is_empty();
    let actions = div()
        .flex()
        .flex_wrap()
        .gap(px(8.0))
        .child(button(
            "assoc-default",
            "Set up all…",
            false,
            st,
            act(ws, |ws, cx| ws.make_default(cx)),
        ))
        .when(defaults, |d| {
            d.child(button(
                "assoc-apps",
                "Open Default apps",
                false,
                st,
                act(ws, |ws, cx| ws.open_default_apps(cx)),
            ))
        })
        .child(button(
            "assoc-refresh",
            "Refresh",
            false,
            st,
            act(ws, |ws, cx| {
                ws.load_system_info(super::Section::FileTypes, cx)
            }),
        ));
    let note = if windows {
        crate::i18n::tr(
            "Kitab opens these files when you double-click them. Set up registers a type for your account (Set up all does every one); Windows then asks you to pick Kitab in Default apps.",
        )
    } else if cfg!(target_os = "macos") {
        crate::i18n::tr(
            "Kitab opens these files when you double-click them. Set up makes Kitab the default app for that type in Finder; Set up all does every one but plain text.",
        )
    } else {
        crate::i18n::tr(
            "Kitab opens these files when you double-click them. Set up adds Kitab to your apps if it isn't there and makes it the default for that type; Set up all does every one but plain text.",
        )
    };
    let thumbs = info.types.as_ref().map(|v| v.iter().any(|s| s.thumbnails));
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(icon_style(ws, st))
        .child(group(
            "Default app",
            Some(note),
            rows({
                list.push(actions.into_any_element());
                list
            }),
            st,
        ));
    // macOS has no Quick Look extension yet, so no thumbnails there.
    if !cfg!(target_os = "macos") {
        let (about, label) = if windows {
            (
                crate::i18n::tr(
                    "Page previews of PDFs, books and Markdown in File Explorer, drawn by Kitab. Make default turns them on. Turn them off to see each file type's icon; previews Windows has already kept can stay until it clears them (Disk Cleanup › Thumbnails).",
                ),
                crate::i18n::tr("File Explorer thumbnails"),
            )
        } else {
            (
                crate::i18n::tr(
                    "Page previews of PDFs, books and Markdown in your file manager, drawn by Kitab. Set up turns them on. Turn them off to see each file type's icon.",
                ),
                crate::i18n::tr("File manager thumbnails"),
            )
        };
        col = col.child(group(
            "Thumbnails",
            Some(about),
            icon_row(
                Some("image"),
                label,
                "",
                match thumbs {
                    None => status("…", false, st),
                    // Set up: Kitab draws them unless turned off here (GitHub #97).
                    Some(true) => thumbnails_switch(ws, st),
                    Some(false) => status(crate::i18n::tr("Off"), false, st),
                },
                st,
            ),
            st,
        ));
    }
    col = col.child(right_click_tools(ws, st));
    col.child(group(
        "Stop using Kitab for these files",
        None,
        icon_row(
            Some("trash"),
            "Remove Kitab's file types",
            if cfg!(target_os = "macos") {
                crate::i18n::tr(
                    "Hands PDFs, EPUBs and text back to Preview, Books and TextEdit. Your files are not touched.",
                )
            } else {
                crate::i18n::tr(
                    "Takes Kitab off the Open with lists and stops its thumbnails, for your account. Your files are not touched.",
                )
            },
            button(
                "assoc-remove",
                "Remove",
                true,
                st,
                act(ws, |ws, cx| ws.unregister_types(cx)),
            ),
            st,
        ),
        st,
    ))
    .into_any_element()
}

/// Settings › File types › Right-click tools: Kitab's tools in the file
/// manager's menu, or (Store build, Flatpak) a note that the package has them.
fn right_click_tools(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let windows = cfg!(windows);
    let about = if windows {
        crate::i18n::tr(
            "Right-click PDFs or pictures in File Explorer: Combine into one PDF, Make a PDF from pictures, Make a smaller copy, Export as Markdown or text. Kitab opens the tool with the files filled in.",
        )
    } else if cfg!(target_os = "macos") {
        crate::i18n::tr(
            "Right-click PDFs or pictures in Finder, under Quick Actions: Combine into one PDF, Make a PDF from pictures, Make a smaller copy, Export as Markdown or text.",
        )
    } else {
        crate::i18n::tr(
            "Right-click PDFs or pictures in Files, Dolphin, Nemo or Thunar: Combine into one PDF, Make a PDF from pictures, Make a smaller copy, Export as Markdown or text.",
        )
    };
    let control = if kitab_os::context_menu::manages_menu() {
        let on = st
            .context_menu
            .unwrap_or_else(kitab_os::context_menu::default_on);
        let ws = ws.clone();
        super::switch(
            "right-click-tools",
            on,
            st,
            Box::new(move |_, cx| {
                let _ = ws.update(cx, |ws, cx| ws.set_right_click_tools(!on, cx));
            }),
        )
    } else {
        status(crate::i18n::tr("On"), true, st)
    };
    let label = if windows {
        crate::i18n::tr("In File Explorer's right-click menu")
    } else if cfg!(target_os = "macos") {
        crate::i18n::tr("In Finder's Quick Actions")
    } else {
        crate::i18n::tr("In your file manager's right-click menu")
    };
    group(
        "Right-click tools",
        Some(about),
        icon_row(Some("pages"), label, "", control, st),
        st,
    )
}

// ── Advanced ─────────────────────────────────────────────────────────────

// ── Library ──────────────────────────────────────────────────────────────

const WATCH_IDS: [&str; 10] = [
    "watch-0", "watch-1", "watch-2", "watch-3", "watch-4", "watch-5", "watch-6", "watch-7",
    "watch-8", "watch-9",
];

pub(super) fn library(ws: &WeakEntity<Workspace>, info: &SystemInfo, st: &Style) -> AnyElement {
    let mut list = Vec::new();
    match info.watched.as_deref() {
        None => list.push(icon_row(Some("folder-open"), "Loading…", "", status("…", false, st), st)),
        Some([]) => list.push(icon_row(
            Some("folder-open"),
            "No watched folders",
            "Documents in a watched folder (and the folders inside it) join your library without being opened: they show in Home › All and can go in collections. Search covers each one after it has been opened once.",
            div().into_any_element(),
            st,
        )),
        Some(folders) => {
            for (i, f) in folders.iter().enumerate() {
                let path = f.clone();
                let asking = info.confirm_unwatch.as_ref() == Some(f);
                let ask: Click = {
                    let (ws, path) = (ws.clone(), path.clone());
                    Box::new(move |_, cx| {
                        let path = path.clone();
                        let _ = ws.update(cx, move |ws, cx| ws.ask_unwatch(Some(path), cx));
                    })
                };
                let cancel: Click = {
                    let ws = ws.clone();
                    Box::new(move |_, cx| {
                        let _ = ws.update(cx, |ws, cx| ws.ask_unwatch(None, cx));
                    })
                };
                let remove: Click = {
                    let (ws, path) = (ws.clone(), path.clone());
                    Box::new(move |_, cx| {
                        let path = path.clone();
                        let _ = ws.update(cx, move |ws, cx| ws.unwatch_folder(path, cx));
                    })
                };
                let name = f
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| f.display().to_string());
                if asking {
                    // Asked first: say what leaves and what stays.
                    list.push(icon_row(
                        Some("folder-open"),
                        &crate::i18n::trf("Stop watching {name}?", &[("name", &name)]),
                        crate::i18n::tr(
                            "Documents found only in this folder leave your library. Ones you've opened, favourites and documents in a collection stay. Nothing on disk is touched.",
                        ),
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(button("watch-cancel", "Cancel", false, st, cancel))
                            .child(button("watch-confirm", "Remove", true, st, remove))
                            .into_any_element(),
                        st,
                    ));
                } else {
                    list.push(icon_row(
                        Some("folder-open"),
                        &name,
                        &f.display().to_string(),
                        button(
                            WATCH_IDS[i % WATCH_IDS.len()],
                            crate::i18n::tr("Remove…"),
                            false,
                            st,
                            ask,
                        ),
                        st,
                    ));
                }
            }
        }
    }
    list.push(
        div()
            .flex()
            .gap(px(8.0))
            .child(button(
                "watch-add",
                "Add folder…",
                false,
                st,
                act(ws, |ws, cx| ws.watch_folder(cx)),
            ))
            .child(button(
                "watch-scan",
                "Look again now",
                false,
                st,
                act(ws, |ws, cx| ws.scan_watched_then(true, cx)),
            ))
            .into_any_element(),
    );
    div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(group(
            "Watched folders",
            Some("Kitab looks in these folders when it starts and when you ask. Nothing is moved or changed. Removing a folder takes the documents found only there out of your library; ones you've opened stay."),
            rows(list),
            st,
        ))
        .into_any_element()
}

// ── Signing ──────────────────────────────────────────────────────────────

const TRUST_IDS: [&str; 12] = [
    "trust-0", "trust-1", "trust-2", "trust-3", "trust-4", "trust-5", "trust-6", "trust-7",
    "trust-8", "trust-9", "trust-10", "trust-11",
];

pub(super) fn signing(ws: &WeakEntity<Workspace>, info: &SystemInfo, st: &Style) -> AnyElement {
    let mut list = Vec::new();
    match info.trusted.as_deref() {
        None => list.push(icon_row(Some("shield"), "Loading…", "", status("…", false, st), st)),
        Some([]) => list.push(icon_row(
            Some("shield"),
            "No trusted certificates",
            "A signature from a certificate you don't trust shows as \"signer not trusted\". Add your organisation's root certificate, or the signer's own, to trust it.",
            div().into_any_element(),
            st,
        )),
        Some(certs) => {
            for (i, c) in certs.iter().enumerate() {
                let path = c.path.clone();
                let ws = ws.clone();
                let remove: Click = Box::new(move |_, cx| {
                    let path = path.clone();
                    let _ = ws.update(cx, move |ws, cx| ws.untrust_cert(path, cx));
                });
                let short: String = c.fingerprint.chars().take(23).collect();
                list.push(icon_row(
                    Some("shield"),
                    &c.subject,
                    &format!("SHA-256 {short}…"),
                    button(TRUST_IDS[i % TRUST_IDS.len()], "Remove", true, st, remove),
                    st,
                ));
            }
        }
    }
    list.push(
        div()
            .flex()
            .gap(px(8.0))
            .child(button(
                "trust-add",
                "Add certificate…",
                false,
                st,
                act(ws, |ws, cx| ws.add_trusted_cert(cx)),
            ))
            .into_any_element(),
    );
    div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(group(
            "Trusted certificates",
            Some("Kitab checks every signature on your computer: the signed bytes, the signature, and whether the signer's certificate leads to one you trust here. It never asks the internet."),
            rows(list),
            st,
        ))
        .into_any_element()
}

pub(super) fn advanced(ws: &WeakEntity<Workspace>, info: &SystemInfo, st: &Style) -> AnyElement {
    let db_body = match info.db_size {
        Some(b) => crate::i18n::trf(
            "Compacts the file that holds your library, marks and bookmarks. It takes {size} now.",
            &[("size", &crate::reader::human_size(b))],
        ),
        None => crate::i18n::tr("Compacts the file that holds your library, marks and bookmarks.")
            .to_string(),
    };
    let clear_control = if info.confirm_clear {
        div()
            .flex()
            .gap(px(8.0))
            .child(button(
                "history-cancel",
                "Cancel",
                false,
                st,
                act(ws, |ws, cx| ws.ask_clear_history(false, cx)),
            ))
            .child(button(
                "history-confirm",
                "Clear history",
                true,
                st,
                act(ws, |ws, cx| ws.clear_history(cx)),
            ))
            .into_any_element()
    } else {
        button(
            "history-clear",
            "Clear…",
            false,
            st,
            act(ws, |ws, cx| ws.ask_clear_history(true, cx)),
        )
    };
    let reset_control = if info.confirm_reset {
        div()
            .flex()
            .gap(px(8.0))
            .child(button(
                "reset-cancel",
                "Cancel",
                false,
                st,
                act(ws, |ws, cx| ws.ask_restore_defaults(false, cx)),
            ))
            .child(button(
                "reset-confirm",
                "Restore defaults",
                true,
                st,
                act(ws, |ws, cx| ws.restore_defaults(cx)),
            ))
            .into_any_element()
    } else {
        button(
            "reset-ask",
            "Restore…",
            false,
            st,
            act(ws, |ws, cx| ws.ask_restore_defaults(true, cx)),
        )
    };
    let folder = kitab_os::data_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| crate::i18n::tr("Not available").into());
    div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(group(
            "Memory",
            None,
            icon_row(
                Some("memory"),
                "Clear cached pages",
                "Frees the memory held by rendered pages, fonts and images. Pages render again as you read.",
                button("cache-clear", "Clear", false, st, act(ws, |ws, cx| ws.clear_caches(cx))),
                st,
            ),
            st,
        ))
        .child(group(
            "Welcome guide",
            None,
            icon_row(
                Some("book"),
                "Welcome to Kitab",
                "The four-page guide a new Home offers. Opens it in a tab.",
                button(
                    "welcome-open",
                    "Open",
                    false,
                    st,
                    act(ws, |ws, cx| ws.open_welcome_later(cx)),
                ),
                st,
            ),
            st,
        ))
        .child(group(
            "Settings",
            None,
            icon_row(
                Some("refresh"),
                "Restore default settings",
                if info.confirm_reset {
                    crate::i18n::tr(
                        "Put every setting back the way Kitab comes? Your library, marks, bookmarks and open tabs stay.",
                    )
                } else {
                    crate::i18n::tr(
                        "Theme, layout, reading and every other setting go back to how Kitab comes. Your library, marks and bookmarks stay.",
                    )
                },
                reset_control,
                st,
            ),
            st,
        ))
        .child(group(
            "History",
            None,
            icon_row(
                Some("history"),
                "Clear reading history",
                if info.confirm_clear {
                    crate::i18n::tr(
                        "Forget Recent files, reading positions and closed tabs? This can't be undone.",
                    )
                } else {
                    crate::i18n::tr(
                        "Forgets Recent files, reading positions and closed tabs. Your marks, bookmarks and open tabs stay.",
                    )
                },
                clear_control,
                st,
            ),
            st,
        ))
        .child(saved_passwords(ws, st))
        .child(command_line(ws, info, st))
        .child(backup_group(ws, info, st))
        .child(group(
            "Library database",
            None,
            rows(vec![
                icon_row(
                    Some("database"),
                    "Optimize the database",
                    &db_body,
                    button("db-optimize", "Optimize", false, st, act(ws, |ws, cx| ws.optimize_db(cx))),
                    st,
                ),
                icon_row(
                    Some("folder-open"),
                    "Data folder",
                    &folder,
                    button("data-open", "Show", false, st, act(ws, |ws, cx| ws.open_data_folder(cx))),
                    st,
                ),
            ]),
            st,
        ))
        .into_any_element()
}

/// Advanced › Passwords (GitHub #222): what "Remember password" kept.
fn saved_passwords(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let n = st.saved_passwords.len();
    let body = match n {
        0 => crate::i18n::tr(
            "None. Tick Remember password when a locked PDF asks for one, and your system's password store keeps it.",
        )
        .to_string(),
        1 => crate::i18n::tr("1 locked PDF opens without asking. Your system's password store keeps its password.")
            .to_string(),
        n => crate::i18n::trf(
            "{n} locked PDFs open without asking. Your system's password store keeps their passwords.",
            &[("n", &n.to_string())],
        ),
    };
    let control = if n == 0 {
        div().into_any_element()
    } else {
        button(
            "passwords-forget",
            "Forget all",
            false,
            st,
            act(ws, |ws, cx| ws.forget_passwords(cx)),
        )
    };
    group(
        "Passwords",
        None,
        icon_row(Some("lock"), "Saved passwords", &body, control, st),
        st,
    )
}

/// Advanced › Backup (GitHub #40): Kitab's data in one file, and back.
fn backup_group(ws: &WeakEntity<Workspace>, info: &SystemInfo, st: &Style) -> AnyElement {
    let busy = info.backup_busy;
    let restore_row = match &info.restore_ready {
        Some(r) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
            let days = (now - r.created_ms).max(0) / 86_400_000;
            let when = match days {
                0 => crate::i18n::tr("today").to_string(),
                1 => crate::i18n::tr("yesterday").to_string(),
                n => crate::i18n::trf("{n} days ago", &[("n", &n.to_string())]),
            };
            let docs = if r.documents == 1 {
                crate::i18n::tr("1 document").to_string()
            } else {
                crate::i18n::trf("{n} documents", &[("n", &r.documents.to_string())])
            };
            let body = if r.moved_home {
                crate::i18n::trf(
                    "A backup made {when} by Kitab {version}, with {docs}. Paths in your old home folder now point to this one. It replaces your settings and library when Kitab next opens; the current ones are kept in the data folder under before-restore.",
                    &[("when", &when), ("version", &r.version), ("docs", &docs)],
                )
            } else {
                crate::i18n::trf(
                    "A backup made {when} by Kitab {version}, with {docs}. It replaces your settings and library when Kitab next opens; the current ones are kept in the data folder under before-restore.",
                    &[("when", &when), ("version", &r.version), ("docs", &docs)],
                )
            };
            icon_row(
                Some("history"),
                "Restore is ready",
                &body,
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(button(
                        "restore-cancel",
                        "Cancel",
                        false,
                        st,
                        act(ws, |ws, cx| ws.cancel_restore(cx)),
                    ))
                    .child(button(
                        "restore-quit",
                        "Quit now",
                        false,
                        st,
                        act(ws, |ws, cx| ws.quit_for_restore(cx)),
                    ))
                    .into_any_element(),
                st,
            )
        }
        None => icon_row(
            Some("history"),
            "Restore from a backup",
            "Bring back the settings and library from a backup file. It replaces what's here the next time Kitab opens.",
            button(
                "restore-pick",
                "Restore…",
                false,
                st,
                act(ws, |ws, cx| ws.restore_backup(cx)),
            ),
            st,
        ),
    };
    group(
        "Backup",
        Some("Keep a copy somewhere safe, for after you reinstall or move to a new computer."),
        rows(vec![
            icon_row(
                Some("download"),
                "Back up Kitab",
                "Your settings, shortcuts, library, collections, reading places, bookmarks, notes and trusted certificates, in one file. Your documents themselves aren't in it.",
                button(
                    "backup-make",
                    if busy {
                        crate::i18n::tr("Working…")
                    } else {
                        crate::i18n::tr("Back up…")
                    },
                    false,
                    st,
                    act(ws, |ws, cx| ws.back_up(cx)),
                ),
                st,
            ),
            restore_row,
        ]),
        st,
    )
}

/// Advanced › Command line: the `kitab` command for terminals and AI agents.
fn command_line(ws: &WeakEntity<Workspace>, info: &SystemInfo, st: &Style) -> AnyElement {
    use crate::i18n::tr;
    let title = tr("The kitab command");
    // Until the status has loaded (a moment after Advanced opens).
    let loading = || div().into_any_element();
    let row = if cfg!(windows) && kitab_os::packaged() {
        icon_row(
            Some("code"),
            title,
            tr("The Microsoft Store installs it. Open a new terminal and type kitab --help."),
            div().into_any_element(),
            st,
        )
    } else if cfg!(windows) {
        match info.cli {
            None => icon_row(
                Some("code"),
                tr("Add the kitab command to the terminal"),
                "",
                loading(),
                st,
            ),
            Some(c) if !c.available => icon_row(
                Some("code"),
                title,
                tr(
                    "This copy of Kitab has no bin\\kitab.exe, so there is nothing to add. The installer includes it.",
                ),
                div().into_any_element(),
                st,
            ),
            Some(c) => icon_row(
                Some("code"),
                tr("Add the kitab command to the terminal"),
                tr("Puts Kitab's bin folder on your PATH. Terminals opened after this find kitab."),
                switch("cli-path", c.on_path, st, cli_toggle(ws, !c.on_path)),
                st,
            ),
        }
    } else if cfg!(target_os = "macos") {
        match info.cli {
            None => icon_row(Some("code"), title, "", loading(), st),
            Some(c) if c.on_path => icon_row(
                Some("code"),
                title,
                tr("Installed as ~/.local/bin/kitab. That folder must be on your PATH."),
                button("cli-remove", tr("Remove"), false, st, cli_toggle(ws, false)),
                st,
            ),
            Some(_) => icon_row(
                Some("code"),
                title,
                tr("Links ~/.local/bin/kitab to Kitab. That folder must be on your PATH."),
                button(
                    "cli-install",
                    tr("Install the kitab command"),
                    false,
                    st,
                    cli_toggle(ws, true),
                ),
                st,
            ),
        }
    } else {
        icon_row(
            Some("code"),
            title,
            tr(
                "The Kitab package installs kitab in /usr/bin. With the Flatpak, type flatpak run dev.t21.kitab and then the command.",
            ),
            div().into_any_element(),
            st,
        )
    };
    group(
        "Command line",
        Some(
            "Lets you and AI agents use Kitab from a terminal: kitab markdown report.pdf, kitab merge a.pdf b.pdf -o both.pdf. Run kitab --help for everything it does.",
        ),
        row,
        st,
    )
}

/// Put the `kitab` command on PATH (`on`) or take it off, from a click.
fn cli_toggle(ws: &WeakEntity<Workspace>, on: bool) -> Click {
    let ws = ws.clone();
    Box::new(move |_, cx| {
        let _ = ws.update(cx, |ws, cx| ws.set_cli_on_path(on, cx));
    })
}

// ── About ────────────────────────────────────────────────────────────────

pub(super) fn about(ws: &WeakEntity<Workspace>, info: &SystemInfo, st: &Style) -> AnyElement {
    let version = crate::shell::VERSION;
    let (line, control) = match &info.update {
        UpdateState::Idle => (
            crate::i18n::trf("You have version {version}.", &[("version", version)]),
            button(
                "update-check",
                "Check now",
                false,
                st,
                act(ws, |ws, cx| ws.check_for_updates(true, cx)),
            ),
        ),
        UpdateState::Checking => (
            crate::i18n::tr("Checking…").to_string(),
            status(crate::i18n::tr("Checking"), false, st),
        ),
        UpdateState::UpToDate => (
            crate::i18n::trf(
                "Kitab {version} is the latest version.",
                &[("version", version)],
            ),
            button(
                "update-check",
                "Check again",
                false,
                st,
                act(ws, |ws, cx| ws.check_for_updates(true, cx)),
            ),
        ),
        UpdateState::Available(r) if kitab_os::install::supported().is_some() => (
            crate::i18n::trf(
                "Kitab {new} is available. You have {version}.",
                &[("new", &r.version), ("version", version)],
            ),
            button(
                "update-install",
                "Install",
                false,
                st,
                act(ws, |ws, cx| ws.install_update(cx)),
            ),
        ),
        UpdateState::Available(r) if kitab_os::update::package_command().is_some() => (
            crate::i18n::trf(
                "Kitab {new} is available. You have {version}. Quit Kitab, then run {cmd} in a terminal.",
                &[
                    ("new", &r.version),
                    ("version", version),
                    (
                        "cmd",
                        kitab_os::update::package_command().unwrap_or_default(),
                    ),
                ],
            ),
            button(
                "update-scoop",
                "Copy command",
                false,
                st,
                act(ws, |ws, cx| ws.copy_scoop_update(cx)),
            ),
        ),
        UpdateState::Available(r) => (
            crate::i18n::trf(
                "Kitab {new} is available. You have {version}.",
                &[("new", &r.version), ("version", version)],
            ),
            button(
                "update-view",
                "View update",
                false,
                st,
                // The release page in the browser: no dialog over Settings.
                act(ws, |ws, cx| ws.open_release_page(cx)),
            ),
        ),
        UpdateState::Downloading(r) => (
            crate::i18n::trf("Downloading Kitab {version}…", &[("version", &r.version)]),
            status(crate::i18n::tr("Downloading"), false, st),
        ),
        UpdateState::Ready(r) => (
            crate::i18n::trf(
                "Kitab {version} is ready. It installs when Kitab quits, or restart now.",
                &[("version", &r.version)],
            ),
            button(
                "update-restart",
                "Restart now",
                false,
                st,
                act_window(ws, |ws, window, cx| ws.restart_to_update(window, cx)),
            ),
        ),
        UpdateState::Failed(e) => (
            crate::i18n::tr_any(e).to_string(),
            button(
                "update-check",
                "Try again",
                false,
                st,
                act(ws, |ws, cx| ws.check_for_updates(true, cx)),
            ),
        ),
    };
    let link = |id: &'static str,
                glyph: &'static str,
                title: &'static str,
                body: &'static str,
                url: String| {
        // The whole row is the link; the arrow says it opens in the browser.
        crate::kbd::stop_solid(div().id(id), st)
            .rounded(px(12.0))
            .cursor_pointer()
            .hover(|d| d.opacity(0.8))
            .tip(url.clone())
            .on_click(move |_, _, cx| cx.open_url(&url))
            .child(icon_row(
                Some(glyph),
                title,
                body,
                gpui::svg()
                    .path(crate::icons::icon("external"))
                    .flex_none()
                    .size(px(16.0))
                    .text_color(st.c(|c| c.muted))
                    .into_any_element(),
                st,
            ))
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(20.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(st.c(|c| c.text))
                        .child("Kitab Reader"),
                )
                .child(
                    div()
                        .id("about-version")
                        .text_size(px(12.5))
                        .text_color(st.c(|c| c.muted))
                        .tip(crate::i18n::tr("The version you're running"))
                        .child(crate::i18n::trf("Version {version}", &[("version", version)])),
                )
                .child(
                    div()
                        .pt(px(4.0))
                        .text_size(px(12.5))
                        .text_color(st.c(|c| c.muted))
                        .child(crate::i18n::tr(
                            "Your library has a fast lane now. Rust underneath, a calm page on top. Free software by t21.",
                        )),
                ),
        )
        .when_some(kitab_os::update::managed_by(), |d, by| {
            d.child(group(
                "Updates",
                None,
                rows(vec![icon_row(
                    Some("download"),
                    &crate::i18n::trf("Updates come through {by}", &[("by", by)]),
                    kitab_os::update::managed_hint(by),
                    div().into_any_element(),
                    st,
                )]),
                st,
            ))
        })
        .when(kitab_os::update::managed_by().is_none(), |d| d.child(group(
            "Updates",
            None,
            rows(vec![
                icon_row(Some("download"), "Check for updates", &line, control, st),
                icon_row(
                    Some("refresh"),
                    "Check on start-up",
                    "Shortly after Kitab opens, and every six hours, it asks GitHub for the latest version number. Nothing about you or your files is sent.",
                    switch(
                        "update-auto",
                        st.update_check,
                        st,
                        change(ws, |s: &mut Style| s.update_check = !s.update_check),
                    ),
                    st,
                ),
            ]
            .into_iter()
            .chain(kitab_os::install::supported().map(|method| {
                icon_row(
                    Some("shield"),
                    "Install updates automatically",
                    auto_update_hint(&method),
                    switch(
                        "update-install-auto",
                        st.auto_update,
                        st,
                        act(ws, |ws, cx| ws.toggle_auto_update(cx)),
                    ),
                    st,
                )
            }))
            .collect()),
            st,
        )))
        .child(group(
            "Links",
            None,
            rows(vec![
                link("about-guide", "book", "Guide", "kitab.t21.dev/docs", kitab_os::update::DOCS.to_string()),
                link("about-repo", "brand/github", "Source code", "github.com/t21dev/kitab", REPO.to_string()),
                link("about-changes", "history", "What's new", "The changelog for every version.", format!("{REPO}/blob/main/CHANGELOG.md")),
                link("about-issue", "brand/github", "Report a problem", "Opens a new issue on GitHub.", kitab_os::update::NEW_ISSUE.to_string()),
                link("about-support", "heart", "Support Kitab", "Kitab is free. Patreon helps pay for code signing and app store fees.", kitab_os::update::SUPPORT.to_string()),
                link("about-privacy", "shield", "Privacy policy", "No telemetry; your files stay on your computer.", format!("{REPO}/blob/main/PRIVACY.md")),
                link("about-licence", "scale", "Licence", "GNU Affero General Public License 3.0 or later.", format!("{REPO}/blob/main/LICENSE")),
                link("about-notice", "file", "Third-party notices", "MuPDF, GPUI, fonts and the other parts Kitab is built from.", format!("{REPO}/blob/main/NOTICE")),
            ]),
            st,
        ))
        .into_any_element()
}

/// What Install updates automatically does here, for its row.
fn auto_update_hint(method: &kitab_os::install::Method) -> &'static str {
    use kitab_os::install::Method;
    match method {
        Method::WindowsSetup { .. } => crate::i18n::tr(
            "When a check finds a new version, Kitab downloads it, checks it and installs it when you quit. Windows asks for administrator permission then.",
        ),
        Method::WindowsPortable { .. } => crate::i18n::tr(
            "When a check finds a new version, Kitab downloads it, checks it and puts it in this folder when you quit. Your data folder stays as it is.",
        ),
        Method::MacBundle { .. } | Method::AppImage { .. } => crate::i18n::tr(
            "When a check finds a new version, Kitab downloads it, checks it and installs it when you quit.",
        ),
    }
}
