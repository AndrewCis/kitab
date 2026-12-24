// SPDX-License-Identifier: AGPL-3.0-or-later

//! Behaviour tests for the store: the library, moved files, reading state,
//! recents, sessions, closed tabs and bookmarks.

// Test helpers outside #[test] fns panic on purpose: a failed setup is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::time::Instant;

use kitab_core::{Format, Locator, ReadingState, ZoomMode};
use kitab_store::{
    DocMeta, DocumentId, FileIdentity, MAX_CLOSED_TABS, MAX_SESSIONS, Store, TabRecord, identify,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/pdf")
        .join(name)
}

fn pdf_meta(title: &str) -> DocMeta {
    DocMeta {
        format: Format::Pdf,
        title: Some(title.to_string()),
        author: Some("Kitab".to_string()),
        pages: Some(3),
    }
}

fn state(page: u32, zoom: ZoomMode) -> ReadingState {
    ReadingState {
        locator: Locator::Fixed {
            page,
            x: 0.0,
            y: 123.5,
        },
        zoom,
        rotation: 0,
        progress: 0.5,
        spread: None,
        book: None,
    }
}

/// Add a document at `path` (which must exist) and open it.
fn add(store: &mut Store, path: &Path, title: &str) -> DocumentId {
    let ident = identify(path).unwrap();
    let id = store
        .upsert_document(&ident, path, &pdf_meta(title))
        .unwrap();
    store.mark_opened(id).unwrap();
    id
}

/// A synthetic identity for documents that do not exist on disk.
fn fake_ident(n: u64) -> FileIdentity {
    FileIdentity {
        file_key: Some(format!("u:1:{n:x}")),
        quick_hash: n.wrapping_mul(0x9e37_79b9_7f4a_7c15),
        size: 1000 + n,
        mtime_ms: Some(0),
    }
}

/// An open that read the file takes a removed title off the library's row; a
/// scan that read nothing leaves it.
#[test]
fn only_a_real_open_clears_a_title() {
    let mut store = Store::open_in_memory().unwrap();
    let ident = fake_ident(1);
    let path = Path::new("/a.pdf");
    let id = store
        .upsert_document(&ident, path, &pdf_meta("Old title"))
        .unwrap();
    let bare = DocMeta::new(Format::Pdf);
    store.upsert_document(&ident, path, &bare).unwrap();
    let title = |s: &Store| s.document(id).unwrap().unwrap().title;
    assert_eq!(title(&store).as_deref(), Some("Old title"));
    store.set_description(id, &bare).unwrap();
    assert_eq!(title(&store), None);
}

#[test]
fn rename_keeps_reading_state() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("book.pdf");
    std::fs::copy(fixture("01-text-outline.pdf"), &original).unwrap();

    let mut store = Store::open(&dir.path().join("kitab.db")).unwrap();
    let id = add(&mut store, &original, "Book");
    let saved = state(4, ZoomMode::FitWidth);
    store.save_reading_state(id, &saved).unwrap();
    store
        .add_bookmark(id, &saved.locator, "Where I was")
        .unwrap();

    let renamed = dir.path().join("sub").join("renamed book.pdf");
    std::fs::create_dir_all(renamed.parent().unwrap()).unwrap();
    std::fs::rename(&original, &renamed).unwrap();

    let ident = identify(&renamed).unwrap();
    let again = store
        .upsert_document(&ident, &renamed, &DocMeta::new(Format::Pdf))
        .unwrap();
    assert_eq!(again, id, "renamed file is the same document");
    assert_eq!(store.reading_state(again).unwrap(), Some(saved));
    assert_eq!(store.bookmarks(again).unwrap().len(), 1);

    let doc = store.document(id).unwrap().unwrap();
    assert_eq!(doc.path, renamed);
    assert_eq!(
        doc.title.as_deref(),
        Some("Book"),
        "absent metadata keeps the old title"
    );
    assert!(store.document_by_path(&original).unwrap().is_none());
}

#[test]
fn move_across_volumes_is_found_by_quick_hash() {
    // A cross-volume move changes the file id; the quick hash still matches.
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("a.pdf");
    std::fs::copy(fixture("01-text-outline.pdf"), &original).unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let id = add(&mut store, &original, "A");
    store
        .save_reading_state(id, &state(2, ZoomMode::FitPage))
        .unwrap();

    let moved = dir.path().join("b.pdf");
    std::fs::copy(&original, &moved).unwrap(); // new file id, same bytes
    std::fs::remove_file(&original).unwrap();

    let ident = identify(&moved).unwrap();
    let again = store
        .upsert_document(&ident, &moved, &DocMeta::new(Format::Pdf))
        .unwrap();
    assert_eq!(again, id);
    assert_eq!(
        store.reading_state(id).unwrap(),
        Some(state(2, ZoomMode::FitPage))
    );
}

#[test]
fn a_copy_of_an_existing_file_is_a_new_document() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("a.pdf");
    std::fs::copy(fixture("01-text-outline.pdf"), &original).unwrap();
    let copy = dir.path().join("copy.pdf");
    std::fs::copy(&original, &copy).unwrap();

    let mut store = Store::open_in_memory().unwrap();
    let a = add(&mut store, &original, "A");
    let b = add(&mut store, &copy, "A copy");
    assert_ne!(a, b);
}

#[test]
fn reopening_the_same_path_updates_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.pdf");
    std::fs::copy(fixture("01-text-outline.pdf"), &path).unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let a = add(&mut store, &path, "A");
    // Edited in place: different bytes, same path.
    std::fs::write(&path, b"%PDF-1.7 edited").unwrap();
    let b = add(&mut store, &path, "A, edited");
    assert_eq!(a, b);
    let doc = store.document(a).unwrap().unwrap();
    assert_eq!(doc.title.as_deref(), Some("A, edited"));
    assert_eq!(doc.size_bytes, 15);
}

#[test]
fn missing_file_is_marked_missing_and_recovers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gone.pdf");
    std::fs::copy(fixture("01-text-outline.pdf"), &path).unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let id = add(&mut store, &path, "Gone");
    assert!(store.refresh_missing(id).unwrap());

    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(!store.refresh_missing(id).unwrap());
    let recent = store.recent(10).unwrap();
    assert!(recent[0].missing, "missing files stay in Recent, flagged");
    assert!(store.document(id).unwrap().unwrap().missing);

    // "Locateâ€¦": the file comes back and is upserted again.
    std::fs::write(&path, bytes).unwrap();
    let again = add(&mut store, &path, "Gone");
    assert_eq!(again, id);
    assert!(!store.document(id).unwrap().unwrap().missing);

    store.mark_missing(id).unwrap();
    assert!(store.document(id).unwrap().unwrap().missing);
}

#[test]
fn recent_is_newest_first_with_progress() {
    let mut store = Store::open_in_memory().unwrap();
    let ids: Vec<DocumentId> = (0..5)
        .map(|n| {
            let path = PathBuf::from(format!("/library/{n}.pdf"));
            store
                .upsert_document(&fake_ident(n), &path, &pdf_meta(&format!("Book {n}")))
                .unwrap()
        })
        .collect();
    // Never opened: not in Recent.
    assert!(store.recent(10).unwrap().is_empty());

    for id in &ids {
        store.mark_opened(*id).unwrap();
    }
    store.mark_opened(ids[1]).unwrap(); // reopened: back on top
    store
        .save_reading_state(ids[1], &state(1, ZoomMode::FitPage))
        .unwrap();

    let recent = store.recent(3).unwrap();
    let order: Vec<DocumentId> = recent.iter().map(|r| r.id).collect();
    assert_eq!(order, vec![ids[1], ids[4], ids[3]]);
    assert_eq!(recent[0].progress, Some(0.5));
    assert_eq!(recent[1].progress, None);
    assert_eq!(recent[0].title.as_deref(), Some("Book 1"));
    assert_eq!(recent[0].format, Format::Pdf);
    assert_eq!(recent[0].path, Path::new("/library/1.pdf"));
    assert!(recent[0].last_opened_at > recent[1].last_opened_at);

    store.forget_document(ids[1]).unwrap();
    assert_eq!(store.recent(1).unwrap()[0].id, ids[4]);
    assert!(store.reading_state(ids[1]).unwrap().is_none());
}

#[test]
fn reading_state_round_trips_every_zoom_mode() {
    let mut store = Store::open_in_memory().unwrap();
    let id = store
        .upsert_document(&fake_ident(1), Path::new("/a.pdf"), &pdf_meta("A"))
        .unwrap();
    assert!(store.reading_state(id).unwrap().is_none());
    for (i, zoom) in [
        ZoomMode::FitPage,
        ZoomMode::FitWidth,
        ZoomMode::ActualSize,
        ZoomMode::Custom(1.25),
        ZoomMode::Custom(0.333_333_34),
        ZoomMode::Custom(64.0),
    ]
    .into_iter()
    .enumerate()
    {
        let s = ReadingState {
            locator: Locator::Fixed {
                page: i as u32 * 100,
                x: 1.0 / 3.0,
                y: 842.000_06,
            },
            zoom,
            rotation: [0, 90, 180, 270][i % 4],
            progress: 0.1 + 0.2,
            spread: None,
            book: None,
        };
        store.save_reading_state(id, &s).unwrap();
        assert_eq!(store.reading_state(id).unwrap(), Some(s), "{zoom:?}");
    }
}

#[test]
fn the_view_mode_is_kept_and_not_wiped_by_a_save_without_one() {
    let mut store = Store::open_in_memory().unwrap();
    let id = store
        .upsert_document(&fake_ident(1), Path::new("/a.pdf"), &pdf_meta("A"))
        .unwrap();
    let mut s = state(4, ZoomMode::FitPage);
    s.spread = Some(kitab_core::Spread::Book);
    store.save_reading_state(id, &s).unwrap();
    assert_eq!(store.reading_state(id).unwrap(), Some(s));
    // A place saved without a view mode leaves the one kept before.
    let plain = state(5, ZoomMode::FitPage);
    store.save_reading_state(id, &plain).unwrap();
    let back = store.reading_state(id).unwrap().unwrap();
    assert_eq!(back.spread, Some(kitab_core::Spread::Book));
    s.spread = Some(kitab_core::Spread::Single);
    store.save_reading_state(id, &s).unwrap();
    assert_eq!(
        store.reading_state(id).unwrap().unwrap().spread,
        Some(kitab_core::Spread::Single)
    );
}

/// GitHub #192: a book's chapter place is kept beside its page, and only
/// while the progress is the one saved with it: an older Kitab saves over
/// the progress and leaves the place behind.
#[test]
fn a_books_chapter_place_is_kept_until_the_progress_moves_without_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    let mut store = Store::open(&path).unwrap();
    let id = store
        .upsert_document(&fake_ident(1), Path::new("/a.epub"), &pdf_meta("A"))
        .unwrap();
    let mut s = state(4, ZoomMode::FitWidth);
    for chapter in [Some(7), None] {
        s.book = Some(kitab_core::BookPlace {
            chapter,
            fraction: 0.375,
        });
        store.save_reading_state(id, &s).unwrap();
        assert_eq!(store.reading_state(id).unwrap(), Some(s));
    }
    // What an older Kitab's save does.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE reading_state SET progress = 0.9", [])
        .unwrap();
    let back = store.reading_state(id).unwrap().unwrap();
    assert_eq!((back.progress, back.book), (0.9, None));
}

#[test]
fn hostile_reading_state_values_are_sanitised() {
    let mut store = Store::open_in_memory().unwrap();
    let id = store
        .upsert_document(&fake_ident(1), Path::new("/a.pdf"), &pdf_meta("A"))
        .unwrap();
    let s = ReadingState {
        locator: Locator::Fixed {
            page: u32::MAX,
            x: f32::NAN,
            y: f32::NEG_INFINITY,
        },
        zoom: ZoomMode::Custom(-3.0),
        rotation: 0,
        progress: 7.0,
        spread: None,
        book: None,
    };
    store.save_reading_state(id, &s).unwrap();
    let back = store.reading_state(id).unwrap().unwrap();
    assert_eq!(
        back.locator,
        Locator::Fixed {
            page: u32::MAX,
            x: 0.0,
            y: 0.0
        }
    );
    assert_eq!(back.zoom, ZoomMode::Custom(1.0));
    assert_eq!(back.progress, 1.0);
}

#[test]
fn oversized_metadata_is_clipped() {
    let mut store = Store::open_in_memory().unwrap();
    let long = "x".repeat(100_000);
    let meta = DocMeta {
        format: Format::Pdf,
        title: Some(long.clone()),
        author: Some("   ".into()),
        pages: Some(1),
    };
    let id = store
        .upsert_document(&fake_ident(1), Path::new("/a.pdf"), &meta)
        .unwrap();
    let doc = store.document(id).unwrap().unwrap();
    assert_eq!(
        doc.title.map(|t| t.chars().count()),
        Some(kitab_store::MAX_META_CHARS)
    );
    assert_eq!(doc.author, None);
}

#[test]
fn session_round_trip_clean_and_crashed() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .upsert_document(&fake_ident(1), Path::new("/a.pdf"), &pdf_meta("A"))
        .unwrap();
    let b = store
        .upsert_document(&fake_ident(2), Path::new("/b.pdf"), &pdf_meta("B"))
        .unwrap();
    assert!(store.last_session().unwrap().is_none());

    // First run: two tabs, quit normally.
    let s1 = store.begin_session().unwrap();
    let tabs = [
        TabRecord {
            document_id: a,
            pinned: true,
            active: false,
            scroll: None,
        },
        TabRecord {
            document_id: b,
            pinned: false,
            active: true,
            scroll: Some(state(9, ZoomMode::Custom(2.0))),
        },
    ];
    store.save_session_tabs(s1, &tabs).unwrap();
    store.end_session_cleanly(s1).unwrap();

    let last = store.last_session().unwrap().unwrap();
    assert_eq!(last.id, s1);
    assert!(last.closed_cleanly);
    let got: Vec<TabRecord> = last.tabs.iter().map(|t| t.tab).collect();
    assert_eq!(got, tabs);
    assert_eq!(last.tabs[0].path, Path::new("/a.pdf"));
    assert_eq!(last.tabs[1].title.as_deref(), Some("B"));
    assert_eq!(last.tabs[1].format, Format::Pdf);

    // Second run: crash after saving one tab (no end_session_cleanly).
    let s2 = store.begin_session().unwrap();
    assert!(s2 > s1);
    store.save_session_tabs(s2, &tabs[1..]).unwrap();
    // Saving again replaces, not appends.
    store.save_session_tabs(s2, &tabs[1..]).unwrap();

    let last = store.last_session().unwrap().unwrap();
    assert_eq!(last.id, s2);
    assert!(!last.closed_cleanly, "a crash leaves the session unclean");
    assert_eq!(last.tabs.len(), 1);
    assert_eq!(last.tabs[0].tab.document_id, b);

    // A session with no tabs still reports itself.
    let s3 = store.begin_session().unwrap();
    let last = store.last_session().unwrap().unwrap();
    assert_eq!(last.id, s3);
    assert!(last.tabs.is_empty());
}

#[test]
fn sessions_are_bounded() {
    let db = tempfile::tempdir().unwrap();
    let path = db.path().join("k.db");
    let mut store = Store::open(&path).unwrap();
    let mut newest = None;
    for _ in 0..(MAX_SESSIONS * 3) {
        newest = Some(store.begin_session().unwrap());
    }
    assert_eq!(store.last_session().unwrap().map(|s| s.id), newest);
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let n: i64 = conn
        .query_row("SELECT count(*) FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n as usize, MAX_SESSIONS);
}

#[test]
fn closed_tab_stack_is_lifo_and_bounded() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .upsert_document(&fake_ident(1), Path::new("/a.pdf"), &pdf_meta("A"))
        .unwrap();
    let b = store
        .upsert_document(&fake_ident(2), Path::new("/b.pdf"), &pdf_meta("B"))
        .unwrap();
    assert!(store.pop_closed_tab().unwrap().is_none());

    store.push_closed_tab(a, None).unwrap();
    let s = state(3, ZoomMode::ActualSize);
    store.push_closed_tab(b, Some(&s)).unwrap();

    let top = store.pop_closed_tab().unwrap().unwrap();
    assert_eq!(top.document_id, b);
    assert_eq!(top.scroll, Some(s));
    let next = store.pop_closed_tab().unwrap().unwrap();
    assert_eq!(next.document_id, a);
    assert_eq!(next.scroll, None);
    assert!(store.pop_closed_tab().unwrap().is_none());

    // Bounded.
    for _ in 0..(MAX_CLOSED_TABS + 20) {
        store.push_closed_tab(a, None).unwrap();
    }
    let mut n = 0;
    while store.pop_closed_tab().unwrap().is_some() {
        n += 1;
    }
    assert_eq!(n, MAX_CLOSED_TABS);

    // Forgetting a document drops its closed tabs.
    store.push_closed_tab(b, None).unwrap();
    store.forget_document(b).unwrap();
    assert!(store.pop_closed_tab().unwrap().is_none());
}

#[test]
fn bookmarks_add_list_remove() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .upsert_document(&fake_ident(1), Path::new("/a.pdf"), &pdf_meta("A"))
        .unwrap();
    let loc1 = Locator::Fixed {
        page: 1,
        x: 0.0,
        y: 10.0,
    };
    let loc2 = Locator::Fixed {
        page: 7,
        x: 5.5,
        y: 0.125,
    };
    let m1 = store.add_bookmark(a, &loc1, "Intro").unwrap();
    let m2 = store.add_bookmark(a, &loc2, "Results").unwrap();

    let list = store.bookmarks(a).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(
        (list[0].id, list[0].locator, list[0].title.as_str()),
        (m1, loc1, "Intro")
    );
    assert_eq!((list[1].id, list[1].locator), (m2, loc2));

    assert!(store.remove_bookmark(m1).unwrap());
    assert!(!store.remove_bookmark(m1).unwrap());
    assert_eq!(store.bookmarks(a).unwrap().len(), 1);
}

#[test]
fn non_unicode_paths_are_an_error_not_a_panic() {
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(b"/bad\xff.pdf"))
    };
    #[cfg(windows)]
    let path = {
        use std::os::windows::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_wide(&[0x2f, 0xd800, 0x61]))
    };
    let mut store = Store::open_in_memory().unwrap();
    let err = store
        .upsert_document(&fake_ident(1), &path, &pdf_meta("A"))
        .unwrap_err();
    assert!(matches!(err, kitab_store::Error::NonUnicodePath));
}

/// The start-up queries on a big library (PLAN.md §6.3). Prints the timing;
/// the assertion is loose so a slow CI machine does not flake.
#[test]
fn startup_queries_on_10k_documents() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.db");
    let mut store = Store::open(&path).unwrap();
    let mut ids = Vec::with_capacity(10_000);
    for n in 0..10_000u64 {
        let p = PathBuf::from(format!("/library/shelf{}/book{n}.pdf", n % 50));
        let id = store
            .upsert_document(&fake_ident(n), &p, &pdf_meta(&format!("Book {n}")))
            .unwrap();
        store.mark_opened(id).unwrap();
        store
            .save_reading_state(id, &state((n % 300) as u32, ZoomMode::FitWidth))
            .unwrap();
        ids.push(id);
    }
    let s = store.begin_session().unwrap();
    let tabs: Vec<TabRecord> = ids[..20]
        .iter()
        .map(|&document_id| TabRecord {
            document_id,
            pinned: false,
            active: false,
            scroll: None,
        })
        .collect();
    store.save_session_tabs(s, &tabs).unwrap();
    drop(store);

    // Cold-ish: a fresh connection, as at start-up.
    let t0 = Instant::now();
    let store = Store::open(&path).unwrap();
    let t_open = t0.elapsed();
    let t1 = Instant::now();
    let last = store.last_session().unwrap().unwrap();
    let t_session = t1.elapsed();
    let t2 = Instant::now();
    let recent = store.recent(50).unwrap();
    let t_recent = t2.elapsed();

    // Warm: what repeated calls cost with cached statements.
    let t3 = Instant::now();
    for _ in 0..100 {
        store.last_session().unwrap();
        store.recent(50).unwrap();
    }
    let warm = t3.elapsed() / 100;

    println!(
        "10k docs: open {t_open:?}, last_session {t_session:?} (20 tabs), \
         recent(50) {t_recent:?}, warm last_session+recent(50) {warm:?}"
    );
    assert_eq!(last.tabs.len(), 20);
    assert_eq!(recent.len(), 50);
    assert_eq!(recent[0].id, ids[9_999]);
    assert!(t_session + t_recent < std::time::Duration::from_millis(50));
}

#[test]
fn marks_are_kept_listed_deleted_and_cleared() {
    use kitab_core::{Mark, MarkShape, PointPt, Rgb8};
    let mut store = Store::open_in_memory().unwrap();
    let doc = store
        .upsert_document(&fake_ident(9), Path::new("/m.pdf"), &pdf_meta("M"))
        .unwrap();
    let line = |x: f32| Mark {
        page: 1,
        shape: MarkShape::Line {
            from: PointPt { x, y: 0.0 },
            to: PointPt { x: 50.0, y: 50.0 },
            arrow: true,
        },
        color: Rgb8 {
            r: 200,
            g: 40,
            b: 40,
        },
        width: 2.0,
        opacity: 1.0,
    };
    let a = store.add_mark(doc, &line(1.0)).unwrap();
    store.add_mark(doc, &line(2.0)).unwrap();
    let mut bad = line(3.0);
    bad.width = f32::NAN;
    assert!(store.add_mark(doc, &bad).is_err());
    assert_eq!(store.marks(doc).unwrap().len(), 2);
    store.delete_mark(a).unwrap();
    let left = store.marks(doc).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1, line(2.0));
    assert_eq!(store.clear_marks(doc).unwrap(), 1);
    assert!(store.marks(doc).unwrap().is_empty());
}

#[test]
fn clearing_history_keeps_marks_and_bookmarks() {
    use kitab_core::{Mark, MarkShape, PointPt, Rgb8};
    let mut store = Store::open_in_memory().unwrap();
    let doc = store
        .upsert_document(&fake_ident(5), Path::new("/h.pdf"), &pdf_meta("H"))
        .unwrap();
    store.mark_opened(doc).unwrap();
    store
        .save_reading_state(
            doc,
            &kitab_core::ReadingState {
                locator: kitab_core::Locator::Fixed {
                    page: 2,
                    x: 0.0,
                    y: 10.0,
                },
                zoom: kitab_core::ZoomMode::FitWidth,
                rotation: 0,
                progress: 0.5,
                spread: None,
                book: None,
            },
        )
        .unwrap();
    let at = kitab_core::Locator::Fixed {
        page: 1,
        x: 0.0,
        y: 0.0,
    };
    store.add_bookmark(doc, &at, "Kept").unwrap();
    let mark = Mark {
        page: 0,
        shape: MarkShape::Note {
            at: PointPt { x: 5.0, y: 5.0 },
            text: "kept".into(),
        },
        color: Rgb8 { r: 1, g: 2, b: 3 },
        width: 1.0,
        opacity: 1.0,
    };
    store.add_mark(doc, &mark).unwrap();
    assert_eq!(store.recent(10).unwrap().len(), 1);

    store.clear_history().unwrap();
    assert!(store.recent(10).unwrap().is_empty());
    assert!(store.reading_state(doc).unwrap().is_none());
    assert_eq!(store.bookmarks(doc).unwrap().len(), 1);
    assert_eq!(store.marks(doc).unwrap().len(), 1);
}

#[test]
fn optimize_reports_sizes_and_keeps_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("k.db")).unwrap();
    for i in 0..200u64 {
        let p = format!("/f{i}.pdf");
        let id = store
            .upsert_document(&fake_ident(100 + i), Path::new(&p), &pdf_meta("T"))
            .unwrap();
        if i % 2 == 0 {
            store.forget_document(id).unwrap();
        }
    }
    let (before, after) = store.optimize().unwrap();
    // The planner's statistics table can take a page or two of its own.
    assert!(
        before > 0 && after > 0 && after <= before + 8192,
        "{before} -> {after}"
    );
    let (_, again) = store.optimize().unwrap();
    assert!(again <= after + 4096, "{after} -> {again}");
    assert!(
        store
            .document_by_path(Path::new("/f1.pdf"))
            .unwrap()
            .is_some()
    );
}

#[test]
fn library_search_and_reading_stats() {
    let mut store = Store::open_in_memory().unwrap();
    let id = store
        .upsert_document(
            &fake_ident(9),
            std::path::Path::new("/books/lease.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    assert_eq!(store.text_indexed(id).unwrap(), None);
    store
        .index_text(
            id,
            1234,
            &[
                "Chapter one".into(),
                "".into(),
                "The rent is 25000 taka".into(),
            ],
        )
        .unwrap();
    assert_eq!(store.text_indexed(id).unwrap(), Some(1234));
    let hits = store.search_text("rent 250", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].page, 2);
    assert!(hits[0].snippet.contains("[rent]"), "{}", hits[0].snippet);
    // Indexing again replaces, never doubles.
    store
        .index_text(id, 1235, &["The rent is due".into()])
        .unwrap();
    assert_eq!(store.search_text("rent", 10).unwrap().len(), 1);
    assert!(store.search_text("\"", 10).unwrap().is_empty());

    store.add_reading(id, "2026-11-05", 120).unwrap();
    store.add_reading(id, "2026-11-06", 30).unwrap();
    store.add_reading(id, "2026-11-07", 90).unwrap();
    store.add_reading(id, "2026-11-07", 60).unwrap();
    let s = store.reading_stats("2026-11-07", 7).unwrap();
    assert_eq!(s.today_seconds, 150);
    assert_eq!(s.week_seconds, 300);
    // 11-06 had under a minute, so only today counts.
    assert_eq!((s.streak_days, s.longest_streak), (1, 1));
    assert_eq!(s.recent_days.len(), 7);
    assert_eq!(s.recent_days[6], 150);
    assert_eq!(s.top, vec![(id, 300)]);
}

#[test]
fn collections_and_shelves() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .upsert_document(
            &fake_ident(21),
            std::path::Path::new("/b/a.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    let b = store
        .upsert_document(
            &fake_ident(22),
            std::path::Path::new("/b/b.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    let work = store.create_collection("Work").unwrap();
    // Same name, any case: the same collection.
    assert_eq!(store.create_collection(" work ").unwrap(), work);
    store.set_in_collection(work, a, true).unwrap();
    store.set_in_collection(work, a, true).unwrap();
    let cs = store.collections().unwrap();
    assert_eq!((cs.len(), cs[0].count), (1, 1));
    assert_eq!(store.collections_of(a).unwrap(), [work]);
    assert_eq!(
        store
            .shelf(kitab_store::Shelf::Collection(work))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(store.shelf(kitab_store::Shelf::All).unwrap().len(), 2);
    store.set_favourite(b, true).unwrap();
    let fav = store.shelf(kitab_store::Shelf::Favourites).unwrap();
    assert_eq!(fav.iter().map(|e| e.id).collect::<Vec<_>>(), [b]);
    assert!(store.is_favourite(b).unwrap());
    store.set_finished(a, true).unwrap();
    assert_eq!(store.shelf(kitab_store::Shelf::Finished).unwrap()[0].id, a);
    store.set_in_collection(work, a, false).unwrap();
    assert!(
        store
            .shelf(kitab_store::Shelf::Collection(work))
            .unwrap()
            .is_empty()
    );
    store.rename_collection(work, "Office").unwrap();
    assert_eq!(store.collections().unwrap()[0].name, "Office");
    // Another collection's name is refused, in any case; nothing changes.
    let other = store.create_collection("Home").unwrap();
    assert!(store.rename_collection(other, "office").is_err());
    assert!(
        store
            .collections()
            .unwrap()
            .iter()
            .any(|c| c.name == "Home")
    );
    store.delete_collection(other).unwrap();
    store.delete_collection(work).unwrap();
    assert!(store.collections().unwrap().is_empty());
    assert_eq!(
        store.shelf(kitab_store::Shelf::All).unwrap().len(),
        2,
        "documents stay"
    );

    store.watch_folder(std::path::Path::new("/books")).unwrap();
    store.watch_folder(std::path::Path::new("/books")).unwrap();
    assert_eq!(store.watched_folders().unwrap().len(), 1);
    store
        .unwatch_folder(std::path::Path::new("/books"))
        .unwrap();
    assert!(store.watched_folders().unwrap().is_empty());
}

#[test]
fn unwatching_a_folder_lets_go_of_what_only_it_brought_in() {
    let mut store = Store::open_in_memory().unwrap();
    let doc = |store: &mut Store, n: u64, path: &str| {
        store
            .upsert_document(
                &fake_ident(n),
                std::path::Path::new(path),
                &DocMeta::new(Format::Pdf),
            )
            .unwrap()
    };
    store.watch_folder(std::path::Path::new("/scans")).unwrap();
    store
        .watch_folder(std::path::Path::new("/scans/keep"))
        .unwrap();
    let found = doc(&mut store, 31, "/scans/found.pdf");
    let opened = doc(&mut store, 32, "/scans/opened.pdf");
    let fav = doc(&mut store, 33, "/scans/fav.pdf");
    let kept = doc(&mut store, 34, "/scans/in-collection.pdf");
    let nested = doc(&mut store, 35, "/scans/keep/still-watched.pdf");
    let elsewhere = doc(&mut store, 36, "/scansplus/other.pdf");
    store.mark_opened(opened).unwrap();
    store.set_favourite(fav, true).unwrap();
    let c = store.create_collection("Keep").unwrap();
    store.set_in_collection(c, kept, true).unwrap();

    let gone = store
        .unwatch_folder(std::path::Path::new("/scans"))
        .unwrap();
    assert_eq!(gone, 1, "only the never-used document under the folder");
    assert!(store.document(found).unwrap().is_none());
    for id in [opened, fav, kept, nested, elsewhere] {
        assert!(store.document(id).unwrap().is_some());
    }
    assert_eq!(
        store.watched_folders().unwrap(),
        [std::path::PathBuf::from("/scans/keep")]
    );
}

#[test]
fn a_documents_text_goes_with_it_and_others_stay() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .upsert_document(
            &fake_ident(21),
            Path::new("/a.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    let b = store
        .upsert_document(
            &fake_ident(22),
            Path::new("/b.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    store
        .index_text(a, 1, &["apple orchard".into(), "apple pie".into()])
        .unwrap();
    store.index_text(b, 1, &["apple cider".into()]).unwrap();
    assert_eq!(store.search_text("apple", 10).unwrap().len(), 3);
    // Re-indexing one book leaves the other's pages alone.
    store.index_text(a, 2, &["pear".into()]).unwrap();
    let hits = store.search_text("apple", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].document_id, b);
    // Forgetting a book takes its text out of library search.
    store.forget_document(b).unwrap();
    assert!(store.search_text("apple", 10).unwrap().is_empty());
    assert_eq!(store.search_text("pear", 10).unwrap().len(), 1);
    // Clearing history clears the search text too.
    store.clear_history().unwrap();
    assert!(store.search_text("pear", 10).unwrap().is_empty());
}

#[test]
fn books_are_found_by_title_author_or_file_name() {
    let mut store = Store::open_in_memory().unwrap();
    let mut meta = DocMeta::new(Format::Epub);
    meta.title = Some("The Silent Lantern".into());
    meta.author = Some("Rumi Haque".into());
    let a = store
        .upsert_document(&fake_ident(31), Path::new("/Downloads/lantern.epub"), &meta)
        .unwrap();
    let b = store
        .upsert_document(
            &fake_ident(32),
            Path::new("/Downloads/tax_2025.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    assert_eq!(store.search_names("lantern", 10).unwrap(), [a]);
    assert_eq!(store.search_names("silent haque", 10).unwrap(), [a]);
    assert_eq!(store.search_names("TAX_2025", 10).unwrap(), [b]);
    // A folder name alone isn't a match, and LIKE's wildcards are literal.
    assert!(store.search_names("downloads", 10).unwrap().is_empty());
    assert!(store.search_names("%", 10).unwrap().is_empty());
    assert!(store.search_names("   ", 10).unwrap().is_empty());
}

/// GitHub #39: a shelf in each order.
#[test]
fn shelves_sort_by_title_file_name_and_dates() {
    use kitab_store::{Shelf, ShelfOrder};
    let mut store = Store::open_in_memory().unwrap();
    let mut add = |n: u64, path: &str, title: Option<&str>| {
        let mut meta = DocMeta::new(Format::Pdf);
        meta.title = title.map(str::to_string);
        let mut ident = fake_ident(n);
        ident.mtime_ms = Some(n as i64 * 1000);
        store
            .upsert_document(&ident, std::path::Path::new(path), &meta)
            .unwrap()
    };
    // Added in this order; the titles sort another way, the file names a third.
    let a = add(31, "/x/Part 10.pdf", Some("Banana"));
    let b = add(32, "/y/part 2.pdf", None);
    let c = add(33, "/a/zeta.pdf", Some("apple"));
    let ids = |order| -> Vec<_> {
        store
            .shelf_sorted(Shelf::All, order)
            .unwrap()
            .into_iter()
            .map(|e| e.id)
            .collect()
    };
    // No title: the file name stands in ("part 2.pdf").
    assert_eq!(ids(ShelfOrder::Title), [c, a, b]);
    // Numbers as numbers: 2 before 10, whatever the case.
    assert_eq!(ids(ShelfOrder::FileName), [b, a, c]);
    assert_eq!(ids(ShelfOrder::Modified), [c, b, a]);
    assert_eq!(ids(ShelfOrder::Added).len(), 3);
}

#[test]
fn natural_order() {
    use kitab_store::natural_cmp;
    use std::cmp::Ordering::*;
    assert_eq!(natural_cmp("Part 2", "part 10"), Less);
    assert_eq!(natural_cmp("a01", "a1"), Equal);
    assert_eq!(natural_cmp("b", "A"), Greater);
    assert_eq!(natural_cmp("", "a"), Less);
}

/// GitHub #38: a collection that follows a folder.
#[test]
fn collections_follow_folders() {
    use std::path::{Path, PathBuf};
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .upsert_document(
            &fake_ident(41),
            Path::new("/books/a.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    let b = store
        .upsert_document(
            &fake_ident(42),
            Path::new("/other/b.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    let c = store.create_collection("Books").unwrap();
    assert!(!store.collections().unwrap()[0].synced);
    store.follow_folder(c, Path::new("/books")).unwrap();
    store.follow_folder(c, Path::new("/books")).unwrap();
    assert!(store.collections().unwrap()[0].synced);
    assert_eq!(store.collection_folders(c).unwrap(), [Path::new("/books")]);
    assert_eq!(
        store.synced_collections().unwrap(),
        [(c, vec![PathBuf::from("/books")])]
    );
    store.set_in_collection(c, a, true).unwrap();
    store.set_in_collection(c, b, true).unwrap();
    let mut paths = store.collection_paths(c).unwrap();
    paths.sort();
    assert_eq!(
        paths,
        [Path::new("/books/a.pdf"), Path::new("/other/b.pdf")]
    );
    assert_eq!(
        store
            .remove_from_collection(c, &[PathBuf::from("/books/a.pdf")])
            .unwrap(),
        1
    );
    assert_eq!(
        store.collection_paths(c).unwrap(),
        [Path::new("/other/b.pdf")]
    );
    assert_eq!(
        store.shelf(kitab_store::Shelf::All).unwrap().len(),
        2,
        "still in the library"
    );
    store.unfollow_folders(c).unwrap();
    assert!(!store.collections().unwrap()[0].synced);
    // Deleting the collection takes its folders with it.
    store.follow_folder(c, Path::new("/books")).unwrap();
    store.delete_collection(c).unwrap();
    assert!(store.synced_collections().unwrap().is_empty());
}

/// GitHub #40: a folder moved (a restored backup, a new drive letter).
#[test]
fn a_moved_folder_takes_its_documents() {
    // Paths as this system writes them (joined with its own separator).
    let p = |s: &str| PathBuf::from(s.replace('/', std::path::MAIN_SEPARATOR_STR));
    let mut store = Store::open_in_memory().unwrap();
    let a = store
        .upsert_document(
            &fake_ident(51),
            &p("/home/old/books/a.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    store
        .upsert_document(
            &fake_ident(52),
            &p("/home/oldish/b.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    // Already at the new place: the one under the old folder stays put.
    store
        .upsert_document(
            &fake_ident(53),
            &p("/home/new/books/c.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    store
        .upsert_document(
            &fake_ident(54),
            &p("/home/old/books/c.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    store.watch_folder(&p("/home/old/books")).unwrap();
    let c = store.create_collection("Books").unwrap();
    store.follow_folder(c, &p("/home/old")).unwrap();

    let moved = store.move_folder(&p("/home/old"), &p("/home/new")).unwrap();
    assert_eq!(moved, 1);
    assert_eq!(
        store.document(a).unwrap().unwrap().path,
        p("/home/new/books/a.pdf")
    );
    // A folder that only starts with the same letters isn't under it.
    assert!(
        store
            .document_by_path(&p("/home/oldish/b.pdf"))
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .document_by_path(&p("/home/old/books/c.pdf"))
            .unwrap()
            .is_some()
    );
    assert_eq!(store.watched_folders().unwrap(), [p("/home/new/books")]);
    assert_eq!(store.collection_folders(c).unwrap(), [p("/home/new")]);
}

#[test]
fn a_backup_copy_opens_with_everything() {
    use std::path::Path;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("live.db")).unwrap();
    store
        .upsert_document(
            &fake_ident(61),
            Path::new("/b/a.pdf"),
            &DocMeta::new(Format::Pdf),
        )
        .unwrap();
    let copy = dir.path().join("copy.db");
    store.backup_into(&copy).unwrap();
    assert!(
        store.backup_into(&copy).is_err(),
        "never over an existing file"
    );
    drop(store);
    let copy = Store::open(&copy).unwrap();
    assert_eq!(copy.document_count().unwrap(), 1);
}

/// Two files that traded names: each name shows the other's bytes.
#[test]
fn swapped_names_take_their_places_with_them() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
    std::fs::write(&a, b"%PDF cedar").unwrap();
    std::fs::write(&b, b"%PDF juniper, longer").unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let cedar = add(&mut store, &a, "Cedar");
    let juniper = add(&mut store, &b, "Juniper");
    let saved = state(2, ZoomMode::FitPage);
    store.save_reading_state(cedar, &saved).unwrap();
    store.add_bookmark(cedar, &saved.locator, "Here").unwrap();

    let temp = dir.path().join("swap");
    std::fs::rename(&a, &temp).unwrap();
    std::fs::rename(&b, &a).unwrap();
    std::fs::rename(&temp, &b).unwrap();

    assert_eq!(add(&mut store, &a, "Juniper"), juniper);
    assert_eq!(add(&mut store, &b, "Cedar"), cedar);
    assert_eq!(store.reading_state(juniper).unwrap(), None);
    assert!(store.bookmarks(juniper).unwrap().is_empty());
    assert_eq!(store.reading_state(cedar).unwrap(), Some(saved));
    assert_eq!(store.bookmarks(cedar).unwrap().len(), 1);
    assert_eq!(store.document_count().unwrap(), 2);
}

/// A file renamed over another that was in the library: the one that moved
/// keeps its data, and the overwritten one's stays, shown as missing.
#[test]
fn a_file_renamed_over_another_keeps_both_documents() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
    std::fs::write(&a, b"%PDF old edition").unwrap();
    std::fs::write(&b, b"%PDF new edition, longer").unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let old = add(&mut store, &a, "Old");
    let new = add(&mut store, &b, "New");
    store
        .save_reading_state(old, &state(3, ZoomMode::FitPage))
        .unwrap();
    std::fs::rename(&b, &a).unwrap();

    assert_eq!(add(&mut store, &a, "New"), new);
    let kept = store.document(old).unwrap().unwrap();
    assert!(kept.missing && !kept.path.exists());
    assert!(store.reading_state(old).unwrap().is_some());
    // A new file under the freed name is not taken for the overwritten one.
    std::fs::write(&b, b"%PDF something else").unwrap();
    let fresh = add(&mut store, &b, "Else");
    assert!(fresh != old && fresh != new);
}

/// Linux gives an overwritten file's inode to the next new file, which must
/// not get the overwritten document's place and bookmarks with it.
#[test]
fn a_new_file_with_an_overwritten_ones_inode_is_a_new_document() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
    std::fs::write(&a, b"%PDF old edition").unwrap();
    std::fs::write(&b, b"%PDF new edition, longer").unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let mut add_as = |path: &Path, inode: &str| {
        let mut ident = identify(path).unwrap();
        ident.file_key = Some(inode.into());
        store
            .upsert_document(&ident, path, &pdf_meta("Book"))
            .unwrap()
    };
    let old = add_as(&a, "u:1:a");
    let new = add_as(&b, "u:1:b");
    std::fs::rename(&b, &a).unwrap();
    assert_eq!(add_as(&a, "u:1:b"), new);
    std::fs::write(&b, b"%PDF something else").unwrap();
    let fresh = add_as(&b, "u:1:a");
    assert!(fresh != old && fresh != new);
}

/// How most editors save: a new file written beside, renamed over the old.
#[test]
fn an_atomic_save_keeps_the_document() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
    std::fs::write(&a, b"one").unwrap();
    std::fs::write(&b, b"another").unwrap();
    let mut store = Store::open_in_memory().unwrap();
    let id = add(&mut store, &a, "A");
    add(&mut store, &b, "B");
    // Saved with the very text of another document, too.
    for text in ["one, edited", "another"] {
        let temp = dir.path().join("a.tmp");
        std::fs::write(&temp, text).unwrap();
        std::fs::rename(&temp, &a).unwrap();
        assert_eq!(add(&mut store, &a, "A"), id);
    }
}

#[test]
fn a_renamed_file_is_the_same_document() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
    std::fs::write(&a, b"%PDF orchard").unwrap();
    let mut store = Store::open_in_memory().unwrap();
    add(&mut store, &a, "Orchard");
    std::fs::rename(&a, &b).unwrap();
    let ident = identify(&b).unwrap();
    assert!(store.same_document(&a, &ident, &b).unwrap());
    let other = dir.path().join("c.pdf");
    std::fs::write(&other, b"%PDF harbour, different").unwrap();
    let ident = identify(&other).unwrap();
    assert!(!store.same_document(&a, &ident, &other).unwrap());
    assert_eq!(store.document_count().unwrap(), 1, "it only looks");
}
