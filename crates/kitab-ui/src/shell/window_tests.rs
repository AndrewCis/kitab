// SPDX-License-Identifier: AGPL-3.0-or-later

//! The window as a whole, without a screen: real clicks and keys go in, and
//! what the page, the dock and the sheets do comes out. The document is
//! blank pages from [`Blank`].

use super::*;
use crate::settings::Settings;
use gpui::{Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, size};
use kitab_core::{
    Bitmap, DocInfo, FindHit, FindOptions, Format, Link, Locator, OpenError, Permissions,
    ReadingState, RenderRequest, SizePt, TextChar,
};

const PAGES: u32 = 12;

/// An engine whose every file has [`PAGES`] blank pages. One called
/// "locked.pdf" needs the password "kitab", and has two attachments.
struct Blank;

/// "wide.pdf" has a second page four times as wide as the rest.
fn page_sizes(path: &std::path::Path) -> Vec<SizePt> {
    let mut sizes = vec![SizePt { w: 595.0, h: 842.0 }; PAGES as usize];
    if path.ends_with("wide.pdf") {
        sizes[1] = SizePt {
            w: 2400.0,
            h: 600.0,
        };
    }
    if path.ends_with("long.pdf") {
        sizes.resize(600, sizes[0]);
    }
    sizes
}

fn is_locked(path: &std::path::Path) -> bool {
    path.ends_with("locked.pdf")
}

impl DocEngine for Blank {
    fn open(
        &self,
        path: &std::path::Path,
        password: Option<&str>,
    ) -> Result<(crate::DocHandle, DocInfo), OpenError> {
        match password {
            _ if !is_locked(path) => {}
            None => return Err(OpenError::NeedsPassword),
            Some("kitab") => {}
            Some(_) => return Err(OpenError::WrongPassword),
        }
        if is_book(path) {
            return Ok((1, book(false)));
        }
        let info = DocInfo {
            format: Format::Pdf,
            title: None,
            author: None,
            page_count: page_sizes(path).len() as u32,
            page_sizes: page_sizes(path),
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
            chapter_starts: Vec::new(),
        };
        Ok((1, info))
    }
    fn relayout(
        &self,
        _: crate::DocHandle,
        layout: kitab_core::BookLayout,
    ) -> Result<DocInfo, String> {
        Ok(book(layout.width < 600.0))
    }
    fn render(&self, _: crate::DocHandle, _: RenderRequest) -> Result<Option<Bitmap>, String> {
        // Fields are read once their page has a picture.
        Ok(Some(Bitmap {
            width: 1,
            height: 1,
            bgra: vec![255; 4],
        }))
    }
    fn close(&self, _: crate::DocHandle) {}
    fn form_fields(&self, _: crate::DocHandle, page: u32) -> Vec<kitab_core::FormField> {
        if page == 0 { form() } else { Vec::new() }
    }
    fn set_field(&self, _: crate::DocHandle, _: kitab_core::FieldEdit) -> Result<Vec<u32>, String> {
        Ok(Vec::new())
    }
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
    /// Every page holds one letter.
    fn page_chars(&self, _: crate::DocHandle, _: u32) -> Vec<TextChar> {
        vec![TextChar {
            ch: 'a',
            rect: kitab_core::RectPt {
                x: 50.0,
                y: 50.0,
                w: 10.0,
                h: 12.0,
            },
            line: 0,
        }]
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
    fn attachments(
        &self,
        path: &std::path::Path,
        _: Option<&str>,
    ) -> Result<Vec<kitab_core::Attachment>, String> {
        let file = |name: &str, page, object| kitab_core::Attachment {
            name: name.into(),
            description: None,
            size: Some(2048),
            page,
            object,
        };
        Ok(if is_locked(path) {
            vec![file("figures.csv", None, 1), file("photo.jpg", Some(6), 2)]
        } else {
            Vec::new()
        })
    }
    fn save_attachment(
        &self,
        _: &std::path::Path,
        password: Option<&str>,
        file: &kitab_core::Attachment,
        out: &std::path::Path,
    ) -> Result<(), String> {
        assert_eq!(password, Some("kitab"), "opened with its password");
        std::fs::write(out, &file.name).map_err(|e| e.to_string())
    }
    fn merge(&self, _: &[(PathBuf, Option<String>)], _: &std::path::Path) -> Result<u32, String> {
        Err("blank".into())
    }
}

/// Page one's form: drop-downs at the foot of the paper, the second taking
/// typed answers too.
fn form() -> Vec<kitab_core::FormField> {
    let drop_down = |index: u32, x: f32, edit: bool| kitab_core::FormField {
        page: 0,
        index,
        name: format!("number{index}"),
        kind: kitab_core::FieldKind::Choice {
            options: ["One", "Two", "Three", "Four"]
                .map(|s| kitab_core::ChoiceOption {
                    value: s.into(),
                    label: s.into(),
                })
                .into(),
            edit,
            multi: false,
        },
        rect: kitab_core::RectPt {
            x,
            y: 814.0,
            w: 200.0,
            h: 25.0,
        },
        value: "One".into(),
        selected: Vec::new(),
        on: false,
        on_elsewhere: None,
        read_only: false,
    };
    vec![drop_down(0, 60.0, false), drop_down(1, 320.0, true)]
}

/// The window on the first page of the form, all of it showing.
fn form_window(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (ws, cx) = window(cx, true, |_| {});
    let r = reader(&ws, cx);
    r.update(cx, |r, cx| {
        r.set_zoom_mode(kitab_core::ZoomMode::Custom(0.6), cx)
    });
    settle(cx);
    (ws, cx)
}

/// The values filled in and not saved yet.
fn filled(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<crate::recovery::Value> {
    reader(ws, cx)
        .read_with(cx, |r, _| r.unsaved_work())
        .map(|w| w.fields.into_iter().map(|f| f.value).collect())
        .unwrap_or_default()
}

/// GitHub #133: a drop-down at the foot of the paper showed only the rows
/// that fit on the sheet.
#[gpui::test]
fn a_drop_down_at_the_foot_of_the_page_offers_every_option(cx: &mut TestAppContext) {
    let (ws, cx) = form_window(cx);
    press("form-field-0", cx);
    let field = cx.debug_bounds("form-field-0").expect("the field");
    let last = cx.debug_bounds("form-choice-3").expect("the last row");
    assert!(
        last.bottom() <= field.top() || last.top() >= field.bottom(),
        "beside the field: {last:?} {field:?}"
    );
    press("form-choice-3", cx);
    assert_eq!(
        filled(&ws, cx),
        [crate::recovery::Value::Choice("Four".into())]
    );
}

/// GitHub #142: a drop-down that allows typing took only its own options.
#[gpui::test]
fn an_editable_drop_down_takes_a_typed_answer(cx: &mut TestAppContext) {
    let (ws, cx) = form_window(cx);
    press("form-field-1", cx);
    assert!(
        cx.debug_bounds("form-choice-3").is_some(),
        "its options too"
    );
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("Valley");
    cx.simulate_keystrokes("enter");
    settle(cx);
    // The list closed with it: a click where a row was picks nothing.
    let row = cx.debug_bounds("form-choice-3").expect("as last drawn");
    let typed = [crate::recovery::Value::Choice("Valley".into())];
    assert_eq!(filled(&ws, cx), typed);
    click(row.center(), cx);
    assert_eq!(filled(&ws, cx), typed);
}

/// Esc closes a field's list: a click where a row was picks nothing.
#[gpui::test]
fn esc_closes_a_drop_down(cx: &mut TestAppContext) {
    let (ws, cx) = form_window(cx);
    press("form-field-0", cx);
    let row = cx.debug_bounds("form-choice-3").expect("the last row");
    cx.simulate_keystrokes("escape");
    settle(cx);
    click(row.center(), cx);
    assert!(filled(&ws, cx).is_empty());
}

fn is_book(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e == "epub")
}

/// A book of 16 one-page plates, a long chapter and a one-page appendix,
/// with only two contents entries. Narrow, the long chapter takes 23 pages
/// instead of 9, so the appendix moves from page 26 to page 40.
fn book(narrow: bool) -> DocInfo {
    let prose = if narrow { 23 } else { 9 };
    let count = 16 + prose + 1;
    let entry = |page| kitab_core::OutlineItem {
        title: "Part".into(),
        page: Some(page),
        y: None,
        uri: None,
        open: false,
        children: Vec::new(),
    };
    DocInfo {
        format: Format::Epub,
        title: None,
        author: None,
        page_count: count,
        page_sizes: vec![SizePt { w: 400.0, h: 600.0 }; count as usize],
        outline: vec![entry(0), entry(count - 1)],
        permissions: Default::default(),
        encryption: None,
        repaired: false,
        reflowable: true,
        right_to_left: false,
        page_labels: None,
        chapter_starts: (0..=16).chain([count - 1]).collect(),
    }
}

/// What the fake library was last told to remember, by file.
type Saved = std::collections::HashMap<PathBuf, ReadingState>;

thread_local! {
    static SAVED: std::cell::RefCell<Saved> = Default::default();
}

/// A library with the collections Work and Home, which refuses to give one
/// the other's name.
struct Shelves;

impl Library for Shelves {
    fn opened(&self, path: &std::path::Path, _: &DocInfo, _: bool) -> Option<ReadingState> {
        SAVED.with_borrow(|s| s.get(path).copied())
    }
    fn mark_opened(&self, _: &std::path::Path) {}
    fn save_state(&self, path: &std::path::Path, state: ReadingState) {
        SAVED.with_borrow_mut(|s| s.insert(path.to_path_buf(), state));
    }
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
            finished: false,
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
    // Any file that's there: its pages come from `Blank`.
    window_on(cx, doc.then_some("Cargo.toml.pdf"), change)
}

/// [`window`] with the file called `file` open.
fn window_on<'a>(
    cx: &'a mut TestAppContext,
    file: Option<&str>,
    change: impl FnOnce(&mut Style),
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    window_over(cx, file, Arc::new(Shelves), change)
}

/// [`window_on`] with `library` behind it.
fn window_over<'a>(
    cx: &'a mut TestAppContext,
    file: Option<&str>,
    library: Arc<dyn Library>,
    change: impl FnOnce(&mut Style),
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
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
    let files = file.map(in_crate).into_iter().collect();
    let (ws, cx) = cx
        .add_window_view(|window, cx| Workspace::new(Arc::new(Blank), library, files, window, cx));
    cx.simulate_resize(size(px(1180.0), px(860.0)));
    settle(cx);
    (ws, cx)
}

fn in_crate(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(file)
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

fn press(what: &'static str, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(what).unwrap_or_else(|| panic!("no {what}"));
    click(at.center(), cx);
}

/// What the system's password store holds for the locked file.
fn stored(cx: &mut VisualTestContext) -> Option<String> {
    let key = crate::reader::password_key(&in_crate("locked.pdf"));
    let read = cx.update(|_, cx| cx.read_credentials(&key));
    let found = cx.executor().block_test(read).expect("the store answers");
    found.map(|(_, p)| String::from_utf8(p).expect("text"))
}

fn listed(cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| Style::get(cx).saved_passwords.len())
}

/// GitHub #222: a password is kept only when "Remember password" is ticked
/// and it was right; then the file opens without asking.
#[gpui::test]
fn a_password_is_remembered_only_when_asked(cx: &mut TestAppContext) {
    let open = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        reader(ws, cx).read_with(cx, |r, _| r.page_count() > 0)
    };
    {
        let (ws, cx) = window_on(cx, Some("locked.pdf"), |_| {});
        assert!(!open(&ws, cx));
        cx.simulate_keystrokes("k i t a b enter");
        settle(cx);
        assert!(open(&ws, cx));
        assert_eq!((stored(cx), listed(cx)), (None, 0), "not ticked");
    }
    let key;
    {
        let (ws, cx) = window_on(cx, Some("locked.pdf"), |_| {});
        press("password-remember", cx);
        cx.simulate_keystrokes("n o enter");
        settle(cx);
        let asks = reader(&ws, cx).read_with(cx, |r, _| r.asks_password());
        assert_eq!(asks, Some(true), "typed after the tick, and wrong");
        assert_eq!((stored(cx), listed(cx)), (None, 0), "a wrong one");
        cx.simulate_keystrokes("k i t a b enter");
        settle(cx);
        assert!(open(&ws, cx));
        assert_eq!((stored(cx), listed(cx)), (Some("kitab".into()), 1));
        key = cx.update(|_, cx| Style::get(cx).saved_passwords.clone());
    }
    {
        let saved = key.clone();
        let (ws, cx) = window_on(cx, Some("locked.pdf"), move |st| st.saved_passwords = saved);
        assert!(open(&ws, cx), "without asking");
        ws.update(cx, |ws, cx| ws.forget_passwords(cx));
        settle(cx);
        assert_eq!((stored(cx), listed(cx)), (None, 0), "forgotten");
    }
}

/// A remembered password that no longer opens the file is forgotten, and the
/// prompt asks without calling anyone's typing wrong.
#[gpui::test]
fn an_outdated_password_is_forgotten(cx: &mut TestAppContext) {
    let key = crate::reader::password_key(&in_crate("locked.pdf"));
    let write = cx.update(|cx| cx.write_credentials(&key, "locked.pdf", b"old"));
    cx.executor().block_test(write).expect("stored");
    let (ws, cx) = window_on(cx, Some("locked.pdf"), |st| {
        st.saved_passwords = Arc::new(vec![key.clone()]);
    });
    assert_eq!((stored(cx), listed(cx)), (None, 0));
    assert_eq!(
        reader(&ws, cx).read_with(cx, |r, _| r.asks_password()),
        Some(false)
    );
}

/// Private reading keeps nothing, so the prompt has no "Remember password".
#[gpui::test]
fn private_reading_offers_no_remembering(cx: &mut TestAppContext) {
    let (_, cx) = window_on(cx, Some("locked.pdf"), |st| st.private = true);
    assert!(cx.debug_bounds("password-open").is_some());
    assert!(cx.debug_bounds("password-remember").is_none());
}

/// GitHub #223: the Attachments tab shows for a PDF with files inside, and
/// one pinned to a page leads there.
#[gpui::test]
fn attachments_have_a_tab_of_their_own(cx: &mut TestAppContext) {
    {
        let (_, cx) = window(cx, true, |st| st.sidebar_open = true);
        assert!(cx.debug_bounds("pane-paperclip").is_none(), "none inside");
    }
    let (ws, cx) = window_on(cx, Some("locked.pdf"), |st| st.sidebar_open = true);
    cx.simulate_keystrokes("k i t a b enter");
    settle(cx);
    press("pane-paperclip", cx);
    assert!(cx.debug_bounds("attachments-all-0").is_some());
    assert!(cx.debug_bounds("attachment-save-0").is_some());
    assert!(
        cx.debug_bounds("attachment-go-0").is_none(),
        "not on a page"
    );
    press("attachment-go-1", cx);
    let page = reader(&ws, cx).read_with(cx, |r, _| r.current_page());
    assert_eq!(page, 6);
}

/// Save… writes the card's own file where the dialog says, or nothing when
/// it's cancelled; Save all… never replaces a file.
#[gpui::test]
fn attachments_are_saved(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("kitab-attachments-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let (ws, cx) = window_on(cx, Some("locked.pdf"), |st| st.sidebar_open = true);
    cx.simulate_keystrokes("k i t a b enter");
    settle(cx);
    press("pane-paperclip", cx);
    press("attachment-save-1", cx);
    cx.simulate_new_path_selection(|_| None);
    settle(cx);
    assert_eq!(std::fs::read_dir(&dir).expect("read").count(), 0);
    press("attachment-save-1", cx);
    cx.simulate_new_path_selection(|_| Some(dir.join("mine.jpg")));
    settle(cx);
    assert_eq!(read("mine.jpg").as_deref(), Some("photo.jpg"));

    std::fs::write(dir.join("photo.jpg"), "already here").expect("written");
    let r = reader(&ws, cx);
    ws.update(cx, |ws, cx| ws.save_attachments_in(dir.clone(), &r, cx));
    settle(cx);
    assert_eq!(read("photo.jpg").as_deref(), Some("already here"));
    assert_eq!(read("photo (2).jpg").as_deref(), Some("photo.jpg"));
    assert_eq!(read("figures.csv").as_deref(), Some("figures.csv"));
    std::fs::remove_dir_all(&dir).expect("removed");
}

/// The chips under Home's header keep their gap on a shelf with a sort
/// button, which stays at the right edge.
#[gpui::test]
fn homes_shelf_chips_keep_their_gap(cx: &mut TestAppContext) {
    let (_, cx) = window(cx, false, |_| {});
    let chips = ["shelf-0", "shelf-1", "shelf-2", "shelf-3", "shelf-4"];
    for shelf in chips {
        press(shelf, cx);
        let at = chips.map(|c| cx.debug_bounds(c).unwrap_or_else(|| panic!("no {c}")));
        for pair in at.windows(2) {
            assert_eq!(pair[1].left() - pair[0].right(), px(6.0), "on {shelf}");
        }
    }
    let sort = cx.debug_bounds("shelf-sort").expect("Finished has a sort");
    assert_eq!(sort.right(), px(1180.0 - 40.0));
}

/// A menu too tall for the window scrolls: its rows keep their height, and
/// the arrow keys bring the row they pick into view.
#[gpui::test]
fn a_tall_menu_scrolls_instead_of_squashing(cx: &mut TestAppContext) {
    let (_, cx) = window(cx, true, |_| {});
    let row = |i: usize| -> &'static str { format!("menu-row-{i}").leak() };
    let open = |cx: &mut VisualTestContext| {
        cx.simulate_mouse_down(page(), MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(page(), MouseButton::Right, Modifiers::default());
        settle(cx);
    };
    cx.simulate_resize(size(px(1180.0), px(2000.0)));
    settle(cx);
    open(cx);
    let last = (0..80)
        .rev()
        .find(|&i| cx.debug_bounds(row(i)).is_some())
        .expect("rows");
    let first = (0..last)
        .find(|&i| cx.debug_bounds(row(i)).is_some())
        .expect("rows");
    let span = |cx: &mut VisualTestContext| {
        let (a, z) = (cx.debug_bounds(row(first)), cx.debug_bounds(row(last)));
        let (a, z) = (a.expect("first"), z.expect("last"));
        (z.bottom() - a.top(), a.size.height, z)
    };
    let (full, height, _) = span(cx);
    cx.simulate_keystrokes("escape");
    settle(cx);

    cx.simulate_resize(size(px(1180.0), px(420.0)));
    settle(cx);
    open(cx);
    let (short, row_height, below) = span(cx);
    assert_eq!((short, row_height), (full, height), "nothing shrinks");
    assert!(
        below.bottom() > px(420.0),
        "the last row starts out of view"
    );
    // Up from no row picks the last one.
    cx.simulate_keystrokes("up");
    settle(cx);
    let (_, _, shown) = span(cx);
    assert!(shown.bottom() <= px(420.0), "scrolled to: {shown:?}");
}

/// The last session held a pinned file that has since been renamed.
struct Renamed;

impl Library for Renamed {
    fn opened(&self, _: &std::path::Path, _: &DocInfo, _: bool) -> Option<ReadingState> {
        None
    }
    fn mark_opened(&self, _: &std::path::Path) {}
    fn save_state(&self, _: &std::path::Path, _: ReadingState) {}
    fn recent(&self, _: usize) -> Vec<crate::RecentItem> {
        Vec::new()
    }
    fn save_session(&self, _: Vec<SessionTab>) {}
    fn end_session(&self) {}
    fn last_session(&self) -> Vec<SessionTab> {
        let tab = |name: &str, pinned: bool| SessionTab {
            path: in_crate(name),
            active: !pinned,
            pinned,
        };
        vec![tab("Orchard.pdf", true), tab("src/lib.rs", false)]
    }
    fn renamed(&self, old: &std::path::Path, new: &std::path::Path) -> bool {
        old.ends_with("Orchard.pdf") && new.ends_with("Cargo.toml")
    }
}

#[gpui::test]
fn a_renamed_file_keeps_its_pin(cx: &mut TestAppContext) {
    let mut settings = Settings::default();
    settings.animations = false;
    settings.startup = crate::settings::Startup::Restore;
    let theme = kitab_theme::builtin("dark").expect("the dark theme");
    cx.update(|cx| {
        cx.set_global(Style::from_settings(theme, &settings));
        cx.set_global(SettingsSink(Arc::new(|_| {})));
        crate::actions::bind_default_keys(cx);
    });
    // Restored tabs are looked for on disk: these two files are there.
    let renamed = in_crate("Cargo.toml");
    let files = vec![renamed.clone()];
    let (ws, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(Arc::new(Blank), Arc::new(Renamed), files, window, cx)
    });
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx);
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.tabs[0].read(cx).path, renamed);
        assert_eq!(ws.pinned_n, 1);
    });
    // Keys go to the page that shows, with no click on it first.
    let shown = reader(&ws, cx).read_with(cx, gpui::Focusable::focus_handle);
    assert!(cx.update(|window, cx| shown.contains_focused(window, cx)));
}

/// GitHub #201: Ctrl+G swapped to Settings opens it over a document too.
#[gpui::test]
fn a_key_swapped_to_settings_works_on_the_page(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, true, |_| {});
    // What the Shortcuts page writes for that swap.
    let user = crate::keymap::parse(
        r#"[
          { "context": "Reader", "bindings": { "secondary-g": null } },
          { "context": "Workspace", "bindings": { "secondary-g": "OpenSettings" } }
        ]"#,
    )
    .expect("parses");
    cx.update(|_, cx| {
        assert!(crate::keymap::apply(cx, &user).is_empty());
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-g"
    } else {
        "ctrl-g"
    });
    settle(cx);
    assert!(ws.read_with(cx, |ws, _| ws.settings.is_some()));
}

/// A library that has a reading place for whatever is opened.
struct SavedPlace(ReadingState);

impl Library for SavedPlace {
    fn opened(&self, _: &std::path::Path, _: &DocInfo, _: bool) -> Option<ReadingState> {
        Some(self.0)
    }
    fn mark_opened(&self, _: &std::path::Path) {}
    fn save_state(&self, _: &std::path::Path, _: ReadingState) {}
    fn recent(&self, _: usize) -> Vec<crate::RecentItem> {
        Vec::new()
    }
    fn save_session(&self, _: Vec<SessionTab>) {}
    fn end_session(&self) {}
    fn last_session(&self) -> Vec<SessionTab> {
        Vec::new()
    }
}

/// GitHub #217: how far across a wide page was panned is kept and restored.
#[gpui::test]
fn a_wide_pages_sideways_place_is_restored(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, true, |_| {});
    let r = reader(&ws, cx);
    r.update(cx, |r, cx| {
        r.set_zoom_mode(kitab_core::ZoomMode::Custom(3.0), cx)
    });
    settle(cx);
    cx.simulate_keystrokes("right right right");
    settle(cx);
    let saved = r.read_with(cx, |r, _| r.reading_state()).expect("open");
    let Locator::Fixed { x, .. } = saved.locator;
    assert!(x > 1.0, "panned: {x}");

    let (ws, cx) = window_over(
        &mut cx.cx,
        Some("Cargo.toml.pdf"),
        Arc::new(SavedPlace(saved)),
        |_| {},
    );
    let r = reader(&ws, cx);
    let again = r.read_with(cx, |r, _| r.reading_state()).expect("open");
    let Locator::Fixed { x: at, .. } = again.locator;
    assert!((at - x).abs() < 0.5, "{at} was {x}");
}

/// GitHub #139: Back returns from a jump further down the same page.
#[gpui::test]
fn back_returns_from_a_jump_on_the_same_page(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, true, |_| {});
    let r = reader(&ws, cx);
    r.update(cx, |r, cx| {
        r.set_zoom_mode(kitab_core::ZoomMode::Custom(2.0), cx)
    });
    settle(cx);
    let down = |r: &Entity<Reader>, cx: &mut VisualTestContext| {
        let Locator::Fixed { page, y, .. } = r
            .read_with(cx, |r, _| r.reading_state())
            .expect("open")
            .locator;
        (page, y)
    };
    let start = down(&r, cx);
    r.update(cx, |r, cx| r.jump_to_spot(0, None, Some(600.0), cx));
    settle(cx);
    let low = down(&r, cx);
    assert!(low.0 == 0 && low.1 > start.1 + 300.0, "{low:?}");
    cx.simulate_keystrokes("alt-left");
    settle(cx);
    let back = down(&r, cx);
    assert!(back.0 == 0 && (back.1 - start.1).abs() < 1.0, "{back:?}");
    cx.simulate_keystrokes("alt-right");
    settle(cx);
    assert!((down(&r, cx).1 - low.1).abs() < 1.0);
    // Going where the view already is adds nothing.
    r.update(cx, |r, cx| r.jump_to_spot(0, None, Some(600.0), cx));
    cx.simulate_keystrokes("alt-left");
    settle(cx);
    assert!((down(&r, cx).1 - start.1).abs() < 1.0);
}

/// GitHub #179: a link's place across a wide page is brought into view.
#[gpui::test]
fn a_link_across_a_wide_page_pans_to_it(cx: &mut TestAppContext) {
    let (ws, cx) = window_on(cx, Some("wide.pdf"), |_| {});
    let r = reader(&ws, cx);
    r.update(cx, |r, cx| {
        r.set_zoom_mode(kitab_core::ZoomMode::ActualSize, cx)
    });
    settle(cx);
    let across = |x: f32, cx: &mut VisualTestContext| {
        r.update(cx, |r, cx| r.jump_to_spot(1, Some(x), Some(50.0), cx));
        settle(cx);
        let Locator::Fixed { x, .. } = r
            .read_with(cx, |r, _| r.reading_state())
            .expect("open")
            .locator;
        x
    };
    let left = across(70.0, cx);
    let right = across(1840.0, cx);
    assert!(left < -300.0 && right > 300.0, "{left} {right}");
    // Already showing: not moved.
    assert_eq!(across(1850.0, cx), right);
    // And Back returns to the other side.
    cx.simulate_keystrokes("alt-left");
    settle(cx);
    let back = r.read_with(cx, |r, _| r.reading_state()).expect("open");
    let Locator::Fixed { x, .. } = back.locator;
    assert!((x - left).abs() < 1.0, "{x} was {left}");
}

/// GitHub #117: Select all, then highlight, marks pages never looked at, up
/// to a limit, and one undo takes them all back.
#[gpui::test]
fn highlighting_a_select_all_reaches_every_page(cx: &mut TestAppContext) {
    for (file, pages) in [("Cargo.toml.pdf", PAGES as usize), ("long.pdf", 500)] {
        let (ws, cx) = window_on(cx, Some(file), |_| {});
        let r = reader(&ws, cx);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a h"
        } else {
            "ctrl-a h"
        });
        settle(cx);
        let marked = |cx: &mut VisualTestContext| r.read_with(cx, |r, _| r.marked_pages());
        assert_eq!(marked(cx), (0..pages as u32).collect::<Vec<_>>());
        r.update(cx, |r, cx| r.markup_undo(cx));
        settle(cx);
        assert_eq!(marked(cx), Vec::<u32>::new());
        r.update(cx, |r, cx| r.markup_redo(cx));
        settle(cx);
        assert_eq!(marked(cx).len(), pages);
    }
}

/// The book window at `width`, once it has been laid out there.
fn resize_book(width: f32, cx: &mut VisualTestContext) {
    cx.simulate_resize(size(px(width), px(860.0)));
    settle(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    settle(cx);
}

fn shown(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (usize, usize) {
    let r = reader(ws, cx);
    r.read_with(cx, |r, _| (r.current_page(), r.page_count()))
}

/// GitHub #194: a resize keeps the chapter being read, however much the
/// chapters around it grow.
#[gpui::test]
fn a_resized_book_stays_in_its_chapter(cx: &mut TestAppContext) {
    let (ws, cx) = window_on(cx, Some("a.epub"), |_| {});
    reader(&ws, cx).update(cx, |r, cx| r.jump(12, cx));
    settle(cx);
    resize_book(600.0, cx);
    assert_eq!(shown(&ws, cx), (12, 40));
}

/// GitHub #150: Back goes to the passage that was left, not to its old page
/// number in the new layout.
#[gpui::test]
fn back_finds_its_passage_after_a_resize(cx: &mut TestAppContext) {
    let (ws, cx) = window_on(cx, Some("a.epub"), |_| {});
    let r = reader(&ws, cx);
    r.update(cx, |r, cx| r.jump(25, cx));
    settle(cx);
    r.update(cx, |r, cx| r.jump(2, cx));
    settle(cx);
    resize_book(600.0, cx);
    r.update(cx, |r, cx| r.history(true, cx));
    settle(cx);
    assert_eq!(shown(&ws, cx), (39, 40));
}

/// GitHub #192: a book closed and reopened at another width comes back to
/// the chapter it was closed in.
#[gpui::test]
fn a_reopened_book_finds_its_chapter_at_another_width(cx: &mut TestAppContext) {
    let (ws, cx) = window_on(cx, Some("b.epub"), |_| {});
    // A second tab, so closing the book doesn't go to Home.
    for file in ["Cargo.toml.pdf", "b.epub"] {
        ws.update_in(cx, |ws, window, cx| ws.open_tab(in_crate(file), window, cx));
        settle(cx);
    }
    resize_book(600.0, cx);
    reader(&ws, cx).update(cx, |r, cx| r.jump(12, cx));
    settle(cx);
    cx.simulate_keystrokes("secondary-w");
    settle(cx);
    resize_book(1180.0, cx);
    cx.simulate_keystrokes("secondary-shift-t");
    resize_book(1180.0, cx);
    assert_eq!(shown(&ws, cx), (12, 26));
}

/// GitHub #180: GPUI's own prompt (Linux without a native one) must wrap a
/// long list of files inside its box, not cut it off.
#[gpui::test]
fn the_fallback_prompt_wraps_a_long_detail(cx: &mut TestAppContext) {
    let (_ws, cx) = window(cx, false, |_| {});
    let detail = "meeting-notes.md, weekly-plan.md, inventory.md, ".repeat(3);
    let _answer = cx.update(|window, cx| {
        cx.set_prompt_builder(gpui::fallback_prompt_renderer);
        window.prompt(
            gpui::PromptLevel::Info,
            "Kitab closed unexpectedly",
            Some(&detail),
            &["Restore", "Let them go"],
            cx,
        )
    });
    settle(cx);
    let shown = cx.debug_bounds("prompt-detail").expect("the detail shows");
    // The box is 288 px with 12 px of padding on each side.
    assert!(shown.size.width <= px(264.0), "{:?}", shown.size);
    assert!(shown.size.height > px(40.0), "{:?}", shown.size);
}

/// GitHub #182: a link to a heading in another file goes to the heading,
/// whether that file was closed or already had a tab.
#[gpui::test]
fn a_link_to_another_files_heading_goes_to_it(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("kitab-182-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let paragraphs: String = (0..35).map(|i| format!("Paragraph {i}.\n\n")).collect();
    std::fs::write(
        dir.join("index.md"),
        "# Index\n\n[go](chapter.md#destination)\n",
    )
    .expect("written");
    std::fs::write(
        dir.join("chapter.md"),
        format!("# Chapter\n\n{paragraphs}## Destination\n\nArrival.\n\n{paragraphs}"),
    )
    .expect("written");
    let index = dir.join("index.md");
    let (ws, cx) = window_on(cx, index.to_str(), |_| {});
    let follow = |cx: &mut VisualTestContext| {
        let r = reader(&ws, cx);
        r.update(cx, |r, cx| r.md_follow("chapter.md#destination", cx));
        settle(cx);
        reader(&ws, cx).read_with(cx, |r, _| (r.path.clone(), r.current_page()))
    };
    // The heading follows the title and 35 paragraphs.
    let (path, at) = follow(cx);
    assert!(path.ends_with("chapter.md"), "{path:?}");
    assert_eq!(at, 36, "a file that wasn't open");
    reader(&ws, cx).update(cx, |r, cx| r.jump(3, cx));
    settle(cx);
    ws.update_in(cx, |ws, window, cx| ws.open_tab(index.clone(), window, cx));
    settle(cx);
    assert_eq!(follow(cx).1, 36, "a tab already open");
    std::fs::remove_dir_all(&dir).expect("removed");
}

/// GitHub #90: the status bar says how far through the document is, by the
/// same sum as Home's Continue reading, and apart from the zoom.
#[gpui::test]
fn the_status_bar_says_how_much_is_read(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, true, |st| st.status_items.zoom = true);
    let r = reader(&ws, cx);
    r.update(cx, |r, cx| r.jump(PAGES as usize / 2, cx));
    settle(cx);
    let (right, progress, zoom) = cx.update(|_, cx| {
        let st = cx.global::<Style>().clone();
        let r = r.read(cx);
        let progress = r.reading_state().expect("open").progress;
        (
            r.status_right(st.status_items, &st),
            progress,
            r.zoom_percent(),
        )
    });
    let read = (progress * 100.0).round();
    assert!(read > 0.0 && read < 100.0);
    assert_eq!(right.len(), 3, "{right:?}");
    assert_eq!(right[1], format!("{read} % read"));
    assert_eq!(right[2], format!("{zoom} %"));
}

fn open(ws: &Entity<Workspace>, name: &str, cx: &mut VisualTestContext) {
    let path = in_crate(name);
    ws.update_in(cx, |ws, window, cx| ws.open_tab(path, window, cx));
    settle(cx);
}

/// The open tabs' names, in the strip's order.
fn names(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    ws.read_with(cx, |ws, cx| {
        ws.tabs
            .iter()
            .map(|t| t.read(cx).title().to_string())
            .collect()
    })
}

/// Tabs are as wide as each other whatever their names, at any window size,
/// and scroll only when they'd get too narrow.
#[gpui::test]
fn tabs_are_all_as_wide(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, false, |_| {});
    let long = "A very long name that would never fit in the width of one tab.pdf";
    let mut seen = std::collections::HashSet::new();
    for n in 1..=9 {
        open(
            &ws,
            &if n % 2 == 1 {
                format!("{n}.pdf")
            } else {
                format!("{n} {long}")
            },
            cx,
        );
        for width in [1180.0, 900.0, 1500.0, 1337.0, 2560.0] {
            cx.simulate_resize(size(px(width), px(860.0)));
            settle(cx);
            let (w, scrolls) = ws.read_with(cx, |ws, _| (ws.tab_w, ws.tabs_overflow()));
            assert!(
                (120.0..=220.5).contains(&w) || scrolls,
                "{n} at {width}: {w}"
            );
            assert!(!scrolls || w < 220.0, "{n} at {width}: {w} and it scrolls");
            for ix in 0..n {
                let name: &'static str = Box::leak(format!("tab-{ix}").into_boxed_str());
                let tab = cx.debug_bounds(name).expect(name);
                let off = (f32::from(tab.size.width) - w).abs();
                assert!(off < 1.0, "{n} at {width}: {name} is {tab:?}, not {w}");
            }
            // The same again: it has settled.
            settle(cx);
            let again = ws.read_with(cx, |ws, _| (ws.tab_w, ws.tabs_overflow()));
            assert_eq!(again, (w, scrolls), "{n} at {width}");
            seen.insert((w == 220.0, scrolls));
        }
    }
    // Roomy, sharing and scrolling all came up.
    assert_eq!(seen.len(), 3, "{seen:?}");
}

/// Draw until nothing in the tabs moves, noting `see` at each frame.
fn frames<T>(
    ws: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    see: impl Fn(&mut VisualTestContext) -> T,
) -> Vec<T> {
    let mut out = Vec::new();
    for _ in 0..200 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        out.push(see(cx));
        if ws.read_with(cx, |ws, _| {
            ws.tab_ghosts.is_empty() && ws.tab_widen.is_none() && ws.fresh_tabs.is_empty()
        }) {
            return out;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    panic!("the tabs never settled");
}

/// `at` goes one way, between `before` and `end`, with `slack`.
fn glides(at: &[f32], before: f32, end: f32, slack: f32, what: &str) {
    let what = format!("{what}: {before}, {at:?}, {end}");
    let (lo, hi) = (before.min(end) - slack, before.max(end) + slack);
    assert!(at.iter().all(|x| (lo..=hi).contains(x)), "path, {what}");
    let dir = if end < before { -1.0 } else { 1.0 };
    let onward = at.windows(2).all(|w| (w[1] - w[0]) * dir >= -1.5);
    assert!(onward, "way, {what}");
}

/// Tabs in the sidebar close, open and get pinned without the rows after
/// them jumping, and the list always has just the room it takes.
#[gpui::test]
fn sidebar_tabs_glide(cx: &mut TestAppContext) {
    crate::motion::set_on_screen();
    let (ws, cx) = window(cx, false, |st| st.tabs = TabsAt::Sidebar);
    for i in 0..5 {
        open(&ws, &format!("{i}.pdf"), cx);
    }
    cx.update(|_, cx| cx.global_mut::<Style>().animations = true);
    ws.update(cx, |ws, _| ws.fresh_tabs.clear());
    settle(cx);
    type Change<'a> = &'a dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>);
    let changes: [(&str, Change); 6] = [
        ("pin the first", &|ws, _, cx| ws.pin_tab(2, cx)),
        ("pin another", &|ws, _, cx| ws.pin_tab(4, cx)),
        ("close", &|ws, window, cx| ws.force_close_tab(2, window, cx)),
        ("open", &|ws, window, cx| {
            ws.open_tab(in_crate("new.pdf"), window, cx)
        }),
        ("unpin", &|ws, _, cx| ws.unpin_tab(0, cx)),
        ("close the last pinned", &|ws, window, cx| {
            ws.force_close_tab(0, window, cx)
        }),
    ];
    for (what, change) in changes {
        let see = |cx: &mut VisualTestContext| {
            let list = cx.debug_bounds("vtabs").expect("the list").size.height;
            let room = cx.debug_bounds("vtabs-room").expect("its room").size.height;
            (f32::from(list), f32::from(room))
        };
        let before = see(cx);
        ws.update_in(cx, |ws, window, cx| change(ws, window, cx));
        let at = frames(&ws, cx, see);
        settle(cx);
        let end = see(cx);
        for (list, room) in &at {
            assert!((list + VTABS_FOOT - room).abs() < 1.1, "{what}: {at:?}");
        }
        let rooms: Vec<f32> = at.iter().map(|a| a.1).collect();
        // Pinning takes a row out as it puts one in: as tall throughout.
        glides(&rooms, before.1, end.1, 1.5, what);
    }
}

/// Pinning, unpinning and closing pinned tabs: the strip after them glides.
#[gpui::test]
fn pinned_tabs_glide(cx: &mut TestAppContext) {
    crate::motion::set_on_screen();
    let (ws, cx) = window(cx, false, |_| {});
    cx.simulate_resize(size(px(1920.0), px(860.0)));
    for i in 0..5 {
        open(&ws, &format!("{i}.pdf"), cx);
    }
    cx.update(|_, cx| cx.global_mut::<Style>().animations = true);
    ws.update(cx, |ws, _| ws.fresh_tabs.clear());
    settle(cx);
    let left = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |ws, _| f32::from(ws.tab_scroll.bounds().left()))
    };
    type Change<'a> = &'a dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>);
    let changes: [(&str, Change); 6] = [
        ("pin the first", &|ws, _, cx| ws.pin_tab(2, cx)),
        ("pin another", &|ws, _, cx| ws.pin_tab(4, cx)),
        ("unpin", &|ws, _, cx| ws.unpin_tab(0, cx)),
        ("pin again", &|ws, _, cx| ws.pin_tab(1, cx)),
        ("close one", &|ws, window, cx| {
            ws.force_close_tab(0, window, cx)
        }),
        ("close the last", &|ws, window, cx| {
            ws.force_close_tab(0, window, cx)
        }),
    ];
    for (what, change) in changes {
        let before = left(cx);
        ws.update_in(cx, |ws, window, cx| change(ws, window, cx));
        let at = frames(&ws, cx, left);
        settle(cx);
        let end = left(cx);
        assert!((end - before).abs() > 100.0, "{what}: {before} to {end}");
        glides(&at, before, end, 1.5, what);
        // Its last step is a small one.
        if at.len() > 6 {
            assert!(
                (at[at.len() - 2] - end).abs() < 6.0,
                "{what}: {at:?}, {end}"
            );
        }
    }
}

/// The bar over picked cards leaves as it came, then is gone.
#[gpui::test]
fn the_pick_bar_leaves_then_goes(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, false, |_| {});
    cx.update(|_, cx| cx.global_mut::<Style>().animations = true);
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        // (GPUI keeps the bounds of what is no longer drawn.)
        cx.debug_bounds("home-pick-bar").is_some() && ws.read_with(cx, |ws, _| ws.picks_bar())
    };
    let book = in_crate("a.pdf");
    assert!(!shown(cx));
    ws.update(cx, |ws, cx| ws.pick_toggle(&book, cx));
    assert!(shown(cx));
    ws.update(cx, |ws, cx| ws.pick_none(cx));
    assert!(shown(cx), "on its way out");
    // Picked again meanwhile: it stays.
    ws.update(cx, |ws, cx| ws.pick_toggle(&book, cx));
    assert!(shown(cx));
    cx.executor().advance_clock(crate::motion::BASE * 2);
    cx.run_until_parked();
    assert!(shown(cx), "still picked");
    ws.update(cx, |ws, cx| ws.pick_none(cx));
    assert!(shown(cx));
    cx.executor().advance_clock(crate::motion::BASE * 2);
    cx.run_until_parked();
    assert!(!shown(cx), "gone");
}

/// A deleted row stays among the others while it closes, then goes.
#[gpui::test]
fn a_deleted_row_closes_in_its_place(cx: &mut TestAppContext) {
    let (ws, _) = window(cx, false, |_| {});
    let id = ws.entity_id();
    let mut rows = LeavingRows::<char>::default();
    let drawn = |rows: &LeavingRows<char>| {
        for i in 0..4 {
            rows.heights.borrow_mut().insert(i, 30.0);
        }
    };
    let shown = |rows: &mut LeavingRows<char>, now: &str| -> String {
        rows.with(id, now.chars().collect())
            .into_iter()
            .map(|(c, gone)| {
                if gone.is_some() {
                    c.to_ascii_uppercase()
                } else {
                    c
                }
            })
            .collect()
    };
    drawn(&rows);
    rows.leave(id, 1, 'b');
    assert_eq!(shown(&mut rows, "acd"), "aBcd");
    // Another before it, and the last, meanwhile.
    drawn(&rows);
    rows.leave(id, 0, 'a');
    assert_eq!(shown(&mut rows, "cd"), "ABcd");
    drawn(&rows);
    rows.leave(id, 1, 'd');
    assert_eq!(shown(&mut rows, "c"), "ABcD");
    std::thread::sleep(crate::motion::BASE);
    assert_eq!(shown(&mut rows, "c"), "c");
}

/// Home and back leaves the tabs where they were, though Home has fewer
/// buttons in the title bar.
#[gpui::test]
fn tabs_keep_their_width_on_home(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, false, |_| {});
    for n in 1..=12 {
        open(&ws, &format!("{n}.pdf"), cx);
        for width in [900.0, 1180.0, 1500.0, 1920.0] {
            cx.simulate_resize(size(px(width), px(860.0)));
            settle(cx);
            let place = |cx: &mut VisualTestContext| {
                let all: Vec<_> = (0..n)
                    .map(|i| cx.debug_bounds(Box::leak(format!("tab-{i}").into_boxed_str())))
                    .collect();
                (all, ws.read_with(cx, |ws, _| ws.tab_scroll.bounds()))
            };
            let before = place(cx);
            ws.update_in(cx, |ws, window, cx| ws.show_home(window, cx));
            settle(cx);
            assert_eq!(place(cx), before, "{n} at {width}: Home");
            ws.update_in(cx, |ws, window, cx| ws.activate(n - 1, window, cx));
            settle(cx);
            assert_eq!(place(cx), before, "{n} at {width}: back");
        }
    }
}

/// Closed tabs narrow away without a jump: the tab after them never moves
/// back and is in its final place before they're gone, and the strip never
/// gets narrower than it ends up.
#[gpui::test]
fn closing_tabs_glide(cx: &mut TestAppContext) {
    // Roomy (the tabs keep their width), sharing (they widen), scrolled to
    // the end and then fitting, and scrolled throughout. The scroll arrows
    // leave when the rest fits, which gives the strip their room at once.
    for (n, start, slack) in [
        (3, 1920.0, 2.0),
        (4, 1180.0, 2.0),
        (7, 1180.0, 60.0),
        (14, 1180.0, 2.0),
    ] {
        // The first in the strip, and ones in the middle; with Kitab's own
        // window buttons and without.
        for (ix, framed) in [(0, false), (1, false), (0, true), (1, true)] {
            let mut own = cx.clone();
            let (ws, cx) = window(&mut own, false, |_| {});
            ws.update(cx, |ws, _| ws.framed = framed);
            cx.simulate_resize(size(px(start), px(860.0)));
            for i in 0..n {
                open(&ws, &format!("{i}.pdf"), cx);
            }
            let left = |name, cx: &mut VisualTestContext| {
                f32::from(cx.debug_bounds(name).expect(name).left())
            };
            let strip = |cx: &mut VisualTestContext| {
                ws.read_with(cx, |ws, _| f32::from(ws.tab_scroll.bounds().size.width))
            };
            let (was, now) = [("tab-2", "tab-0"), ("tab-3", "tab-1")][ix];
            if ix + 2 >= n {
                continue;
            }
            let before = left(was, cx);
            cx.update(|_, cx| cx.global_mut::<Style>().animations = true);
            // Just opened, they would all grow in now.
            ws.update(cx, |ws, _| ws.fresh_tabs.clear());
            // Two at once: each has its own way out.
            ws.update_in(cx, |ws, window, cx| {
                ws.force_close_tab(ix, window, cx);
                ws.force_close_tab(ix, window, cx);
            });
            assert_eq!(ws.read_with(cx, |ws, _| ws.tab_ghosts.len()), 2);
            let (mut at, mut widths) = (Vec::new(), Vec::new());
            for _ in 0..200 {
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
                at.push(left(now, cx));
                widths.push(strip(cx));
                if ws.read_with(cx, |ws, _| {
                    ws.tab_ghosts.is_empty() && ws.tab_widen.is_none()
                }) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            assert!(
                ws.read_with(cx, |ws, _| ws.tab_ghosts.is_empty()),
                "they went"
            );
            settle(cx);
            let (end, room) = (left(now, cx), strip(cx));
            let what = format!(
                "{n} tabs, {ix}, {framed}: {before}, {at:?}, {end}; strip {widths:?}, {room}"
            );
            // However late the first frame: on the way from there to here.
            let (lo, hi) = (before.min(end) - slack, before.max(end) + slack);
            assert!(at.iter().all(|x| (lo..=hi).contains(x)), "path: {what}");
            // One way only (either: a scrolled strip can come from the left).
            let dir = (end - at[0]).signum();
            assert!(
                at.windows(2).all(|w| (w[1] - w[0]) * dir >= -1.5),
                "way: {what}"
            );
            assert!(widths.iter().all(|w| *w >= room - 2.0), "strip: {what}");
            // The last frame of another: nothing is left to jump.
            if n > 4 {
                let nearly =
                    std::time::Instant::now() - (crate::motion::BASE - Duration::from_millis(12));
                ws.update_in(cx, |ws, window, cx| {
                    ws.force_close_tab(0, window, cx);
                    ws.tab_ghosts[0].run.started = Some(nearly);
                    if let Some((_, run)) = &mut ws.tab_widen {
                        run.started = Some(nearly);
                    }
                });
                cx.run_until_parked();
                let last = left("tab-0", cx);
                std::thread::sleep(Duration::from_millis(15));
                settle(cx);
                let gone = left("tab-0", cx);
                assert!((last - gone).abs() < 2.0, "end: {last}, {gone}; {what}");
            }
        }
    }
}

/// The last tab, in front, is wholly in view: the strip is at its end, with
/// no sign of more tabs that way.
#[gpui::test]
fn the_last_tab_shows_to_its_edge(cx: &mut TestAppContext) {
    for limit in [None, Some(10)] {
        let mut own = cx.clone();
        let (ws, cx) = window(&mut own, false, |st| st.tab_limit = limit);
        for width in [985.0, 1180.0, 1337.0] {
            cx.simulate_resize(size(px(width), px(660.0)));
            settle(cx);
            for n in 0..14 {
                open(&ws, &format!("{width} {n}.pdf"), cx);
                let (off, max) = ws.read_with(cx, |ws, _| {
                    let s = &ws.tab_scroll;
                    (-f32::from(s.offset().x), f32::from(s.max_offset().width))
                });
                assert!(
                    max - off <= TAB_ROUNDING,
                    "{limit:?}, {width}, tab {n}: {off} of {max}"
                );
            }
        }
    }
}

/// Settings › Appearance › Tabs › Limit open tabs: the tab used longest ago
/// goes, not a pinned one, and it can come back.
#[gpui::test]
fn a_limit_on_tabs_closes_the_one_used_longest_ago(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, false, |st| st.tab_limit = Some(5));
    for n in 1..=5 {
        open(&ws, &format!("{n}.pdf"), cx);
    }
    assert_eq!(names(&ws, cx), ["1", "2", "3", "4", "5"]);
    ws.update_in(cx, |ws, window, cx| {
        ws.pin_tab(0, cx);
        // 2 was used since 3 was.
        ws.activate(1, window, cx);
    });
    open(&ws, "6.pdf", cx);
    assert_eq!(names(&ws, cx), ["1", "2", "4", "5", "6"]);
    assert_eq!(reader(&ws, cx).read_with(cx, |r, _| r.title()), "6");
    ws.read_with(cx, |ws, _| assert!(ws.tools.toast.is_some(), "it says so"));
    ws.update_in(cx, |ws, window, cx| ws.reopen_closed(window, cx));
    settle(cx);
    assert_eq!(names(&ws, cx), ["1", "2", "5", "6", "3"]);

    // One already open is only turned to.
    open(&ws, "5.pdf", cx);
    assert_eq!(names(&ws, cx).len(), 5);
    // No limit: as many as you like.
    ws.update(cx, |ws, cx| ws.change_style(&|s| s.tab_limit = None, cx));
    open(&ws, "7.pdf", cx);
    assert_eq!(names(&ws, cx).len(), 6);
}

/// Forty tabs from the last session, on a drive that's away (kept).
struct Forty;
impl Library for Forty {
    fn opened(&self, _: &std::path::Path, _: &DocInfo, _: bool) -> Option<ReadingState> {
        None
    }
    fn mark_opened(&self, _: &std::path::Path) {}
    fn save_state(&self, _: &std::path::Path, _: ReadingState) {}
    fn recent(&self, _: usize) -> Vec<crate::RecentItem> {
        Vec::new()
    }
    fn save_session(&self, _: Vec<SessionTab>) {}
    fn end_session(&self) {}
    fn last_session(&self) -> Vec<SessionTab> {
        let tab = |i: usize| SessionTab {
            path: PathBuf::from(format!("/no such drive/books/{i}.pdf")),
            active: i == 5,
            pinned: i == 0,
        };
        (0..40).map(tab).collect()
    }
}

/// A session larger than the limit comes back with the pinned tab and the
/// one that showed; without a limit, all of it.
#[gpui::test]
fn a_restored_session_keeps_to_the_limit(cx: &mut TestAppContext) {
    for limit in [None, Some(30)] {
        let mut own = cx.clone();
        let (ws, cx) = window_over(&mut own, None, Arc::new(Forty), |st| {
            st.startup = crate::settings::Startup::Restore;
            st.tab_limit = limit;
        });
        cx.executor().advance_clock(Duration::from_millis(400));
        settle(cx);
        let open = names(&ws, cx);
        let want: Vec<String> = match limit {
            None => (0..40).map(|i| i.to_string()).collect(),
            Some(_) => [0, 5]
                .into_iter()
                .chain(12..40)
                .map(|i| i.to_string())
                .collect(),
        };
        assert_eq!(open, want, "{limit:?}");
        ws.read_with(cx, |ws, cx| {
            assert_eq!(ws.pinned_n, 1);
            assert_eq!(ws.active_reader().unwrap().read(cx).title(), "5");
        });
    }
}

/// Limit remembered tabs: all stay open, and the ones used last are saved
/// for the next start, with the pinned ones and the one showing.
#[gpui::test]
fn a_limit_on_remembered_tabs_keeps_the_last_used(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, false, |_| {});
    for n in 1..=8 {
        open(&ws, &format!("{n}.pdf"), cx);
    }
    let saved = |cx: &mut VisualTestContext| -> Vec<(String, bool)> {
        ws.read_with(cx, |ws, cx| {
            let name = |t: &SessionTab| t.path.file_stem().unwrap().to_string_lossy().to_string();
            let tabs = ws.session_tabs(cx);
            tabs.iter().map(|t| (name(t), t.active)).collect()
        })
    };
    assert_eq!(saved(cx).len(), 8, "every tab without a limit");
    ws.update_in(cx, |ws, window, cx| {
        ws.change_style(&|s| s.tab_memory = Some(5), cx);
        ws.pin_tab(0, cx);
        ws.activate(2, window, cx);
    });
    settle(cx);
    let want = [
        ("1", false),
        ("3", true),
        ("6", false),
        ("7", false),
        ("8", false),
    ];
    assert_eq!(saved(cx), want.map(|(n, on)| (n.to_string(), on)));
    assert_eq!(names(&ws, cx).len(), 8, "none closed");
}

/// Scrolling a page leaves the tabs alone, wherever they're listed: drawing
/// each of them again made every frame dearer the more were open. What they
/// show still follows the documents.
#[gpui::test]
fn scrolling_doesnt_draw_the_tabs_again(cx: &mut TestAppContext) {
    for at in [TabsAt::Top, TabsAt::Sidebar] {
        let mut own = cx.clone();
        let (ws, cx) = window(&mut own, true, |st| st.tabs = at);
        // Enough for the strip along the top to run past its room.
        for path in (0..12).map(|i| in_crate(&format!("Notes {i}.pdf"))) {
            ws.update_in(cx, |ws, window, cx| ws.open_tab(path, window, cx));
            settle(cx);
        }
        let draws = |cx: &mut VisualTestContext| {
            ws.read_with(cx, |ws, _| ws.title_part.draws + ws.vtabs_part.draws)
        };
        let r = reader(&ws, cx);
        let scroll = |dy: f32, cx: &mut VisualTestContext| {
            r.update(cx, |r, cx| r.bench_scroll(dy, cx));
        };
        scroll(1.0, cx);
        scroll(1.0, cx);
        let before = draws(cx);
        for _ in 0..20 {
            scroll(1.0, cx);
        }
        assert_eq!(draws(cx), before, "{at:?}: a few pixels on the same page");
        if at == TabsAt::Top {
            let strip = ws.read_with(cx, |ws, _| ws.tab_scroll.bounds());
            assert!(strip.right() < px(1180.0), "within the window: {strip:?}");
        }

        // Another page: the sidebar's list says which.
        r.update(cx, |r, cx| r.jump(3, cx));
        settle(cx);
        if at == TabsAt::Sidebar {
            assert!(draws(cx) > before, "its page number");
            let (list, room) = (cx.debug_bounds("vtabs"), cx.debug_bounds("vtabs-room"));
            let (list, room) = (list.expect("the list"), room.expect("its room"));
            assert_eq!(list.size.height + px(VTABS_FOOT), room.size.height);
        }
        // Another tab in front, another theme's look, a tab gone.
        type Change<'a> = &'a dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>);
        let changes: [Change; 3] = [
            &|ws, window, cx| ws.activate(0, window, cx),
            &|ws, _, cx| ws.change_style(&|s: &mut Style| s.tab_count = !s.tab_count, cx),
            &|ws, window, cx| ws.close_tab(1, window, cx),
        ];
        for (i, change) in changes.iter().enumerate() {
            let before = draws(cx);
            ws.update_in(cx, |ws, window, cx| change(ws, window, cx));
            cx.run_until_parked();
            assert!(draws(cx) > before, "{at:?}: change {i}");
        }
    }
}

/// What one frame of scrolling costs as tabs pile up. Not a check, a
/// measurement (docs/perf):
/// `cargo test --release -p kitab-ui frame_cost -- --ignored --nocapture`
#[gpui::test]
#[ignore = "a measurement"]
fn frame_cost_by_open_tabs(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("kitab-frame-cost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let prose = "Some *plain* words, a [link](https://example.com) and `code`, for a few lines of text that wrap in the page.\n\n- one\n- two\n\n## A heading\n\n".repeat(200);
    let file = |i: usize| {
        let ext = if i.is_multiple_of(2) { "md" } else { "pdf" };
        let path = dir.join(format!("Quarterly planning notes {i}.{ext}"));
        std::fs::write(&path, &prose).expect("written");
        path
    };
    for at in [TabsAt::Top, TabsAt::Sidebar] {
        for tabs in [1usize, 2, 10, 20, 40] {
            let mut own = cx.clone();
            let (ws, cx) = window(&mut own, false, |st| st.tabs = at);
            // The Markdown file last, so it is the one shown.
            for i in (0..tabs).rev() {
                let path = file(i);
                ws.update_in(cx, |ws, window, cx| ws.open_tab(path, window, cx));
                settle(cx);
            }
            let r = reader(&ws, cx);
            let mut costs = Vec::new();
            for afresh in [true, false] {
                ws.update(cx, |ws, cx| {
                    ws.title_part.afresh = afresh;
                    ws.vtabs_part.afresh = afresh;
                    cx.notify();
                });
                let mut took: Vec<f64> = (0..600)
                    .map(|i| {
                        let t = std::time::Instant::now();
                        let dy = if i % 100 < 50 { 7.0 } else { -7.0 };
                        r.update(cx, |r, cx| r.bench_scroll(dy, cx));
                        t.elapsed().as_secs_f64() * 1000.0
                    })
                    .collect();
                took.sort_by(f64::total_cmp);
                costs.push((took[300], took[570]));
            }
            eprintln!(
                "{at:?} {tabs:>2} tabs: drawn each frame {:.2} ms (95 % {:.2}), reused {:.2} ms (95 % {:.2})",
                costs[0].0, costs[0].1, costs[1].0, costs[1].1,
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
