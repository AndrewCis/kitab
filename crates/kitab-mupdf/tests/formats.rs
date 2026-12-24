// SPDX-License-Identifier: AGPL-3.0-or-later

//! Phase 4 formats against the fixture corpus: every EPUB in expected.json
//! opens (or fails) as recorded, with the recorded page count at the
//! 400 × 600 pt, 11 pt layout, contents size and title; page 1 has ink; the
//! MANIFEST needles are found. Image files are refused (Kitab doesn't view
//! them). AGENTS.md rule 21: no expectations retyped here.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use kitab_core::{FindOptions, Format, OpenError, OutlineItem, RenderRequest};
use kitab_mupdf::{REFLOW_EM, REFLOW_H, REFLOW_W, ink_ratio};
use std::time::{Duration, Instant};

fn count_outline(items: &[OutlineItem]) -> usize {
    items.iter().map(|i| 1 + count_outline(&i.children)).sum()
}

fn page_one(id: kitab_mupdf::DocId) -> kitab_core::Bitmap {
    engine()
        .render(
            id,
            RenderRequest {
                page: 0,
                scale: 1.0,
                rotation: 0,
                tile: None,
                generation: 0,
            },
        )
        .unwrap()
        .unwrap()
}

const CASELESS: FindOptions = FindOptions {
    match_case: false,
    whole_word: false,
    ignore_diacritics: true,
};

#[test]
fn the_layout_is_the_one_the_oracle_counts_pages_at() {
    // expected.json's key names the layout; the engine uses the same one.
    let key = format!(
        "pages_at_{}x{}_{}pt",
        REFLOW_W as u32, REFLOW_H as u32, REFLOW_EM as u32
    );
    assert!(
        expected()["epub"]["01-epub3-basic.epub"]
            .get(&key)
            .is_some(),
        "{key}"
    );
}

#[test]
fn every_epub_matches_expected_json() {
    let mut problems = Vec::new();
    let epubs = expected()["epub"].as_object().expect("epub section");
    for (name, exp) in epubs {
        let path = epub(name);
        let mut fail = |what: String| problems.push(format!("{name}: {what}"));
        if exp["opens"] == false {
            match engine().open(&path, None) {
                Err(OpenError::Unsupported | OpenError::Failed(_)) => {}
                other => fail(format!(
                    "should not open, got {:?}",
                    other.map(|(_, i)| i.page_count)
                )),
            }
            continue;
        }
        let start = Instant::now();
        let (id, info) = match engine().open(&path, None) {
            Ok(v) => v,
            Err(e) => {
                fail(format!("does not open: {e:?}"));
                continue;
            }
        };
        let opened = start.elapsed();
        if info.format != Format::Epub {
            fail(format!("format {:?}", info.format));
        }
        // Fixed layout: one page per spine document, at the book's viewport,
        // and no re-flow. Otherwise the oracle's count at the default layout.
        let fixed = exp["fixed_layout"] == true;
        let pages = if fixed {
            exp["spine_items"].as_u64().unwrap_or(0) as u32
        } else {
            exp["pages_at_400x600_11pt"].as_u64().unwrap_or(0) as u32
        };
        if info.page_count != pages {
            fail(format!("{} pages, expected {pages}", info.page_count));
        }
        if info.reflowable == fixed {
            fail(format!(
                "reflowable {} for fixed layout {fixed}",
                info.reflowable
            ));
        }
        if let Some(vp) = exp["viewport"].as_array() {
            let w = vp[0].as_f64().unwrap_or(0.0) as f32;
            if info.page_sizes.iter().any(|s| s.w < w) {
                fail(format!("pages narrower than the {w} px viewport"));
            }
        }
        if info.right_to_left != (exp["right_to_left"] == true) {
            fail(format!("right_to_left {}", info.right_to_left));
        }
        let outline = exp["outline"].as_u64().unwrap_or(0) as usize;
        if count_outline(&info.outline) != outline {
            fail(format!(
                "{} contents entries, expected {outline}",
                count_outline(&info.outline)
            ));
        }
        if info.title.as_deref() != exp["title"].as_str() {
            fail(format!("title {:?}", info.title));
        }
        // Not blank. (No upper bound: 08's pages are full-bleed colour boxes.)
        let ink = ink_ratio(&page_one(id));
        if ink < 0.001 {
            fail(format!("page 1 is blank (ink {ink})"));
        }
        eprintln!("{name}: {} pages, opened in {opened:?}", info.page_count);
        engine().close(id);
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn needles_are_found_in_books() {
    // 01: `kitab-epub-needle-N` per chapter (MANIFEST); 06: the last chapter's.
    let (id, _) = engine().open(&epub("01-epub3-basic.epub"), None).unwrap();
    let n = engine()
        .find(id, "kitab-epub-needle-", CASELESS, |_| true)
        .unwrap();
    assert!(n >= 1, "01: no needles");
    engine().close(id);

    let row = manifest_row("06-large-300-chapters.epub");
    let needle = backticked_after(row, "search finds ");
    let needle = needle.first().expect("06 names its needle");
    let (id, _) = engine()
        .open(&epub("06-large-300-chapters.epub"), None)
        .unwrap();
    let mut pages = Vec::new();
    let n = engine()
        .find(id, needle, CASELESS, |hit| {
            pages.push(hit.page);
            true
        })
        .unwrap();
    assert_eq!(n, 1, "06: {needle}");
    engine().close(id);
}

#[test]
fn the_large_book_opens_within_budget() {
    // S4 (PLAN.md §6) budgets the whole open-to-first-page; the engine part
    // must stay well inside it.
    let start = Instant::now();
    let (id, info) = engine()
        .open(&epub("06-large-300-chapters.epub"), None)
        .unwrap();
    let _ = page_one(id);
    let took = start.elapsed();
    eprintln!("06: {} pages, open + page 1 in {took:?}", info.page_count);
    // Debug builds on CI runners are several times slower than release.
    let budget = if cfg!(debug_assertions) { 10 } else { 3 };
    assert!(took < Duration::from_secs(budget), "{took:?}");
    engine().close(id);
}

/// A ZIP of `entries`, stored (no compression), as EPUB readers accept it.
fn stored_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let crc = crc.sum();
        let size = u32::try_from(data.len()).unwrap();
        let name_len = u16::try_from(name.len()).unwrap();
        let offset = u32::try_from(out.len()).unwrap();
        // Version 2.0, no flags, stored, 1980-01-01 00:00.
        let fields = |v: &mut Vec<u8>| {
            for x in [20u16, 0, 0, 0, 0x21] {
                v.extend(x.to_le_bytes());
            }
            for x in [crc, size, size] {
                v.extend(x.to_le_bytes());
            }
            v.extend(name_len.to_le_bytes());
            v.extend(0u16.to_le_bytes()); // extra
        };
        out.extend(0x0403_4b50u32.to_le_bytes());
        fields(&mut out);
        out.extend(name.as_bytes());
        out.extend(data);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(20u16.to_le_bytes()); // made by
        fields(&mut central);
        for x in [0u16, 0, 0] {
            central.extend(x.to_le_bytes()); // comment, disk, internal attributes
        }
        central.extend(0u32.to_le_bytes()); // external attributes
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let count = u16::try_from(entries.len()).unwrap();
    let central_at = u32::try_from(out.len()).unwrap();
    let central_len = u32::try_from(central.len()).unwrap();
    out.extend(central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    for x in [0u16, 0, count, count] {
        out.extend(x.to_le_bytes());
    }
    out.extend(central_len.to_le_bytes());
    out.extend(central_at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// An EPUB 3 of `chapters` one-page chapters, except that every `long`-th
/// (from the first) runs over several pages, with a contents entry for each.
fn many_chapter_epub(chapters: usize, long: usize) -> Vec<u8> {
    let page = |body: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" \
             xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>t</title></head><body>{body}</body></html>"
        )
    };
    let mut entries = vec![
        ("mimetype".to_string(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".to_string(),
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_vec(),
        ),
    ];
    let (mut manifest, mut spine, mut toc) = (String::new(), String::new(), String::new());
    for i in 0..chapters {
        manifest.push_str(&format!(
            "<item id=\"c{i}\" href=\"c{i}.xhtml\" media-type=\"application/xhtml+xml\"/>"
        ));
        spine.push_str(&format!("<itemref idref=\"c{i}\"/>"));
        toc.push_str(&format!("<li><a href=\"c{i}.xhtml\">Chapter {i}</a></li>"));
        let body = if i % long == 0 {
            format!(
                "<h1>Chapter {i}</h1>{}",
                "<p>A long chapter's paragraph.</p>".repeat(200)
            )
        } else {
            format!("<p>Chapter {i}</p>")
        };
        entries.push((format!("OEBPS/c{i}.xhtml"), page(&body).into_bytes()));
    }
    entries.push((
        "OEBPS/nav.xhtml".to_string(),
        page(&format!("<nav epub:type=\"toc\"><ol>{toc}</ol></nav>")).into_bytes(),
    ));
    entries.push((
        "OEBPS/content.opf".to_string(),
        format!(
            "<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" \
             unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
             <dc:identifier id=\"id\">kitab-many-chapters</dc:identifier><dc:title>Many chapters</dc:title>\
             <dc:language>en</dc:language><meta property=\"dcterms:modified\">2026-01-01T00:00:00Z</meta>\
             </metadata><manifest><item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" \
             properties=\"nav\"/>{manifest}</manifest><spine>{spine}</spine></package>"
        )
        .into_bytes(),
    ));
    stored_zip(&entries)
}

#[test]
fn a_book_of_thousands_of_chapters_opens_promptly() {
    // MuPDF finds an EPUB's page n by counting the pages of every chapter
    // before it, walking its chapter list from the start for each. Measuring
    // every page and placing every contents entry that way made a web novel
    // of 7,500 chapters open in hours.
    const CHAPTERS: usize = 4000;
    const LONG: usize = 97;
    let dir = std::env::temp_dir().join(format!("kitab-many-chapters-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("many.epub");
    std::fs::write(&path, many_chapter_epub(CHAPTERS, LONG)).unwrap();

    let start = Instant::now();
    let (id, info) = engine().open(&path, None).unwrap();
    let took = start.elapsed();
    eprintln!(
        "{CHAPTERS} chapters: {} pages, opened in {took:?}",
        info.page_count
    );
    engine().close(id);
    let _ = std::fs::remove_dir_all(&dir);

    // Each contents entry is on the page its chapter starts on: one page
    // after a one-page chapter, further after a long one.
    let pages: Vec<u32> = info.outline.iter().map(|e| e.page.unwrap()).collect();
    assert_eq!(pages.len(), CHAPTERS);
    assert_eq!(pages[0], 0);
    for i in 1..CHAPTERS {
        if (i - 1) % LONG == 0 {
            assert!(pages[i] > pages[i - 1] + 1, "chapter {}: {pages:?}", i - 1);
        } else {
            assert_eq!(pages[i], pages[i - 1] + 1, "chapter {}", i - 1);
        }
    }
    // Where a place is kept by chapter (GitHub #194): one start per spine
    // document, the pages the contents points at.
    assert_eq!(info.chapter_starts, pages);
    // The last chapter is one page, and it's the book's last.
    assert_eq!(pages[CHAPTERS - 1] + 1, info.page_count);
    // Every page is the size the book was laid out at.
    assert_eq!(info.page_sizes.len(), info.page_count as usize);
    for s in &info.page_sizes {
        assert!(
            (s.w - REFLOW_W).abs() < 0.5 && (s.h - REFLOW_H).abs() < 0.5,
            "{s:?}"
        );
    }

    let budget = if cfg!(debug_assertions) { 15 } else { 5 };
    assert!(took < Duration::from_secs(budget), "{took:?}");
}

#[test]
fn image_files_and_markdown_are_not_engine_documents() {
    let dir = std::env::temp_dir().join(format!("kitab-formats-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A real PNG header: MuPDF could read it if image documents were on.
    let png = dir.join("picture.png");
    std::fs::write(
        &png,
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0",
    )
    .unwrap();
    assert!(matches!(
        engine().open(&png, None),
        Err(OpenError::Unsupported)
    ));
    let md = dir.join("notes.md");
    std::fs::write(&md, "# Notes").unwrap();
    assert!(matches!(
        engine().open(&md, None),
        Err(OpenError::Unsupported)
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plain_text_opens_as_a_book() {
    let dir = std::env::temp_dir().join(format!("kitab-txt-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let txt = dir.join("story.txt");
    let body = "Kitab plain text. kitab-txt-needle\n".repeat(400);
    std::fs::write(&txt, &body).unwrap();
    let (id, info) = engine().open(&txt, None).unwrap();
    assert_eq!(info.format, Format::Txt);
    assert!(info.page_count > 1, "400 lines fill more than a page");
    assert!(ink_ratio(&page_one(id)) > 0.001);
    let n = engine()
        .find(id, "kitab-txt-needle", CASELESS, |_| true)
        .unwrap();
    assert_eq!(n, 400);
    engine().close(id);
    let _ = std::fs::remove_dir_all(&dir);
}

/// TXT, FB2, comics, XPS and DjVu in `other/` against expected.json: opens or not,
/// page count, page sizes of fixed pages, title, contents and needle hits.
#[test]
fn every_other_format_matches_expected_json() {
    let mut problems = Vec::new();
    let files = expected()["other"].as_object().expect("other section");
    assert!(files.len() >= 6, "other/ fixtures are in expected.json");
    for (name, exp) in files {
        let path = fixtures_dir().join("other").join(name);
        let mut fail = |what: String| problems.push(format!("{name}: {what}"));
        if exp["opens"] == false {
            if engine().open(&path, None).is_ok() {
                fail("should not open".into());
            }
            continue;
        }
        let (id, info) = match engine().open(&path, None) {
            Ok(v) => v,
            Err(e) => {
                fail(format!("does not open: {e:?}"));
                continue;
            }
        };
        let want_format = match path.extension().and_then(|e| e.to_str()) {
            Some("txt") => Format::Txt,
            Some("fb2") => Format::Fb2,
            Some("cbz") => Format::Cbz,
            Some("cbr") => Format::Cbr,
            Some("cb7") => Format::Cb7,
            Some("djvu") => Format::Djvu,
            Some("xps") => Format::Xps,
            other => panic!("unexpected fixture extension {other:?}"),
        };
        if info.format != want_format {
            fail(format!("format {:?}", info.format));
        }
        if u64::from(info.page_count) != exp["pages"].as_u64().unwrap_or(0) {
            fail(format!(
                "{} pages, expected {}",
                info.page_count, exp["pages"]
            ));
        }
        for (i, size) in exp["page_sizes_pt"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let (w, h) = (
                size[0].as_f64().unwrap_or(0.0),
                size[1].as_f64().unwrap_or(0.0),
            );
            let got = info.page_sizes[i];
            if (f64::from(got.w) - w).abs() > 1.0 || (f64::from(got.h) - h).abs() > 1.0 {
                fail(format!(
                    "page {} is {}x{}, expected {w}x{h}",
                    i + 1,
                    got.w,
                    got.h
                ));
            }
        }
        if info.title.as_deref() != exp["title"].as_str() {
            fail(format!("title {:?}", info.title));
        }
        let outline = exp["outline"].as_u64().unwrap_or(0) as usize;
        if count_outline(&info.outline) != outline {
            fail(format!(
                "{} contents entries, expected {outline}",
                count_outline(&info.outline)
            ));
        }
        if let (Some(needle), Some(hits)) = (exp["needle"].as_str(), exp["needle_hits"].as_u64()) {
            let n = engine().find(id, needle, CASELESS, |_| true).unwrap() as u64;
            if n != hits {
                fail(format!("{n} hits for {needle}, expected {hits}"));
            }
        }
        // A broken file opens with what MuPDF could read, which may be nothing.
        if !name.contains("broken") && ink_ratio(&page_one(id)) < 0.001 {
            fail("page 1 is blank".into());
        }
        engine().close(id);
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Project Gutenberg's Kindle editions of Alice (fetch_real_world.py; skipped
/// when not fetched). MOBI reads as a book; KF8 (.azw3) is refused, since
/// MuPDF would show only its cover.
#[test]
fn kindle_books_from_gutenberg() {
    let real = fixtures_dir().join("real");
    let mobi = real.join("alice-gutenberg-11.mobi");
    if mobi.exists() {
        let (id, info) = engine().open(&mobi, None).unwrap();
        assert_eq!(info.format, Format::Mobi);
        assert!(info.page_count > 50, "{} pages", info.page_count);
        assert!(ink_ratio(&page_one(id)) > 0.001);
        let hits = engine().find(id, "Alice", CASELESS, |_| true).unwrap();
        assert!(hits > 100, "{hits} hits for Alice");
        engine().close(id);
    } else {
        eprintln!("skip: {} not fetched", mobi.display());
    }
    let azw3 = real.join("alice-gutenberg-11.azw3");
    if azw3.exists() {
        assert!(matches!(
            engine().open(&azw3, None),
            Err(OpenError::Unsupported)
        ));
    }
}

/// Books lay out again at a new page or text size: page count and sizes
/// change, the default layout gives the oracle's count back, bad layouts and
/// PDFs are refused, and pages drawn afterwards (on any worker) have the new
/// size.
#[test]
fn books_lay_out_again() {
    use kitab_core::BookLayout;
    let name = "01-epub3-basic.epub";
    let oracle = expected()["epub"][name]["pages_at_400x600_11pt"]
        .as_u64()
        .unwrap() as u32;
    let (id, info) = engine().open(&epub(name), None).unwrap();
    assert!(info.reflowable);
    assert_eq!(info.page_count, oracle);

    let wide = BookLayout {
        width: 800.0,
        height: 600.0,
        ..BookLayout::DEFAULT
    };
    let w = engine().relayout(id, wide).unwrap();
    assert!(
        w.page_count < oracle,
        "wider pages: {} vs {oracle}",
        w.page_count
    );
    assert!(
        w.page_sizes
            .iter()
            .all(|s| (s.w - 800.0).abs() < 1.0 && (s.h - 600.0).abs() < 1.0)
    );
    assert!(
        w.outline
            .iter()
            .all(|o| o.page.is_none_or(|p| p < w.page_count))
    );

    let big = BookLayout { em: 18.0, ..wide };
    let b = engine().relayout(id, big).unwrap();
    assert!(
        b.page_count > w.page_count,
        "bigger text: {} vs {}",
        b.page_count,
        w.page_count
    );

    // Every page after the change is drawn at the new size, whichever worker
    // draws it (helpers reopen the book at the new layout).
    engine().set_generation(id, 1);
    let pages: Vec<u32> = (0..b.page_count.min(8)).collect();
    let handles: Vec<_> = pages
        .into_iter()
        .map(|page| {
            std::thread::spawn(move || {
                engine()
                    .render(
                        id,
                        RenderRequest {
                            page,
                            scale: 0.5,
                            rotation: 0,
                            tile: None,
                            generation: 1,
                        },
                    )
                    .unwrap()
                    .unwrap()
            })
        })
        .collect();
    for h in handles {
        let bmp = h.join().unwrap();
        assert!(
            (bmp.width as f32 - 400.0).abs() <= 1.0,
            "width {}",
            bmp.width
        );
        assert!(
            (bmp.height as f32 - 300.0).abs() <= 1.0,
            "height {}",
            bmp.height
        );
    }

    let back = engine().relayout(id, BookLayout::DEFAULT).unwrap();
    assert_eq!(back.page_count, oracle);

    // Typography opens the book again under the reader's style sheet: roomier
    // lines and margins take more pages; the default brings the oracle back.
    let roomy = BookLayout {
        style: kitab_core::BookStyle {
            face: kitab_core::BookFace::Sans,
            line_spacing: Some(2.4),
            margin: Some(4.0),
            ..kitab_core::BookStyle::DEFAULT
        },
        ..BookLayout::DEFAULT
    };
    let r = engine().relayout(id, roomy).unwrap();
    assert!(r.page_count > oracle, "roomy: {} vs {oracle}", r.page_count);
    let plain = engine().relayout(id, BookLayout::DEFAULT).unwrap();
    assert_eq!(plain.page_count, oracle);
    let bad_style = BookLayout {
        style: kitab_core::BookStyle {
            line_spacing: Some(9.0),
            ..kitab_core::BookStyle::DEFAULT
        },
        ..BookLayout::DEFAULT
    };
    assert!(engine().relayout(id, bad_style).is_err());

    for bad in [
        BookLayout {
            width: f32::NAN,
            ..BookLayout::DEFAULT
        },
        BookLayout {
            width: 50.0,
            ..BookLayout::DEFAULT
        },
        BookLayout {
            em: 200.0,
            ..BookLayout::DEFAULT
        },
    ] {
        assert!(engine().relayout(id, bad).is_err(), "{bad:?}");
    }
    engine().close(id);

    let (pdf_id, _) = engine().open(&pdf("01-text-outline.pdf"), None).unwrap();
    assert!(engine().relayout(pdf_id, BookLayout::DEFAULT).is_err());
    engine().close(pdf_id);
}

/// MANIFEST epub/03: the note marks are links whose own text is a mark, and
/// the text at their targets is the note (shown as a popover, not a jump).
#[test]
fn footnote_links_lead_to_their_notes() {
    use kitab_core::LinkTarget;
    use kitab_core::notes::{NoteY, is_note_mark, note_text, text_in};
    let (id, _) = engine()
        .open(&epub("03-footnotes-images.epub"), None)
        .unwrap();
    let mut notes = Vec::new();
    for page in 0..3 {
        let chars = engine().page_chars(id, page).unwrap();
        for link in engine().links(id, page).unwrap() {
            let mark = text_in(&chars, link.rect);
            let LinkTarget::Page { page: to, y, .. } = link.target else {
                continue;
            };
            if !is_note_mark(&mark) {
                continue;
            }
            let target = engine().page_chars(id, to).unwrap();
            notes.push((
                mark.trim().to_string(),
                note_text(&target, NoteY::of(y, link.text_y), Some(&mark), 600, true),
            ));
        }
    }
    engine().close(id);
    assert_eq!(notes.len(), 2, "{notes:?}");
    notes.sort();
    assert_eq!(notes[0].0, "1");
    assert_eq!(notes[0].1, "1. The first footnote, shown as a popover.");
    assert_eq!(notes[1].1, "2. The second footnote.");
}

/// GitHub #101: two chapters number their note [1]; the first one's note has
/// no number of its own, and the second's, just after it, does. Whatever the
/// margins, each link shows the note it points at, and jumps where it did.
#[test]
fn a_note_link_shows_the_note_it_points_at() {
    use kitab_core::LinkTarget;
    use kitab_core::notes::{NoteY, note_text};
    let path = epub_of(
        "two-notes",
        &[
            (
                "a.xhtml",
                "<p>Receipt <a href=\"n.xhtml#first\">[1]</a> <a href=\"n.xhtml#second\">[1]</a> \
                 <a href=\"n.xhtml#all\">[1]</a></p>",
            ),
            (
                "n.xhtml",
                "<div id=\"all\"><h1>Endnotes</h1><p>1. OMEGA: a list.</p></div>\
                 <div style=\"margin:1.7em 0\" id=\"first\"><p>ALPHA: receipt for apples.</p></div>\
                 <div style=\"margin:1.7em 0\"><p id=\"second\">1. BETA: recipe for bananas.</p></div>",
            ),
        ],
    );
    for margin in [None, Some(0.0), Some(1.0), Some(4.0)] {
        let layout = kitab_core::BookLayout {
            style: kitab_core::BookStyle {
                margin,
                ..kitab_core::BookStyle::DEFAULT
            },
            ..kitab_core::BookLayout::DEFAULT
        };
        let (id, _) = engine().open(&path, None).unwrap();
        engine().relayout(id, layout).unwrap();
        let notes: Vec<String> = engine()
            .links(id, 0)
            .unwrap()
            .into_iter()
            .map(|link| {
                let LinkTarget::Page { page, y, .. } = link.target else {
                    panic!("{link:?}");
                };
                let chars = engine().page_chars(id, page).unwrap();
                note_text(&chars, NoteY::of(y, link.text_y), Some("[1]"), 600, true)
            })
            .collect();
        for note in [
            "ALPHA: receipt for apples.",
            "1. BETA: recipe for bananas.",
            "1. OMEGA: a list.",
        ] {
            assert!(notes.iter().any(|n| n == note), "{margin:?}: {notes:?}");
        }
        engine().close(id);
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// View picture (GitHub #81): a book's illustration is found where it is
/// drawn and comes out as PNG at its own size; a comic's page, which is
/// all picture, is the page and isn't offered.
#[test]
fn pictures_on_a_page_open_on_their_own() {
    let (id, info) = engine()
        .open(&epub("03-footnotes-images.epub"), None)
        .unwrap();
    let mut found = None;
    for page in 0..info.page_count {
        let pictures = engine().page_pictures(id, page).unwrap();
        if let Some(r) = pictures.first() {
            found = Some((page, *r));
            break;
        }
    }
    let (page, r) = found.expect("the book has a picture");
    let size = info.page_sizes[page as usize];
    assert!(
        r.w > 0.0 && r.h > 0.0 && r.x >= 0.0 && r.x + r.w <= size.w + 1.0,
        "{r:?}"
    );
    let (png, w, h) = engine()
        .page_picture(id, page, 0)
        .unwrap()
        .expect("its PNG");
    assert!(png.starts_with(b"\x89PNG"), "PNG bytes");
    assert!(w >= 24 && h >= 24, "{w} x {h}");
    assert!(engine().page_picture(id, page, 99).unwrap().is_none());
    engine().close(id);

    let path = fixtures_dir().join("other").join("03-comic.cbz");
    let (id, _) = engine().open(&path, None).unwrap();
    assert!(engine().page_pictures(id, 0).unwrap().is_empty());
    engine().close(id);
}

/// Printing Markdown: Kitab writes the document as HTML (kitab-md's
/// print module) and MuPDF lays it out on A4, like an EPUB chapter.
#[test]
fn printable_html_lays_out_on_a4() {
    let dir = std::env::temp_dir().join(format!("kitab-print-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("kitab-print-test.html");
    let mut body = String::from("<!DOCTYPE html><html><body><h1>Title</h1>");
    for i in 0..120 {
        body.push_str(&format!(
            "<p>Paragraph {i} of plain sample text for the printer.</p>"
        ));
    }
    body.push_str("<pre>fn main() {}</pre></body></html>");
    std::fs::write(&file, body).unwrap();
    let layout = kitab_core::BookLayout {
        width: 595.0,
        height: 842.0,
        em: 10.5,
        ..kitab_core::BookLayout::DEFAULT
    };
    let (id, info) = engine().open_with(&file, None, layout).unwrap();
    assert!(info.page_count >= 2, "{} pages", info.page_count);
    let size = info.page_sizes[0];
    assert!(
        (size.w - 595.0).abs() < 1.0 && (size.h - 842.0).abs() < 1.0,
        "{size:?}"
    );
    assert!(ink_ratio(&page_one(id)) > 0.001);
    engine().close(id);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn other_html_files_stay_unsupported() {
    let dir = std::env::temp_dir().join(format!("kitab-html-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("page.html");
    std::fs::write(&file, "<html><body><p>hi</p></body></html>").unwrap();
    assert!(matches!(
        engine().open(&file, None),
        Err(OpenError::Unsupported)
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

fn render(
    id: kitab_mupdf::DocId,
    page: u32,
    scale: f32,
    tile: Option<kitab_core::TilePx>,
) -> kitab_core::Bitmap {
    engine()
        .render(
            id,
            RenderRequest {
                page,
                scale,
                rotation: 0,
                tile,
                generation: 0,
            },
        )
        .unwrap()
        .unwrap()
}

/// Comics in RAR and 7z and DjVu draw through Kitab's own page source: every
/// page draws (WebP too, which MuPDF can't decode), at any zoom and in tiles;
/// DjVu text reads; pages save to a PDF; two opens of a file share it.
#[test]
fn comics_and_djvu_draw_through_kitabs_page_source() {
    let other = fixtures_dir().join("other");
    let (cb7, info) = engine().open(&other.join("07-comic.cb7"), None).unwrap();
    for page in 0..info.page_count {
        assert!(
            ink_ratio(&render(cb7, page, 0.5, None)) > 0.001,
            "cb7 page {}",
            page + 1
        );
    }
    engine().close(cb7);
    for name in ["08-stored-rar5.cbr", "09-stored-rar4.cbr"] {
        let (id, info) = engine().open(&other.join(name), None).unwrap();
        let last = render(id, info.page_count - 1, 0.5, None);
        assert!(ink_ratio(&last) > 0.001, "{name}");
        engine().close(id);
    }

    let djvu = other.join("11-scan-cyrillic.djvu");
    let (a, info) = engine().open(&djvu, None).unwrap();
    let (b, _) = engine().open(&djvu, None).unwrap();
    // A thumbnail, the page, and a tile at 300 %.
    let small = render(a, 5, 0.2, None);
    let page = render(a, 5, 1.5, None);
    assert!(ink_ratio(&small) > 0.001 && ink_ratio(&page) > 0.001);
    let size = info.page_sizes[5];
    assert_eq!(page.width, (size.w * 1.5).round() as u32);
    let tile = kitab_core::TilePx {
        x: 256,
        y: 256,
        w: 256,
        h: 256,
    };
    assert_eq!(render(a, 5, 3.0, Some(tile)).width, 256);
    assert!(engine().page_has_text(a, 5).unwrap());
    assert!(!engine().page_chars(a, 5).unwrap().is_empty());
    // The second open still draws once the first is closed.
    engine().close(a);
    assert!(ink_ratio(&render(b, 0, 1.0, None)) > 0.001);

    // Save two pages as a PDF: they draw there at full size.
    let out = std::env::temp_dir().join(format!("kitab-djvu-pages-{}.pdf", std::process::id()));
    assert_eq!(engine().write_pdf(b, vec![0, 5], out.clone()).unwrap(), 2);
    engine().close(b);
    let (pdf, pdf_info) = engine().open(&out, None).unwrap();
    assert_eq!(pdf_info.page_count, 2);
    assert!(ink_ratio(&page_one(pdf)) > 0.001);
    engine().close(pdf);
    let _ = std::fs::remove_file(&out);
}

/// GitHub #7: a plain .zip, .rar or .7z of pictures opens as a comic; one
/// with no pictures in it is refused, not shown empty.
#[test]
fn plain_archives_of_pictures_open_as_comics() {
    let other = fixtures_dir().join("other");
    let dir = std::env::temp_dir().join(format!("kitab-archives-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (from, to, format) in [
        ("03-comic.cbz", "pictures.zip", Format::Cbz),
        ("08-stored-rar5.cbr", "pictures.rar", Format::Cbr),
        ("07-comic.cb7", "pictures.7z", Format::Cb7),
    ] {
        let path = dir.join(to);
        std::fs::copy(other.join(from), &path).unwrap();
        let (id, info) = engine().open(&path, None).unwrap();
        assert_eq!(info.format, format, "{to}");
        assert!(info.page_count > 0, "{to}");
        assert!(ink_ratio(&render(id, 0, 0.5, None)) > 0.001, "{to}");
        engine().close(id);
    }
    // An empty ZIP: just the end-of-central-directory record.
    let empty = dir.join("nothing.zip");
    let mut eocd = b"PK\x05\x06".to_vec();
    eocd.resize(22, 0);
    std::fs::write(&empty, eocd).unwrap();
    assert!(engine().open(&empty, None).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn djvu_links_go_to_pages_and_web_addresses() {
    use djvu_rs::annotation::{Annotation, MapArea, Rect, Shape};
    use djvu_rs::djvu_mut::DjVuDocumentMut;
    use kitab_core::LinkTarget;

    // The scan has no links: give page 1 three, in DjVu's own pixels
    // (129 dpi, counted from the bottom).
    let src = std::fs::read(fixtures_dir().join("other/11-scan-cyrillic.djvu")).unwrap();
    let area = |url: &str, shape: Shape| MapArea {
        url: url.into(),
        target: None,
        description: String::new(),
        shape,
        border: None,
        highlight: None,
        extra: Vec::new(),
    };
    let areas = [
        area(
            "#+2",
            Shape::Rect(Rect {
                x: 129,
                y: 258,
                width: 258,
                height: 129,
            }),
        ),
        area(
            "https://example.org/",
            Shape::Poly(vec![(0, 0), (129, 0), (129, 129)]),
        ),
        // Never followed: scripts, files.
        area(
            "javascript:alert(1)",
            Shape::Rect(Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            }),
        ),
    ];
    let mut doc = DjVuDocumentMut::from_bytes(&src).unwrap();
    doc.page_mut(0)
        .unwrap()
        .set_annotations(&Annotation::default(), &areas);
    let path = std::env::temp_dir().join(format!("kitab-djvu-links-{}.djvu", std::process::id()));
    std::fs::write(&path, doc.into_bytes()).unwrap();

    let (id, info) = engine().open(&path, None).unwrap();
    let links = engine().links(id, 0).unwrap();
    let h = info.page_sizes[0].h;
    assert_eq!(links.len(), 2, "{links:?}");
    // 129 px at 129 dpi is 72 pt.
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let r = links[0].rect;
    assert_eq!(
        links[0].target,
        LinkTarget::Page {
            page: 2,
            x: None,
            y: None
        }
    );
    assert!(
        near(r.x, 72.0) && near(r.w, 144.0) && near(r.h, 72.0),
        "{r:?}"
    );
    assert!(near(r.y, h - 216.0), "{r:?}");
    let r = links[1].rect;
    assert_eq!(
        links[1].target,
        LinkTarget::Uri("https://example.org/".into())
    );
    assert!(
        near(r.x, 0.0) && near(r.y, h - 72.0) && near(r.w, 72.0),
        "{r:?}"
    );
    // Pages without links have none.
    assert!(engine().links(id, 1).unwrap().is_empty());
    engine().close(id);
    let _ = std::fs::remove_file(&path);
}

/// GitHub #179: a link's destination says where across the page, too.
#[test]
fn a_links_left_is_kept() {
    let pdf = "%PDF-1.7\n1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n\
        2 0 obj\n<</Type/Pages/Count 2/Kids[3 0 R 4 0 R]>>\nendobj\n\
        3 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 600]/Annots[5 0 R]>>\nendobj\n\
        4 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 2400 600]>>\nendobj\n\
        5 0 obj\n<</Type/Annot/Subtype/Link/Rect[10 10 90 40]/Dest[4 0 R/XYZ 1840 550 0]>>\nendobj\n\
        trailer\n<</Root 1 0 R>>\n%%EOF\n";
    let path = std::env::temp_dir().join(format!("kitab-179-{}.pdf", std::process::id()));
    std::fs::write(&path, pdf).unwrap();
    let (id, _) = engine().open(&path, None).unwrap();
    let links = engine().links(id, 0).unwrap();
    engine().close(id);
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        links[0].target,
        kitab_core::LinkTarget::Page {
            page: 1,
            x: Some(1840.0),
            y: Some(50.0)
        }
    );
}

/// An EPUB 3 of `chapters` (file name, body), in reading order, with a
/// contents entry each. `name` keeps parallel tests' files apart.
fn epub_of(name: &str, chapters: &[(&str, &str)]) -> std::path::PathBuf {
    // A file name as a URL writes it.
    let href = |f: &str| f.replace(' ', "%20").replace('#', "%23");
    let page = |body: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" \
             xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>t</title></head><body>{body}</body></html>"
        )
    };
    let mut entries = vec![
        ("mimetype".to_string(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".to_string(),
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_vec(),
        ),
    ];
    let (mut manifest, mut spine, mut toc) = (String::new(), String::new(), String::new());
    for (i, (file, body)) in chapters.iter().enumerate() {
        let link = href(file);
        manifest.push_str(&format!(
            "<item id=\"c{i}\" href=\"{link}\" media-type=\"application/xhtml+xml\"/>"
        ));
        spine.push_str(&format!("<itemref idref=\"c{i}\"/>"));
        toc.push_str(&format!("<li><a href=\"{link}\">Chapter {i}</a></li>"));
        entries.push((format!("OEBPS/{file}"), page(body).into_bytes()));
    }
    entries.push((
        "OEBPS/nav.xhtml".to_string(),
        page(&format!("<nav epub:type=\"toc\"><ol>{toc}</ol></nav>")).into_bytes(),
    ));
    entries.push((
        "OEBPS/content.opf".to_string(),
        format!(
            "<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" \
             unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
             <dc:identifier id=\"id\">kitab-{name}</dc:identifier><dc:title>{name}</dc:title>\
             <dc:language>en</dc:language><meta property=\"dcterms:modified\">2026-01-01T00:00:00Z</meta>\
             </metadata><manifest><item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" \
             properties=\"nav\"/>{manifest}</manifest><spine>{spine}</spine></package>"
        )
        .into_bytes(),
    ));
    let dir = std::env::temp_dir().join(format!("kitab-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.epub"));
    std::fs::write(&path, stored_zip(&entries)).unwrap();
    path
}

/// GitHub #173 and #145: a soft hyphen a line breaks at is drawn as "-" but
/// read as what it is, so the word stays one; a printed hyphen stays.
#[test]
fn a_word_broken_at_a_soft_hyphen_stays_one_word() {
    let path = epub_of(
        "soft-hyphen",
        &[(
            "a.xhtml",
            "<p style=\"width:5em\">Airport co&#173;operation.</p><p>ABC-<br/>123</p>",
        )],
    );
    let (id, _) = engine().open(&path, None).unwrap();
    let text = engine().page_plain_text(id, 0).unwrap();
    assert!(text.contains("cooperation."), "{text:?}");
    assert!(text.contains("ABC-\n123"), "{text:?}");
    let count = |needle| engine().find(id, needle, CASELESS, |_| true).unwrap();
    assert_eq!(count("cooperation"), 1);
    assert_eq!(count("co- operation"), 0);
    // Pasted from the book's own source.
    assert_eq!(count("co\u{ad}operation"), 1);
    // The broken word is still drawn with its hyphen.
    let chars = engine().page_chars(id, 0).unwrap();
    assert!(
        chars.iter().any(|c| c.ch == '\u{ad}' && c.rect.w > 1.0),
        "{chars:?}"
    );
    engine().close(id);
    let out = kitab_mupdf::export::to_text(&path, None, None)
        .unwrap()
        .text;
    assert!(out.contains("cooperation."), "{out:?}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// GitHub #144: a "#" in a chapter's file name (written %23 in a link) is
/// part of the name; only the one after it starts the fragment.
#[test]
fn a_chapter_with_a_hash_in_its_name_is_linked_to() {
    let path = epub_of(
        "hash-name",
        &[
            (
                "index.xhtml",
                "<p><a href=\"C%23%20guide.xhtml#sample\">Sample code</a></p>\
                 <p><a href=\"C%23%20guide.xhtml\">Guide</a></p>",
            ),
            (
                "C# guide.xhtml",
                "<p id=\"sample\">Diagram.</p><p><a href=\"#sample\">Here</a></p>",
            ),
        ],
    );
    let (id, info) = engine().open(&path, None).unwrap();
    let pages = |page| {
        engine()
            .links(id, page)
            .unwrap()
            .into_iter()
            .map(|l| match l.target {
                kitab_core::LinkTarget::Page { page, .. } => Some(page),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(pages(0), [Some(1), Some(1)]);
    assert_eq!(pages(1), [Some(1)]);
    assert_eq!(info.outline[1].page, Some(1));
    engine().close(id);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// GitHub #202: a Latin letter the book typeface lacks is drawn from a
/// system font, not left blank.
#[cfg(any(windows, target_os = "macos"))]
#[test]
fn latin_letters_the_book_face_lacks_are_drawn() {
    for (name, letter) in [("sharp-s", "\u{1E9E}"), ("z-circumflex", "\u{1E90}")] {
        let path = epub_of(name, &[("a.xhtml", &format!("<p>{letter}</p>"))]);
        let (id, _) = engine().open(&path, None).unwrap();
        assert!(ink_ratio(&page_one(id)) > 0.0, "{name} is blank");
        engine().close(id);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

/// GitHub #220: a book set in a font of the reader's own, bold and italic
/// too. One that isn't installed leaves the book as it is. (As with the
/// presets, a font the book gives in a `style` attribute stays.)
#[cfg(any(windows, target_os = "macos"))]
#[test]
fn a_book_is_set_in_a_font_of_your_own() {
    use kitab_core::{BookFace, BookLayout, BookStyle, FontName};
    let body = "<p>Plain</p><p><b>Heavy</b></p>\
                <p><i>Slant</i></p><p><b><i>Both</i></b></p>";
    let path = epub_of("own-font", &[("a.xhtml", body)]);
    let (id, _) = engine().open(&path, None).unwrap();
    let set = |face| {
        let style = BookStyle {
            face,
            ..BookStyle::DEFAULT
        };
        let layout = BookLayout {
            style,
            ..BookLayout::DEFAULT
        };
        engine().relayout(id, layout).unwrap();
        page_one(id).bgra
    };
    let own = |name: &str| set(BookFace::Other(FontName::new(name).unwrap()));
    let book = set(BookFace::Book);
    let georgia = own("Georgia");
    assert!(georgia != book, "Georgia shows");
    assert!(georgia != set(BookFace::Serif), "not the built-in serif");
    assert!(own("georgia") == georgia, "whatever its case");
    assert!(own("Comic Sans MS") != georgia, "another font");
    assert!(own("No Such Font 220") == book, "the book's own");
    engine().close(id);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// GitHub #174: a phrase a page break splits is found once, at any size.
#[test]
fn a_phrase_split_between_two_pages_is_found() {
    let words: String = (1..=750).map(|n| format!("shell{n:03} ")).collect();
    let second: String = "<p>anchor drift</p>".into();
    let path = epub_of(
        "page-phrase",
        &[
            ("a.xhtml", &format!("<p>{words}ending</p>")),
            ("b.xhtml", &second),
        ],
    );
    let (id, info) = engine().open(&path, None).unwrap();
    assert!(info.page_count > 2);
    let first = engine().page_plain_text(id, 0).unwrap();
    let next = engine().page_plain_text(id, 1).unwrap();
    let phrase = format!(
        "{} {}",
        first.split_whitespace().last().unwrap(),
        next.split_whitespace().next().unwrap()
    );
    let mut hits = Vec::new();
    engine()
        .find(id, &phrase, CASELESS, |hit| {
            hits.push(hit);
            true
        })
        .unwrap();
    assert_eq!(hits.len(), 1, "{phrase}");
    assert_eq!(hits[0].page, 0);
    assert!(!hits[0].quads.is_empty() && !hits[0].over.is_empty());
    // A new chapter is a real break.
    let across = engine()
        .find(id, "ending anchor", CASELESS, |_| true)
        .unwrap();
    assert_eq!(across, 0);
    engine().close(id);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// GitHub #125: Export as text, `kitab text` and Export as Markdown read a
/// DjVu's own text layer; MuPDF, which they opened it with, has no DjVu.
#[test]
fn a_djvus_text_exports() {
    use kitab_mupdf::export::{MarkdownOptions, to_markdown, to_text};
    let djvu = fixtures_dir().join("other/11-scan-cyrillic.djvu");
    let all = to_text(&djvu, None, None).unwrap();
    assert_eq!(all.pages, 12);
    assert!(all.text.contains("углекислота"), "{:.200}", all.text);
    let one = to_text(&djvu, None, Some(&[5])).unwrap();
    assert_eq!(one.pages, 1);
    assert!(!one.text.trim().is_empty() && all.text.contains(one.text.trim()));
    let opts = MarkdownOptions {
        pages: Some(vec![5]),
        page_markers: true,
        ..Default::default()
    };
    let md = to_markdown(&djvu, None, &opts).unwrap();
    assert!(
        md.text.starts_with("<!-- page 6 -->\n\n"),
        "{:.80}",
        md.text
    );
    assert!(to_text(&djvu, None, Some(&[12])).is_err());
}
