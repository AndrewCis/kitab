// SPDX-License-Identifier: AGPL-3.0-or-later

//! The window as a whole, without a screen: real clicks and keys go in, and
//! what the page, the dock and the sheets do comes out. The document is
//! blank pages from [`Blank`].

use super::*;
use crate::settings::Settings;
use gpui::{Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, size};
use kitab_core::{
    Bitmap, DocInfo, FindHit, FindOptions, Format, Link, OpenError, Permissions, ReadingState,
    RenderRequest, SizePt, TextChar,
};

const PAGES: u32 = 12;

/// An engine whose every file has [`PAGES`] blank pages.
struct Blank;

impl DocEngine for Blank {
    fn open(
        &self,
        _: &std::path::Path,
        _: Option<&str>,
    ) -> Result<(crate::DocHandle, DocInfo), OpenError> {
        let info = DocInfo {
            format: Format::Pdf,
            title: None,
            author: None,
            page_count: PAGES,
            page_sizes: vec![SizePt { w: 595.0, h: 842.0 }; PAGES as usize],
            outline: Vec::new(),
            permissions: Permissions {
                print: true,
                copy: true,
                annotate: true,
                fill_forms: true,
                modify: true,
                assemble: true,
            },
            encryption: None,
            repaired: false,
            reflowable: false,
            right_to_left: false,
            page_labels: None,
        };
        Ok((1, info))
    }
    fn render(&self, _: crate::DocHandle, _: RenderRequest) -> Result<Option<Bitmap>, String> {
        Ok(None)
    }
    fn close(&self, _: crate::DocHandle) {}
    fn set_generation(&self, _: crate::DocHandle, _: u64) {}
    fn links(&self, _: crate::DocHandle, _: u32) -> Vec<Link> {
        Vec::new()
    }
    fn find(
        &self,
        _: crate::DocHandle,
        _: &str,
        _: FindOptions,
        _: &mut dyn FnMut(FindHit) -> bool,
    ) {
    }
    fn find_page(&self, _: crate::DocHandle, _: u32, _: &str, _: FindOptions) -> Vec<FindHit> {
        Vec::new()
    }
    fn page_chars(&self, _: crate::DocHandle, _: u32) -> Vec<TextChar> {
        Vec::new()
    }
    fn page_text(&self, _: crate::DocHandle, _: u32) -> Option<String> {
        None
    }
    fn extract_pages(
        &self,
        _: &std::path::Path,
        _: Option<&str>,
        _: &[u32],
        _: &std::path::Path,
    ) -> Result<(), String> {
        Err("blank".into())
    }
    fn merge(&self, _: &[(PathBuf, Option<String>)], _: &std::path::Path) -> Result<u32, String> {
        Err("blank".into())
    }
}

/// A library with the collections Work and Home, which refuses to give one
/// the other's name.
struct Shelves;

impl Library for Shelves {
    fn opened(&self, _: &std::path::Path, _: &DocInfo, _: bool) -> Option<ReadingState> {
        None
    }
    fn mark_opened(&self, _: &std::path::Path) {}
    fn save_state(&self, _: &std::path::Path, _: ReadingState) {}
    fn recent(&self, _: usize) -> Vec<crate::RecentItem> {
        // Enough for Home to show its list.
        vec![crate::RecentItem {
            path: PathBuf::from("A book.pdf"),
            title: "A book".into(),
            author: None,
            format: Format::Pdf,
            progress: 0.5,
            last_opened_ms: 1,
            missing: false,
            favourite: false,
        }]
    }
    fn save_session(&self, _: Vec<SessionTab>) {}
    fn end_session(&self) {}
    fn last_session(&self) -> Vec<SessionTab> {
        Vec::new()
    }
    fn rename_collection(&self, _: i64, name: &str) -> bool {
        !name.eq_ignore_ascii_case("home")
    }
}

/// The window with one document open (`doc`) or on Home, with `change` made
/// to the default style.
fn window(
    cx: &mut TestAppContext,
    doc: bool,
    change: impl FnOnce(&mut Style),
) -> (Entity<Workspace>, &mut VisualTestContext) {
    let mut settings = Settings::default();
    // Its end state at once.
    settings.animations = false;
    settings.startup = crate::settings::Startup::Home;
    let theme = kitab_theme::builtin("dark").expect("the dark theme");
    cx.update(|cx| {
        let mut style = Style::from_settings(theme, &settings);
        change(&mut style);
        cx.set_global(style);
        cx.set_global(SettingsSink(Arc::new(|_| {})));
        crate::actions::bind_default_keys(cx);
    });
    let files = if doc {
        // Any file that's there: its pages come from `Blank`.
        vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml.pdf")]
    } else {
        Vec::new()
    };
    let (ws, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(Arc::new(Blank), Arc::new(Shelves), files, window, cx)
    });
    cx.simulate_resize(size(px(1180.0), px(860.0)));
    settle(cx);
    (ws, cx)
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
    }
    cx.run_until_parked();
}

fn reader(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<Reader> {
    ws.read_with(cx, |ws, _| ws.active_reader().cloned())
        .expect("a document shows")
}

fn middle(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_mouse_down(at, MouseButton::Middle, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Middle, Modifiers::default());
    settle(cx);
}

fn click(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_click(at, Modifiers::default());
    settle(cx);
}

fn page() -> Point<Pixels> {
    point(px(700.0), px(400.0))
}

/// GitHub #211: the dock's zoom percentage is a button for Actual size.
#[gpui::test]
fn the_docks_percentage_goes_to_actual_size(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, true, |_| {});
    let r = reader(&ws, cx);
    r.update(cx, |r, cx| {
        r.set_zoom_mode(kitab_core::ZoomMode::Custom(2.0), cx)
    });
    settle(cx);
    assert_eq!(r.read_with(cx, |r, _| r.zoom_percent()), 200);
    let b = cx.debug_bounds("dock-percent").expect("in the dock");
    click(b.center(), cx);
    assert_eq!(r.read_with(cx, |r, _| r.zoom_percent()), 100);
}

/// Ctrl+G with the page navigator hidden by minimal mode: the field shows
/// while it's typed in, and goes to the page.
#[gpui::test]
fn ctrl_g_shows_the_page_field_in_minimal_mode(cx: &mut TestAppContext) {
    for dock_hidden in [true, false] {
        let (ws, cx) = window(cx, true, |st| {
            st.minimal = true;
            st.minimal_hides.page_navigator = true;
            st.minimal_hides.dock = dock_hidden;
        });
        let r = reader(&ws, cx);
        assert!(cx.debug_bounds("page-field").is_none(), "hidden at first");
        // Cmd+G on a Mac.
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-g"
        } else {
            "ctrl-g"
        });
        settle(cx);
        assert!(
            cx.debug_bounds("page-field").is_some(),
            "shown while typing (dock hidden: {dock_hidden})"
        );
        cx.simulate_keystrokes("7 enter");
        settle(cx);
        assert_eq!(r.read_with(cx, |r, _| r.current_page()), 6);
    }
}

/// Middle-click scrolling ends with a press on the page, the dock or the
/// title bar; the press that starts it doesn't end it.
#[gpui::test]
fn any_press_ends_middle_click_scrolling(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, true, |_| {});
    let r = reader(&ws, cx);
    let on = |cx: &mut VisualTestContext| r.read_with(cx, |r, _| r.autoscrolling());
    let dock = cx.debug_bounds("dock-percent").expect("a dock").center();
    let title = point(px(640.0), px(12.0));
    for at in [page(), dock, title] {
        middle(page(), cx);
        assert!(on(cx), "a middle click starts it");
        cx.simulate_mouse_move(at, None, Modifiers::default());
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        assert!(!on(cx), "a press at {at:?} ends it");
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        settle(cx);
    }
    // The wheel again ends it too, and doesn't start it anew.
    middle(page(), cx);
    middle(page(), cx);
    assert!(!on(cx));
}

/// The same on Home.
#[gpui::test]
fn any_press_ends_homes_middle_click_scrolling(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, false, |_| {});
    middle(page(), cx);
    assert!(ws.read_with(cx, |ws, _| ws.home_autoscrolling()));
    cx.simulate_mouse_down(
        point(px(640.0), px(12.0)),
        MouseButton::Left,
        Modifiers::default(),
    );
    assert!(!ws.read_with(cx, |ws, _| ws.home_autoscrolling()));
}

/// GitHub #147: a footnote's card goes with the page it was on; scrolling
/// leaves it.
#[gpui::test]
fn a_page_jump_closes_the_footnote(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, true, |_| {});
    let r = reader(&ws, cx);
    type Jump = fn(&mut Reader, &mut Context<Reader>);
    let jumps: [(&str, Jump); 4] = [
        ("jump", |r, cx| r.jump(5, cx)),
        ("next page", |r, cx| r.next_page(cx)),
        ("previous page", |r, cx| r.prev_page(cx)),
        ("back", |r, cx| r.history(true, cx)),
    ];
    for (name, jump) in jumps {
        r.update(cx, |r, cx| r.show_test_note(page(), cx));
        settle(cx);
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: point(px(300.0), px(500.0)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-60.0))),
            ..Default::default()
        });
        settle(cx);
        assert!(r.read_with(cx, |r, _| r.note_open()), "scrolling leaves it");
        r.update(cx, jump);
        settle(cx);
        assert!(!r.read_with(cx, |r, _| r.note_open()), "{name} closes it");
    }
}

/// GitHub #215: a refused name keeps the sheet and says so until it's
/// changed; one that's taken closes it.
#[gpui::test]
fn a_refused_collection_name_keeps_the_sheet(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, false, |_| {});
    ws.update_in(cx, |ws, window, cx| {
        ws.name_collection(Some(1), None, window, cx)
    });
    settle(cx);
    cx.simulate_input("Home");
    cx.simulate_keystrokes("enter");
    settle(cx);
    let refused = |cx: &mut VisualTestContext| ws.read_with(cx, |ws, _| ws.naming_refused());
    assert_eq!(refused(cx), Some(true), "still open, saying so");
    cx.simulate_input("work");
    settle(cx);
    assert_eq!(refused(cx), Some(false), "a new name clears it");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(refused(cx), None, "saved and closed");
}
