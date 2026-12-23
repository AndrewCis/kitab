// SPDX-License-Identifier: AGPL-3.0-or-later

//! The workspace's side of Settings › File types, Advanced and About: file
//! association status, cache and history clearing, database upkeep, and the
//! update check with its title-bar pill and dialog. Everything that touches
//! the disk, the registry or the network runs off the UI thread.

use super::Workspace;
use super::tools_ui::dialog_button;
use crate::icons::icon;
use crate::settings_view::{Section, UpdateState};
use crate::style::Style;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, AppContext, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
    svg,
};
use kitab_os::update::{self, NoteBlock};
use std::time::Duration;

/// The running version (the workspace's one version, AGENTS.md).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The first automatic check waits this long after start-up (AGENTS.md rule 1:
/// nothing extra on the start-up path).
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(10);
/// Then once every six hours while Kitab stays open.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// Every window's open documents: their places were cleared, so they
/// aren't written back until they're read on (GitHub #155).
fn forget_places(cx: &mut Context<Workspace>) {
    // After this update: the window asking is in the middle of one.
    cx.defer(|cx| {
        for window in cx.windows() {
            let Some(window) = window.downcast::<Workspace>() else {
                continue;
            };
            let _ = window.update(cx, |ws, _, cx| {
                for tab in ws.tabs.clone() {
                    tab.update(cx, |r, _| r.history_cleared());
                }
            });
        }
    });
}

impl Workspace {
    // ── settings pages ──

    /// Load what File types and Advanced show (registry, database size) when
    /// one of them opens.
    pub(crate) fn load_system_info(&mut self, section: Section, cx: &mut Context<Self>) {
        match section {
            Section::FileTypes => {
                cx.spawn(async move |this, cx| {
                    let status = cx
                        .background_spawn(async { kitab_os::assoc::status() })
                        .await;
                    let _ = this.update(cx, |ws, cx| {
                        ws.system.types = Some(status);
                        cx.notify();
                    });
                })
                .detach();
            }
            Section::Advanced => {
                self.load_db_size(cx);
                self.load_cli_status(cx);
            }
            Section::Signing => self.load_trusted(cx),
            Section::Library => self.load_watched(cx),
            _ => {}
        }
    }

    fn load_watched(&mut self, cx: &mut Context<Self>) {
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_spawn(async move { library.watched_folders() })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.system.watched = Some(list);
                cx.notify();
            });
        })
        .detach();
    }

    /// Library › Add folder…: watch a folder and look in it now.
    pub(crate) fn watch_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::i18n::tr("Watch").into()),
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
            let name = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| dir.display().to_string());
            let _ = this.update(cx, |ws, cx| {
                ws.shelves.scanning = true;
                ws.toast(
                    crate::i18n::trf("Looking in {name}…", &[("name", &name)]),
                    false,
                    None,
                    cx,
                );
                cx.notify();
            });
            let added = cx
                .background_spawn(async move {
                    library.watch_folder(&dir);
                    library.scan_watched()
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.shelves.scanning = false;
                let msg = match added {
                    0 => crate::i18n::trf("Watching {name}: no new documents.", &[("name", &name)]),
                    1 => crate::i18n::trf(
                        "Watching {name}: 1 new document, on Home under All.",
                        &[("name", &name)],
                    ),
                    n => crate::i18n::trf(
                        "Watching {name}: {n} new documents, on Home under All.",
                        &[("name", &name), ("n", &n.to_string())],
                    ),
                };
                ws.toast(msg, false, None, cx);
                ws.load_watched(cx);
                ws.refresh_shelves(cx);
            });
        })
        .detach();
    }

    /// Ask before removing a watched folder (`None` cancels).
    pub(crate) fn ask_unwatch(&mut self, path: Option<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.system.confirm_unwatch = path;
        cx.notify();
    }

    pub(crate) fn unwatch_folder(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        self.system.confirm_unwatch = None;
        let library = self.library.clone();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        cx.spawn(async move |this, cx| {
            let gone = cx
                .background_spawn(async move { library.unwatch_folder(&path) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                let msg = match gone {
                    0 => crate::i18n::trf(
                        "Stopped watching {name}: no documents left your library.",
                        &[("name", &name)],
                    ),
                    1 => crate::i18n::trf(
                        "Stopped watching {name}: 1 document left your library.",
                        &[("name", &name)],
                    ),
                    n => crate::i18n::trf(
                        "Stopped watching {name}: {n} documents left your library.",
                        &[("name", &name), ("n", &n.to_string())],
                    ),
                };
                ws.toast(msg, false, None, cx);
                ws.load_watched(cx);
                ws.refresh_shelves(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn load_trusted(&mut self, cx: &mut Context<Self>) {
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_spawn(async move { engine.trusted_certs() })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.system.trusted = Some(list);
                cx.notify();
            });
        })
        .detach();
    }

    /// The trust list changed: list it again, and verify every open tab's
    /// signatures again.
    fn trust_changed(&mut self, cx: &mut Context<Self>) {
        self.load_trusted(cx);
        for tab in self.tabs.clone() {
            tab.update(cx, |r, cx| r.check_signatures(cx));
        }
    }

    /// Signing › Add certificate…: pick PEM or DER files and trust them.
    pub(crate) fn add_trusted_cert(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(crate::i18n::tr("Trust").into()),
        });
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            // The picker couldn't open (Linux without a desktop portal): say so.
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(paths))) = picked else {
                return;
            };
            let result = cx
                .background_spawn(async move {
                    let mut added = Vec::new();
                    for p in paths {
                        added.extend(engine.trust_cert(&p)?);
                    }
                    Ok::<_, String>(added)
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                match result {
                    Ok(added) if added.len() == 1 => ws.toast(
                        crate::i18n::trf("Trusted {name}.", &[("name", &added[0])]),
                        false,
                        None,
                        cx,
                    ),
                    Ok(added) => ws.toast(
                        crate::i18n::trf(
                            "Trusted {n} certificates.",
                            &[("n", &added.len().to_string())],
                        ),
                        false,
                        None,
                        cx,
                    ),
                    Err(e) => ws.toast(
                        crate::i18n::trf("Couldn't trust it: {error}", &[("error", &e)]),
                        true,
                        None,
                        cx,
                    ),
                }
                ws.trust_changed(cx);
            });
        })
        .detach();
    }

    /// Signing › Remove: stop trusting one certificate.
    pub(crate) fn untrust_cert(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { engine.untrust_cert(&path) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if let Err(e) = r {
                    ws.toast(
                        crate::i18n::trf("Couldn't remove it: {error}", &[("error", &e)]),
                        true,
                        None,
                        cx,
                    );
                }
                ws.trust_changed(cx);
            });
        })
        .detach();
    }

    fn load_db_size(&mut self, cx: &mut Context<Self>) {
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let size = cx
                .background_spawn(async move { library.size_bytes() })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.system.db_size = size;
                cx.notify();
            });
        })
        .detach();
    }

    /// Advanced › Command line: whether this install has the `kitab`
    /// command and whether terminals find it (a file check and a registry
    /// read, off the UI thread).
    fn load_cli_status(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_spawn(async {
                    crate::settings_view::CliStatus {
                        available: kitab_os::cli_path::cli_exe().is_some(),
                        on_path: kitab_os::cli_path::cli_on_path(),
                    }
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.system.cli = Some(status);
                cx.notify();
            });
        })
        .detach();
    }

    /// File types › Right-click tools: add Kitab's tools to the file
    /// manager's menu, or take them off (off the UI thread).
    pub(crate) fn set_right_click_tools(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change_style(&|s: &mut crate::style::Style| s.context_menu = Some(on), cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { kitab_os::context_menu::sync(on) })
                .await;
            let _ = this.update(cx, |ws, cx| match result {
                Ok(()) if on => ws.toast(
                    crate::i18n::tr("Kitab's tools are in the right-click menu."),
                    false,
                    None,
                    cx,
                ),
                Ok(()) => ws.toast(
                    crate::i18n::tr("Kitab's tools are off the right-click menu."),
                    false,
                    None,
                    cx,
                ),
                Err(e) => {
                    log::warn!("right-click tools: {e}");
                    ws.toast(
                        crate::i18n::tr("Couldn't change the right-click menu."),
                        true,
                        None,
                        cx,
                    )
                }
            });
        })
        .detach();
    }

    /// Advanced › Command line: put the `kitab` command on the user's PATH
    /// or take it off, then show where it stands now.
    pub(crate) fn set_cli_on_path(&mut self, on: bool, cx: &mut Context<Self>) {
        // The switch moves at once; the status read afterwards confirms it.
        if let Some(c) = self.system.cli.as_mut() {
            c.on_path = on;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { kitab_os::cli_path::set_cli_on_path(on) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                match result {
                    Ok(()) if on => ws.toast(
                        crate::i18n::tr("The kitab command is on. Open a new terminal to use it."),
                        false,
                        None,
                        cx,
                    ),
                    Ok(()) => ws.toast(
                        crate::i18n::tr("The kitab command is off."),
                        false,
                        None,
                        cx,
                    ),
                    Err(e) => {
                        log::warn!("kitab command on PATH: {e}");
                        ws.toast(
                            crate::i18n::tr("Couldn't change the kitab command."),
                            true,
                            None,
                            cx,
                        )
                    }
                }
                ws.load_cli_status(cx);
            });
        })
        .detach();
    }

    /// File types › Icon style: remember it, and give the file types already
    /// set up its icons (off the UI thread).
    pub(crate) fn set_doc_icons(
        &mut self,
        style: kitab_os::assoc::IconStyle,
        cx: &mut Context<Self>,
    ) {
        self.change_style(&move |s: &mut Style| s.doc_icons = style, cx);
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { kitab_os::assoc::set_icon_style(style) })
                .await;
            if let Err(e) = r {
                let _ = this.update(cx, |ws, cx| {
                    ws.toast(
                        crate::i18n::trf(
                            "Couldn't change the file icons: {error}",
                            &[("error", &e)],
                        ),
                        true,
                        None,
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    /// File types › Set up (one row): register that format only, then show
    /// the system's default-apps page so the user can pick Kitab for it.
    pub(crate) fn set_up_type(&mut self, index: usize, cx: &mut Context<Self>) {
        let name = kitab_os::assoc::FILE_TYPES
            .get(index)
            .map_or("file", |t| t.description);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let r = kitab_os::assoc::register_one(index);
                    (r, kitab_os::assoc::status())
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                let (r, status) = result;
                ws.system.types = Some(status);
                match r {
                    Ok(()) => {
                        ws.open_default_apps(cx);
                        let name = crate::i18n::tr_any(name);
                        let msg = if kitab_os::assoc::DEFAULTS_PAGE.is_empty() {
                            crate::i18n::trf("Kitab is set up for {name}s.", &[("name", name)])
                        } else {
                            crate::i18n::trf(
                                "Kitab is set up for {name}s. Pick Kitab for it in Default apps.",
                                &[("name", name)],
                            )
                        };
                        ws.toast(msg, false, None, cx);
                    }
                    Err(e) => ws.toast(
                        crate::i18n::trf(
                            "Couldn't set up {name}s: {error}",
                            &[("name", crate::i18n::tr_any(name)), ("error", &e)],
                        ),
                        true,
                        None,
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /// File types › Remove: take Kitab's file types and thumbnails off this
    /// account.
    pub(crate) fn unregister_types(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_spawn(async {
                    kitab_os::assoc::unregister();
                    kitab_os::assoc::status()
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.system.types = Some(status);
                ws.toast(
                    crate::i18n::tr("Kitab no longer opens these files."),
                    false,
                    None,
                    cx,
                );
            });
        })
        .detach();
    }

    /// File types › Default apps: the system's page.
    pub(crate) fn open_default_apps(&mut self, cx: &mut Context<Self>) {
        let page = kitab_os::assoc::defaults_page();
        if !page.is_empty() {
            cx.open_url(page);
        }
    }

    /// The window went to the background: if it's still there in a little
    /// while, MuPDF trims its cache (decoded fonts and images), which costs
    /// nothing you can see, and hidden tabs keep only small stand-ins of
    /// their pages. The tabs showing keep theirs, so nothing redraws later.
    pub(crate) fn release_when_idle(&mut self, cx: &mut Context<Self>) {
        const AFTER: std::time::Duration = std::time::Duration::from_secs(20);
        self.after(AFTER, cx, |ws, cx| {
            if ws.window_active {
                return;
            }
            // MuPDF's store, and the sharp pages of the tab left last (it
            // keeps a small stand-in of them). The tabs showing keep their
            // rendered pages, so coming back to the window never redraws
            // them (that showed as flicker).
            let shown = ws.shown_tab;
            let split = ws.tools.split.clone();
            for t in ws.tabs.clone() {
                if Some(t.entity_id()) != shown && split.as_ref() != Some(&t) {
                    t.update(cx, |r, cx| r.park(false, cx));
                }
            }
            let engine = ws.engine.clone();
            cx.background_spawn(async move { engine.shrink_caches() })
                .detach();
        });
    }

    /// Advanced › Clear cached pages: every tab's rendered pages, and the
    /// engine's decoded fonts and images. Visible pages render again.
    pub(crate) fn clear_caches(&mut self, cx: &mut Context<Self>) {
        for tab in self.tabs.clone() {
            tab.update(cx, |r, cx| r.drop_cached_pages(cx));
        }
        self.home.drop_covers();
        let engine = self.engine.clone();
        cx.background_spawn(async move { engine.shrink_caches() })
            .detach();
        self.toast(crate::i18n::tr("Cached pages cleared."), false, None, cx);
    }

    /// Advanced › Clear reading history, after the row's confirmation.
    pub(crate) fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.system.confirm_clear = false;
        self.closed.clear();
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let ok = cx
                .background_spawn(async move { library.clear_history() })
                .await;
            let _ = this.update(cx, |ws, cx| {
                if ok {
                    forget_places(cx);
                    ws.refresh_recent(cx);
                    ws.toast(crate::i18n::tr("Reading history cleared."), false, None, cx);
                } else {
                    ws.toast(
                        crate::i18n::tr("Couldn't clear the history."),
                        true,
                        None,
                        cx,
                    );
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn ask_restore_defaults(&mut self, ask: bool, cx: &mut Context<Self>) {
        self.system.confirm_reset = ask;
        cx.notify();
    }

    /// Advanced › Restore default settings: every setting as Kitab comes,
    /// saved at once. The library, marks and tabs aren't settings and stay.
    pub(crate) fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        if self.themes.is_empty() {
            self.reload_themes();
        }
        let defaults = crate::settings::Settings::default();
        let theme = self.themes.iter().find(|t| t.id == defaults.theme).cloned();
        self.change_style(
            &move |st: &mut Style| {
                let theme = theme.clone().unwrap_or_else(|| st.base_theme().clone());
                // Not a setting: which passwords the system's store holds.
                let saved = st.saved_passwords.clone();
                *st = Style::from_settings(theme, &defaults);
                st.saved_passwords = saved;
            },
            cx,
        );
        self.system.confirm_reset = false;
        self.focus_sidebar = false;
        self.toast(
            crate::i18n::tr("Settings are back to their defaults."),
            false,
            None,
            cx,
        );
        cx.notify();
    }

    /// Settings › Reading › Private reading. Turning it on says what it
    /// does first, and only goes ahead on the user's yes; turning it off is
    /// immediate.
    pub(crate) fn toggle_private(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if Style::get(cx).private {
            self.change_style(&|s: &mut Style| s.private = false, cx);
            self.toast(
                crate::i18n::tr("Private reading is off. Kitab remembers what you read again."),
                false,
                None,
                cx,
            );
            return;
        }
        let answer = window.prompt(
            gpui::PromptLevel::Info,
            crate::i18n::tr("Turn on Private reading?"),
            Some(crate::i18n::tr(
                "While it's on, Kitab doesn't remember what you open:\n\n\
                 • Your tabs aren't reopened: Kitab starts on Home every time.\n\
                 • Files you open don't appear in Recent, Continue reading or the library.\n\
                 • No reading position, reading time or search index is saved for them.\n\
                 • Bookmarks and highlights you add last until you close the file. In a PDF, \
                 Save writes highlights into the file itself, and Kitab asks before closing one with unsaved highlights.\n\n\
                 What Kitab remembered before stays; to remove it, use Settings › Advanced › Clear history. \
                 Kitab changes your files only when you save them.",
            )),
            &[
                crate::i18n::tr("Turn on Private reading"),
                crate::i18n::tr("Cancel"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update(cx, |ws, cx| {
                    ws.change_style(&|s: &mut Style| s.private = true, cx);
                    ws.toast(
                        crate::i18n::tr("Private reading is on. Nothing you open is remembered."),
                        false,
                        None,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    pub(crate) fn ask_clear_history(&mut self, ask: bool, cx: &mut Context<Self>) {
        self.system.confirm_clear = ask;
        cx.notify();
    }

    /// Advanced › Optimize: compact the library database.
    pub(crate) fn optimize_db(&mut self, cx: &mut Context<Self>) {
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let sizes = cx.background_spawn(async move { library.optimize() }).await;
            let _ = this.update(cx, |ws, cx| match sizes {
                Some((before, after)) => {
                    ws.system.db_size = Some(after);
                    ws.toast(
                        crate::i18n::trf(
                            "Database optimized: {before} → {after}.",
                            &[
                                ("before", &crate::reader::human_size(before)),
                                ("after", &crate::reader::human_size(after)),
                            ],
                        ),
                        false,
                        None,
                        cx,
                    );
                }
                None => ws.toast(
                    crate::i18n::tr("Couldn't optimize the database."),
                    true,
                    None,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Advanced › Back up (GitHub #40): pick where, then write the backup.
    pub(crate) fn back_up(&mut self, cx: &mut Context<Self>) {
        if self.system.backup_busy {
            return;
        }
        let dir = dirs_documents();
        let name = format!("Kitab backup {}.zip", kitab_os::local_today());
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(mut out))) = picked else {
                return;
            };
            if out.extension().is_none() {
                out.set_extension("zip");
            }
            let _ = this.update(cx, |ws, cx| {
                ws.system.backup_busy = true;
                cx.notify();
            });
            let target = out.clone();
            let done = cx
                .background_spawn(async move { library.back_up(&target) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.system.backup_busy = false;
                match done {
                    Ok(()) => {
                        let name = out
                            .file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                        ws.toast(
                            crate::i18n::trf("Backed up to {name}.", &[("name", &name)]),
                            false,
                            None,
                            cx,
                        );
                    }
                    Err(e) => ws.toast(e, true, None, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Advanced › Restore: pick a backup, check it and get it ready for the
    /// next start.
    pub(crate) fn restore_backup(&mut self, cx: &mut Context<Self>) {
        if self.system.backup_busy {
            return;
        }
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::i18n::tr("Restore").into()),
        });
        let library = self.library.clone();
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            if matches!(picked, Ok(Err(_)) | Err(_)) {
                let _ = this.update(cx, |ws, cx| ws.picker_failed(cx));
            }
            let Ok(Ok(Some(mut picked))) = picked else {
                return;
            };
            let Some(from) = picked.pop() else { return };
            let _ = this.update(cx, |ws, cx| {
                ws.system.backup_busy = true;
                cx.notify();
            });
            let staged = cx
                .background_spawn(async move { library.stage_restore(&from) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                ws.system.backup_busy = false;
                match staged {
                    Ok(info) => {
                        ws.system.restore_ready = Some(info);
                        ws.toast(
                            crate::i18n::tr(
                                "The backup is ready. Quit Kitab and open it again to finish restoring.",
                            ),
                            false,
                            None,
                            cx,
                        );
                    }
                    Err(e) => ws.toast(e, true, None, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Advanced › Restore is ready › Cancel.
    pub(crate) fn cancel_restore(&mut self, cx: &mut Context<Self>) {
        self.system.restore_ready = None;
        let library = self.library.clone();
        cx.background_spawn(async move { library.cancel_restore() })
            .detach();
        cx.notify();
    }

    /// Advanced › Restore is ready › Quit now: as Quit does (asking about
    /// unsaved changes first). The restore happens at the next start.
    pub(crate) fn quit_for_restore(&mut self, cx: &mut Context<Self>) {
        cx.defer(|cx| {
            if let Some(w) = cx
                .active_window()
                .or_else(|| cx.windows().into_iter().next())
            {
                let _ = w.update(cx, |_, window, cx| {
                    window.dispatch_action(Box::new(super::menu_bar::Quit), cx);
                });
            }
        });
    }

    /// Advanced › Data folder: show it in the file manager.
    pub(crate) fn open_data_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(dir) = kitab_os::data_dir() {
            cx.background_spawn(async move {
                let _ = kitab_os::reveal_in_folder(&dir);
            })
            .detach();
        }
    }

    /// Settings › Appearance › Your own themes: make the themes folder (with
    /// a sample to copy) and show it in the file manager.
    pub(crate) fn open_themes_folder(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = crate::themes::dir() else {
            return;
        };
        let path = dir.clone();
        cx.spawn(async move |_, cx| {
            let made = cx
                .background_spawn(async move {
                    std::fs::create_dir_all(&dir)?;
                    let sample = dir.join("example.json.txt");
                    if !sample.exists() {
                        std::fs::write(&sample, crate::themes::SAMPLE)?;
                    }
                    std::io::Result::Ok(())
                })
                .await;
            match made {
                Ok(()) => {
                    let _ = cx.update(|cx| cx.open_with_system(&path));
                }
                Err(e) => log::warn!("could not make the themes folder: {e}"),
            }
        })
        .detach();
    }

    /// Settings › Appearance › Your own themes › Reload.
    pub(crate) fn reload_themes_now(&mut self, cx: &mut Context<Self>) {
        self.reload_themes();
        let mine = self
            .themes
            .iter()
            .filter(|t| t.id.starts_with(crate::themes::USER_PREFIX))
            .count();
        let text = match (mine, self.theme_problems.len()) {
            (0, 0) => crate::i18n::tr("No theme files found").to_string(),
            (1, 0) => crate::i18n::tr("1 theme loaded").to_string(),
            (n, 0) => crate::i18n::trf("{n} themes loaded", &[("n", &n.to_string())]),
            (n, bad) => crate::i18n::trf(
                "{n} loaded, {bad} with a problem",
                &[("n", &n.to_string()), ("bad", &bad.to_string())],
            ),
        };
        self.toast(text, !self.theme_problems.is_empty(), None, cx);
        cx.notify();
    }

    // ── keymap.json ──

    /// Read keymap.json off the UI thread and apply it if it changed since
    /// the last read (start-up, and whenever the window comes to the front).
    pub(super) fn load_keymap(&mut self, cx: &mut Context<Self>) {
        let Some(path) = kitab_os::data_dir().map(|d| d.join("keymap.json")) else {
            return;
        };
        let known = self.keymap_mtime;
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let meta = std::fs::metadata(&path).ok();
                    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
                    if mtime == known {
                        return None;
                    }
                    let text = match meta {
                        Some(m) if m.len() > crate::keymap::MAX_BYTES => {
                            Some(Err(crate::i18n::tr("the file is too big").to_string()))
                        }
                        Some(_) => Some(std::fs::read_to_string(&path).map_err(|e| e.to_string())),
                        None => None,
                    };
                    Some((mtime, text))
                })
                .await;
            let Some((mtime, text)) = read else { return };
            let _ = this.update(cx, |ws, cx| {
                ws.keymap_mtime = mtime;
                let parsed = match text {
                    // Gone: back to the defaults.
                    None => Ok(Vec::new()),
                    Some(Ok(t)) => crate::keymap::parse(&t),
                    Some(Err(e)) => Err(e),
                };
                ws.keymap_user = parsed.clone();
                match parsed {
                    Ok(user) => {
                        let errors = crate::keymap::apply(cx, &user);
                        // macOS's menu bar shows the keys: they may have changed.
                        super::menu_bar::set_native(cx);
                        if let Some(first) = errors.first() {
                            let msg = match errors.len() {
                                1 => crate::i18n::trf("keymap.json: {first}.", &[("first", first)]),
                                n => crate::i18n::trf(
                                    "keymap.json: {first} (and {n} more).",
                                    &[("first", first), ("n", &(n - 1).to_string())],
                                ),
                            };
                            ws.toast(msg, true, None, cx);
                        }
                    }
                    Err(e) => ws.toast(
                        crate::i18n::trf(
                            "keymap.json: {error}. Keeping the keys you had.",
                            &[("error", &e)],
                        ),
                        true,
                        None,
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    // ── Settings › Shortcuts ──

    /// The editor's search field, made once.
    pub(crate) fn keys_search(&mut self, cx: &mut Context<Self>) {
        if self.keys_ed.search.is_some() {
            return;
        }
        let field = cx
            .new(|cx| crate::text_field::TextField::new("", false, "Search commands or keys", cx));
        let sub = cx.subscribe(&field, |_, field, e: &crate::text_field::FieldEvent, cx| {
            use crate::text_field::FieldEvent;
            match e {
                FieldEvent::Changed => cx.notify(),
                FieldEvent::Cancel => {
                    field.update(cx, |f, cx| f.set_text("", cx));
                    cx.notify();
                }
                FieldEvent::Submit => {}
            }
        });
        self.keys_ed.search = Some((field, sub));
    }

    pub(crate) fn keys_select(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.keys_ed.sel != Some(action) {
            self.keys_cancel(cx);
        }
        self.keys_ed.sel = Some(action);
        cx.notify();
    }

    pub(crate) fn keys_changed_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.keys_ed.changed_only = on;
        cx.notify();
    }

    /// Take the next key press for `action`, without running what it's bound to.
    pub(crate) fn keys_record(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.keymap_user.is_err() {
            return;
        }
        self.keys_cancel(cx);
        let listen = std::rc::Rc::new(std::cell::Cell::new(true));
        let this = cx.weak_entity();
        let open = listen.clone();
        let intercept = cx.intercept_keystrokes(move |e, _, cx| {
            if !open.get() {
                return;
            }
            cx.stop_propagation();
            let keystroke = e.keystroke.clone();
            let _ = this.update(cx, |ws, cx| ws.keys_got(keystroke, cx));
        });
        self.keys_ed.rec = Some(crate::settings_view::KeysRec {
            action,
            keys: None,
            clash: Vec::new(),
            listen,
            intercept: Some(intercept),
        });
        cx.notify();
    }

    /// A key pressed while recording: give it to the command, or ask first
    /// when another command has it.
    fn keys_got(&mut self, keystroke: gpui::Keystroke, cx: &mut Context<Self>) {
        use crate::keys_edit as k;
        let Some(rec) = self.keys_ed.rec.as_mut() else {
            return;
        };
        rec.listen.set(false);
        // Dropped after this key's dispatch, not inside it.
        if let Some(sub) = rec.intercept.take() {
            cx.defer(move |_| drop(sub));
        }
        let m = keystroke.modifiers;
        let plain = !(m.control || m.alt || m.shift || m.platform || m.function);
        let Ok(user) = &self.keymap_user else {
            self.keys_ed.rec = None;
            return;
        };
        if plain && keystroke.key == "escape" {
            self.keys_ed.rec = None;
            cx.notify();
            return;
        }
        let action = rec.action;
        let Some(cmd) = k::command(action) else {
            self.keys_ed.rec = None;
            return;
        };
        let keys = k::norm(&keystroke.unparse());
        let now = k::effective(&k::DEFAULTS, user);
        if k::keys_of(&now, action).iter().any(|b| b.keys == keys) {
            self.keys_ed.rec = None;
            cx.notify();
            return;
        }
        let ctx = Some(cmd.context.as_str());
        let clash = k::clashes(&now, &keys, ctx, action);
        if clash.is_empty() {
            let mut user = user.clone();
            k::add_key(&k::DEFAULTS, &mut user, &keys, ctx, action);
            self.keys_ed.rec = None;
            self.keys_save(user, cx);
        } else {
            rec.keys = Some(keys);
            rec.clash = clash;
        }
        cx.notify();
    }

    /// Swap: the key the recording found leaves the other command for this one.
    pub(crate) fn keys_swap(&mut self, cx: &mut Context<Self>) {
        use crate::keys_edit as k;
        let Some(rec) = self.keys_ed.rec.take() else {
            return;
        };
        let (Some(keys), Ok(user), Some(cmd)) =
            (rec.keys, &self.keymap_user, k::command(rec.action))
        else {
            cx.notify();
            return;
        };
        let mut user = user.clone();
        k::take_key(
            &k::DEFAULTS,
            &mut user,
            &rec.clash,
            &keys,
            Some(cmd.context.as_str()),
            rec.action,
        );
        self.keys_save(user, cx);
        cx.notify();
    }

    /// Stop recording, keeping the keys as they were.
    pub(crate) fn keys_cancel(&mut self, cx: &mut Context<Self>) {
        if self.keys_ed.rec.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn keys_remove(
        &mut self,
        keys: String,
        context: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Ok(user) = &self.keymap_user else { return };
        let mut user = user.clone();
        crate::keys_edit::remove_key(
            &crate::keys_edit::DEFAULTS,
            &mut user,
            &keys,
            context.as_deref(),
        );
        self.keys_cancel(cx);
        self.keys_save(user, cx);
        cx.notify();
    }

    pub(crate) fn keys_reset(&mut self, action: &'static str, cx: &mut Context<Self>) {
        let Ok(user) = &self.keymap_user else { return };
        let mut user = user.clone();
        crate::keys_edit::reset(&crate::keys_edit::DEFAULTS, &mut user, action);
        self.keys_cancel(cx);
        self.keys_save(user, cx);
        cx.notify();
    }

    /// Apply new keymap.json bindings now and write the file off the UI thread.
    fn keys_save(&mut self, user: Vec<crate::keymap::UserBinding>, cx: &mut Context<Self>) {
        let errors = crate::keymap::apply(cx, &user);
        super::menu_bar::set_native(cx);
        if let Some(first) = errors.first() {
            self.toast(
                crate::i18n::trf("keymap.json: {first}.", &[("first", first)]),
                true,
                None,
                cx,
            );
        }
        let text = crate::keymap::to_json(&user);
        self.keymap_user = Ok(user);
        let Some(path) = kitab_os::data_dir().map(|d| d.join("keymap.json")) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_spawn(async move {
                    if let Some(dir) = path.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(&path, text)?;
                    std::fs::metadata(&path).and_then(|m| m.modified())
                })
                .await;
            let _ = this.update(cx, |ws, cx| match saved {
                // Known, so coming back to the window doesn't read it again.
                Ok(mtime) => ws.keymap_mtime = Some(mtime),
                Err(e) => ws.toast(
                    crate::i18n::trf(
                        "Couldn't save keymap.json: {error}",
                        &[("error", &e.to_string())],
                    ),
                    true,
                    None,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Edit keymap.json: write one with instructions if there isn't one,
    /// then open it in the system's editor.
    pub(crate) fn edit_keymap(&mut self, cx: &mut Context<Self>) {
        let Some(path) = kitab_os::data_dir().map(|d| d.join("keymap.json")) else {
            return;
        };
        let template = crate::keymap::template(cx.all_action_names());
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let made = cx
                .background_spawn(async move {
                    if p.exists() {
                        return Ok(());
                    }
                    if let Some(dir) = p.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(&p, template)
                })
                .await;
            let _ = this.update(cx, |ws, cx| match made {
                Ok(()) => cx.open_with_system(&path),
                Err(e) => ws.toast(
                    crate::i18n::trf(
                        "Couldn't make keymap.json: {error}",
                        &[("error", &e.to_string())],
                    ),
                    true,
                    None,
                    cx,
                ),
            });
        })
        .detach();
    }

    // ── updates ──

    /// Start-up: the first automatic check, 10 s after the window opened, if
    /// Settings › About › Check on start-up is on.
    pub(super) fn schedule_update_check(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if update::managed_by().is_some() {
            return;
        }
        self.after(delay, cx, |ws, cx| {
            if Style::get(cx).update_check {
                ws.check_for_updates(false, cx);
            }
            ws.schedule_update_check(CHECK_EVERY, cx);
        });
    }

    pub(super) fn first_update_check(&mut self, cx: &mut Context<Self>) {
        // Read before any download empties the update folder.
        if kitab_os::install::take_failed_update() {
            self.toast(
                crate::i18n::tr(
                    "The last update couldn't replace every file, so Kitab will offer it again. Close other programs using Kitab's folder before you quit.",
                ),
                true,
                None,
                cx,
            );
        }
        self.schedule_update_check(FIRST_CHECK_AFTER, cx);
    }

    /// Ask GitHub for the latest release. `manual` (About › Check now) shows
    /// progress and errors; an automatic check stays quiet unless there's an
    /// update.
    pub(crate) fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(
            self.system.update,
            UpdateState::Checking | UpdateState::Downloading(_) | UpdateState::Ready(_)
        ) {
            return;
        }
        let before = std::mem::replace(&mut self.system.update, UpdateState::Checking);
        if !manual {
            // Keep showing what was known while a quiet check runs.
            self.system.update = before.clone();
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async { update::fetch_latest() }).await;
            let _ = this.update(cx, |ws, cx| {
                ws.system.update = match result {
                    Ok(r) if update::is_newer(&r, VERSION) => UpdateState::Available(r),
                    Ok(_) => UpdateState::UpToDate,
                    Err(e) if manual => UpdateState::Failed(e),
                    Err(_) => before,
                };
                ws.install_automatically(manual, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Settings › About › Install updates automatically (on by default):
    /// a newer release that a check found downloads in the background and
    /// goes in when Kitab quits, as if Install had been pressed. Not where
    /// Kitab can't install itself (`install::supported`), and not a version
    /// put off with Skip this version unless Check now found it.
    fn install_automatically(&mut self, manual: bool, cx: &mut Context<Self>) {
        let UpdateState::Available(r) = &self.system.update else {
            return;
        };
        let st = Style::get(cx);
        if !st.auto_update
            || kitab_os::install::supported().is_none()
            || (!manual && (r.version == st.skipped_update || r.version == st.auto_update_tried))
        {
            return;
        }
        self.start_install(!manual, cx);
    }

    /// The title bar's Update pill: the update's notes, in a dialog. From
    /// inside Settings (About › View update) the release page opens in the
    /// browser instead: a dialog never opens on top of another one.
    pub(crate) fn open_update(&mut self, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.open_release_page(cx);
            return;
        }
        self.system.update_open = true;
        self.system.update_serial += 1;
        cx.notify();
    }

    /// The newest release's page on GitHub, in the browser.
    pub(crate) fn open_release_page(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.system.update.release() {
            cx.open_url(&r.url);
        }
    }

    /// Scoop or Homebrew: copy its update command for the terminal. Neither
    /// can replace Kitab while it's open, so the toast says to quit first.
    pub(crate) fn copy_scoop_update(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            kitab_os::update::package_command()
                .unwrap_or_default()
                .to_string(),
        ));
        self.toast(
            crate::i18n::trf(
                "Copied. Quit Kitab, then run {cmd} in a terminal",
                &[(
                    "cmd",
                    kitab_os::update::package_command().unwrap_or_default(),
                )],
            ),
            false,
            None,
            cx,
        );
    }

    fn close_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.system.update_open {
            return;
        }
        self.exit_modal("update", window, cx, |ws, _, cx| {
            ws.system.update_open = false;
            cx.notify();
        });
    }

    /// Later: hide this version's pill until a newer one comes out. One
    /// already downloading or downloaded is let go too, so it isn't installed
    /// when Kitab quits (a download still running is dropped when it ends).
    fn skip_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.system.update.release().cloned() {
            let v = r.version.clone();
            self.change_style(&move |s: &mut Style| s.skipped_update = v.clone(), cx);
            self.drop_staged_update(r);
        }
        self.close_update(window, cx);
    }

    /// An update downloading or downloaded goes back to only being offered:
    /// nothing is installed when Kitab quits.
    fn drop_staged_update(&mut self, r: kitab_os::update::Release) {
        if matches!(
            self.system.update,
            UpdateState::Downloading(_) | UpdateState::Ready(_)
        ) {
            kitab_os::install::unstage();
            self.system.update = UpdateState::Available(r);
            self.system.update_auto = false;
        }
    }

    /// Shift+I: PDFs, comics, DjVu and XPS between the colours the file has
    /// and the page colour chosen in Settings › Reading (Dark until another
    /// is), as SumatraPDF does. Pictures that look wrong in Dark read right
    /// again at a key press.
    pub(crate) fn toggle_page_colour(&mut self, cx: &mut Context<Self>) {
        use crate::settings::PageColour;
        let st = Style::get(cx);
        let (now, back) = if st.page_colour == PageColour::Original {
            let back = if st.page_colour_back == PageColour::Original {
                PageColour::Dark
            } else {
                st.page_colour_back
            };
            (back, back)
        } else {
            (PageColour::Original, st.page_colour)
        };
        self.change_style(
            &move |s: &mut Style| {
                s.page_colour = now;
                s.page_colour_back = back;
            },
            cx,
        );
        self.toast(
            crate::i18n::trf(
                "Page colour: {colour}",
                &[("colour", crate::i18n::tr_any(now.label()))],
            ),
            false,
            None,
            cx,
        );
    }

    /// Settings › About › Install updates automatically. Turned off, an
    /// update it started by itself is let go, so it isn't installed when
    /// Kitab quits; one asked for with Install stays.
    pub(crate) fn toggle_auto_update(&mut self, cx: &mut Context<Self>) {
        let on = !Style::get(cx).auto_update;
        self.change_style(&move |s: &mut Style| s.auto_update = on, cx);
        if !on
            && self.system.update_auto
            && let Some(r) = self.system.update.release().cloned()
        {
            self.drop_staged_update(r);
        }
        cx.notify();
    }

    /// Download: the release page in the browser, where Kitab can't
    /// install the update itself (Scoop, Linux packages other than the
    /// AppImage).
    fn download_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.system.update.release() {
            cx.open_url(&r.url);
        }
        self.close_update(window, cx);
    }

    /// Install: download the update and check it against the release's
    /// checksums, in the background. It then waits for Kitab to quit (or
    /// Restart now).
    pub(crate) fn install_update(&mut self, cx: &mut Context<Self>) {
        self.start_install(false, cx);
    }

    /// Install, pressed or automatic (`quiet`: a failed download says
    /// nothing, and the Update pill stays for the next try).
    fn start_install(&mut self, quiet: bool, cx: &mut Context<Self>) {
        let UpdateState::Available(r) = &self.system.update else {
            return;
        };
        let r = r.clone();
        let Some(method) = kitab_os::install::supported() else {
            cx.open_url(&r.url);
            return;
        };
        if !quiet {
            // Asked for: no longer put off.
            let v = r.version.clone();
            if Style::get(cx).skipped_update == v {
                self.change_style(&|s: &mut Style| s.skipped_update.clear(), cx);
            }
        }
        self.system.update = UpdateState::Downloading(r.clone());
        self.system.update_auto = quiet;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let version = r.version.clone();
            let result = cx
                .background_spawn(async move { kitab_os::install::download(&version, &method) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                // Skipped, or Install updates automatically turned off, while
                // it downloaded: let it go rather than install it at quit.
                let st = Style::get(cx);
                let unwanted = !matches!(&ws.system.update, UpdateState::Downloading(d) if d.version == r.version)
                    || st.skipped_update == r.version
                    || (quiet && !st.auto_update);
                if unwanted {
                    if result.is_ok() {
                        kitab_os::install::unstage();
                    }
                    if matches!(ws.system.update, UpdateState::Downloading(_)) {
                        ws.system.update = UpdateState::Available(r);
                    }
                    ws.system.update_auto = false;
                    cx.notify();
                    return;
                }
                match result {
                    Ok(_) => {
                        if quiet {
                            // Tried once by itself: if it's still offered
                            // after a restart, it didn't go in, and it isn't
                            // tried by itself again.
                            let v = r.version.clone();
                            ws.change_style(&move |s: &mut Style| s.auto_update_tried = v.clone(), cx);
                        }
                        ws.system.update = UpdateState::Ready(r);
                    }
                    Err(e) => {
                        ws.system.update = UpdateState::Available(r);
                        if quiet {
                            log::warn!("automatic update download failed: {e}");
                        } else {
                            ws.toast(e, true, None, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Restart now: quit as Quit does (asking about unsaved changes first),
    /// install the update, and open the new version.
    pub(crate) fn restart_to_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.system.update, UpdateState::Ready(_)) {
            return;
        }
        kitab_os::install::relaunch_after_install();
        self.system.update_open = false;
        self.quit(window, cx);
    }

    /// The title bar's "Update" pill, when a newer release is out and wasn't
    /// put off with Later.
    pub(super) fn update_pill(&self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.system.update.release()?;
        if r.version == st.skipped_update && matches!(self.system.update, UpdateState::Available(_))
        {
            return None;
        }
        let (label, tip) = match &self.system.update {
            UpdateState::Downloading(_) => (
                crate::i18n::tr("Downloading…"),
                crate::i18n::trf("Downloading Kitab {version}", &[("version", &r.version)]),
            ),
            UpdateState::Ready(_) => (
                crate::i18n::tr("Restart to update"),
                crate::i18n::trf(
                    "Kitab {version} is ready: restart now, or it installs when Kitab quits",
                    &[("version", &r.version)],
                ),
            ),
            _ => (
                crate::i18n::tr("Update"),
                crate::i18n::trf("Kitab {version} is available", &[("version", &r.version)]),
            ),
        };
        Some(
            div()
                .id("update-pill")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5.0))
                .h(px(24.0))
                .pl(px(8.0))
                .pr(px(10.0))
                .mr(px(6.0))
                .rounded_full()
                .border_1()
                .border_color(st.c(|c| c.accent))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(st.c(|c| c.accent))
                .cursor_pointer()
                .hover(|d| d.bg(st.hover_bg()))
                .tip(tip)
                .on_click(cx.listener(|ws, _, window, cx| {
                    if matches!(ws.system.update, UpdateState::Ready(_)) {
                        ws.restart_to_update(window, cx);
                    } else {
                        ws.open_update(cx);
                    }
                }))
                .child(
                    svg()
                        .path(icon("arrow-down"))
                        .size(px(12.0))
                        .text_color(st.c(|c| c.accent)),
                )
                .child(label)
                .into_any_element(),
        )
    }

    /// "Kitab X is available": the release notes, Later and Download.
    pub(super) fn update_dialog(
        &mut self,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.system.update_open {
            return None;
        }
        let r = self.system.update.release()?;
        let can_install = kitab_os::install::supported().is_some();
        let blocks = update::note_blocks(&r.notes, 60);
        let mut notes = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(14.0))
            .py(px(12.0));
        for (i, b) in blocks.iter().enumerate() {
            notes = notes.child(match b {
                NoteBlock::Heading(t) => div()
                    .pt(px(4.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(st.c(|c| c.text))
                    .child(t.clone()),
                NoteBlock::Bullet(t) => div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .mt(px(7.0))
                            .size(px(4.0))
                            .flex_none()
                            .rounded_full()
                            .bg(st.c(|c| c.faint)),
                    )
                    .child(div().min_w_0().child(t.clone())),
                NoteBlock::Text(t) => div().child(t.clone()),
                // Code as written, in the monospace face; long lines scroll
                // sideways in their own box instead of breaking the dialog.
                NoteBlock::Code(lines) => div().child(
                    div()
                        .id(("update-code", i))
                        .overflow_x_scroll()
                        // The wheel scrolls the page; Shift+wheel or a sideways swipe this box.
                        .map(|mut el| {
                            el.style().restrict_scroll_to_axis = Some(true);
                            el
                        })
                        .rounded(px(8.0))
                        .bg(st.c(|c| c.raised))
                        .border_1()
                        .border_color(st.c(|c| c.line))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .px(px(10.0))
                                .py(px(8.0))
                                .font_family(st.code_font())
                                .text_size(px(11.5))
                                .text_color(st.c(|c| c.text))
                                .whitespace_nowrap()
                                .children(lines.iter().map(|l| div().child(l.clone()))),
                        ),
                ),
                NoteBlock::Table(rows) => {
                    // Each column as wide as its longest cell (within reason).
                    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                    let widths: Vec<f32> = (0..cols)
                        .map(|c| {
                            let chars = rows
                                .iter()
                                .filter_map(|r| r.get(c))
                                .map(|s| s.chars().count())
                                .max()
                                .unwrap_or(0);
                            (chars as f32 * 7.0 + 20.0).clamp(48.0, 360.0)
                        })
                        .collect();
                    let line = st.c(|c| c.line);
                    let table = rows.iter().enumerate().map(|(r, row)| {
                        div()
                            .flex()
                            .when(r > 0, |d| d.border_t_1().border_color(line))
                            .when(r == 0, |d| {
                                d.font_weight(FontWeight::SEMIBOLD)
                                    .text_color(st.c(|c| c.text))
                            })
                            .children((0..cols).map(|c| {
                                div()
                                    .flex_none()
                                    .w(px(widths[c]))
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    // Long cells wrap inside their column.
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(row.get(c).cloned().unwrap_or_default())
                            }))
                    });
                    div().child(
                        div()
                            .id(("update-table", i))
                            .overflow_x_scroll()
                            // The wheel scrolls the page; Shift+wheel or a sideways swipe this box.
                            .map(|mut el| {
                                el.style().restrict_scroll_to_axis = Some(true);
                                el
                            })
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(line)
                            .child(div().flex().flex_col().children(table)),
                    )
                }
            });
        }
        let released = if r.published.is_empty() {
            String::new()
        } else {
            crate::i18n::trf("Released {date}. ", &[("date", &r.published)])
        };
        let panel = div()
            .id("update-dialog")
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
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(st.c(|c| c.text))
                    .child(crate::i18n::trf(
                        "Kitab {version} is available",
                        &[("version", &r.version)],
                    )),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.muted))
                    .child(match &self.system.update {
                        UpdateState::Ready(_) => crate::i18n::trf(
                            "{released}Downloaded and checked. Restart now, or it installs the next time Kitab quits. Your library, marks and settings stay.",
                            &[("released", &released)],
                        ),
                        _ if can_install => crate::i18n::trf(
                            "{released}You have {version}. Install downloads it now and puts it in when Kitab restarts: your library, marks and settings stay.",
                            &[("released", &released), ("version", VERSION)],
                        ),
                        _ => crate::i18n::trf(
                            "{released}You have {version}. Install the new version over it: your library, marks and settings stay.",
                            &[("released", &released), ("version", VERSION)],
                        ),
                    }),
            )
            .when(!blocks.is_empty(), |d| {
                d.child(
                    div()
                        .id("update-notes")
                        .max_h(px(260.0))
                        .overflow_y_scroll()
                        .rounded(px(10.0))
                        .bg(st.c(|c| c.panel))
                        .shadow(st.well())
                        .text_size(px(12.5))
                        .text_color(st.c(|c| c.muted))
                        .child(notes),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        dialog_button(
                            st,
                            "update-later",
                            crate::i18n::tr("Skip this version"),
                            false,
                        )
                        .tip(crate::i18n::tr("Hide the Update button until a newer version"))
                        .on_click(cx.listener(|ws, _, window, cx| ws.skip_update(window, cx))),
                    )
                    .child(match &self.system.update {
                        UpdateState::Ready(_) => {
                            dialog_button(
                                st,
                                "update-restart",
                                crate::i18n::tr("Restart now"),
                                true,
                            )
                            .tip(crate::i18n::tr("Quit, install the update and open Kitab again"))
                            .on_click(
                                cx.listener(|ws, _, window, cx| ws.restart_to_update(window, cx)),
                            )
                        }
                        UpdateState::Downloading(_) => dialog_button(
                            st,
                            "update-downloading",
                            crate::i18n::tr("Downloading…"),
                            true,
                        )
                        .tip(crate::i18n::tr("Downloading and checking the update")),
                        _ if can_install => {
                            dialog_button(st, "update-install", crate::i18n::tr("Install"), true)
                                .tip(crate::i18n::tr(
                                    "Download the update and check it; it goes in when Kitab restarts",
                                ))
                                .on_click(cx.listener(|ws, _, _, cx| ws.install_update(cx)))
                        }
                        _ if kitab_os::update::package_command().is_some() => dialog_button(
                            st,
                            "update-scoop",
                            crate::i18n::tr("Copy update command"),
                            true,
                        )
                        .tip(crate::i18n::trf(
                            "Quit Kitab, then run {cmd} in a terminal",
                            &[(
                                "cmd",
                                kitab_os::update::package_command().unwrap_or_default(),
                            )],
                        ))
                        .on_click(cx.listener(|ws, _, window, cx| {
                            ws.copy_scoop_update(cx);
                            ws.close_update(window, cx);
                        })),
                        _ => {
                            dialog_button(st, "update-download", crate::i18n::tr("Download"), true)
                                .tip(crate::i18n::tr("Open the release page in your browser"))
                                .on_click(
                                    cx.listener(|ws, _, window, cx| ws.download_update(window, cx)),
                                )
                        }
                    }),
            );
        let serial = self.system.update_serial;
        Some(self.modal_layer(
            "update",
            serial,
            panel.into_any_element(),
            st,
            Self::close_update,
            cx,
        ))
    }
}

/// Where a new backup is offered: Documents, else the home folder.
fn dirs_documents() -> std::path::PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = std::env::var_os(var)
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let docs = home.join("Documents");
    if docs.is_dir() { docs } else { home }
}
