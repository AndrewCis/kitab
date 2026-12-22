// SPDX-License-Identifier: AGPL-3.0-or-later

//! Merging and inserting keep what the pages carry. The PDFs are built here,
//! object by object, saved by Kitab, then reopened and read back.

// Tests may unwrap (AGENTS.md rule 9).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::{Colorspace, Matrix};
use std::path::{Path, PathBuf};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kitab-merge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir.join(name)
}

fn stream(dict: &str, data: &str) -> String {
    format!(
        "<< {dict} /Length {} >>\nstream\n{data}\nendstream",
        data.len()
    )
}

/// Write a PDF whose object `n` is `objects[n - 1]`; object 1 is the catalog.
fn write_pdf(name: &str, objects: &[String]) -> PathBuf {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for at in offsets {
        out.extend(format!("{at:010} 00000 n \n").bytes());
    }
    let size = objects.len() + 1;
    out.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes(),
    );
    let path = temp(name);
    std::fs::write(&path, out).expect("writes");
    path
}

fn open(path: &Path) -> PdfDocument {
    PdfDocument::open(path.to_str().expect("utf-8")).expect("opens")
}

fn pixels(doc: &PdfDocument, page: i32) -> Vec<u8> {
    doc.load_page(page)
        .expect("page")
        .to_pixmap(&Matrix::IDENTITY, &Colorspace::device_rgb(), false, true)
        .expect("renders")
        .samples()
        .to_vec()
}

fn get(obj: &PdfObject, key: &str) -> Option<PdfObject> {
    obj.get_dict(key).expect("reads")
}

fn at(array: &PdfObject, i: i32) -> PdfObject {
    array.get_array(i).expect("reads").expect("item")
}

fn name_of(obj: &PdfObject, key: &str) -> String {
    get(obj, key)
        .map(|v| String::from_utf8_lossy(&v.as_name().expect("name")).into_owned())
        .unwrap_or_default()
}

fn annots(doc: &PdfDocument, page: i32) -> Vec<PdfObject> {
    let page = doc.find_page(page).expect("page");
    let Some(list) = get(&page, "Annots") else {
        return Vec::new();
    };
    (0..list.len().expect("len"))
        .map(|i| at(&list, i as i32))
        .collect()
}

fn subtypes(doc: &PdfDocument, page: i32) -> Vec<String> {
    annots(doc, page)
        .iter()
        .map(|a| name_of(a, "Subtype"))
        .collect()
}

fn number(obj: &PdfObject) -> i32 {
    assert!(obj.is_indirect().expect("reads"), "a reference");
    obj.as_indirect().expect("number")
}

fn page_number(doc: &PdfDocument, page: i32) -> i32 {
    number(&doc.find_page(page).expect("page"))
}

/// How many page objects the file holds, in the page tree or not.
fn page_objects(doc: &PdfDocument) -> usize {
    (1..doc.count_objects().expect("count") as i32)
        .filter(|&n| {
            let obj = doc.new_indirect(n, 0).expect("ref");
            obj.is_dict().unwrap_or(false) && name_of(&obj, "Type") == "Page"
        })
        .count()
}

/// Where each link of a page goes, as page indices; -1 for a web address.
fn link_targets(doc: &PdfDocument, page: i32) -> Vec<i32> {
    let count = doc.page_count().expect("count");
    annots(doc, page)
        .iter()
        .filter(|a| name_of(a, "Subtype") == "Link")
        .map(|a| {
            let dest = get(a, "Dest").or_else(|| get(a, "A").and_then(|act| get(&act, "D")));
            let Some(dest) = dest else { return -1 };
            let target = number(&at(&dest, 0));
            (0..count)
                .find(|&p| page_number(doc, p) == target)
                .expect("leads to a page of this file")
        })
        .collect()
}

/// Two pages, each with a note (with its popup and a reply), a highlight and
/// links to the other page: direct, by a named destination, by an action, and
/// out to the web.
fn reviewed(file: &str, word: &str) -> PathBuf {
    let content = |n: u32| {
        stream(
            "",
            &format!("BT /F 18 Tf 25 360 Td ({word} marker {n}) Tj ET 0 0 1 rg 30 200 90 30 re f"),
        )
    };
    let mark = stream(
        "/Type /XObject /Subtype /Form /BBox [25 356 200 376]",
        "1 1 0 rg 25 356 175 3 re f",
    );
    let page = |annots: &str, contents: u32| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 330 410] /Contents {contents} 0 R \
             /Resources << /Font << /F 7 0 R >> >> /Annots [{annots}] >>"
        )
    };
    let link = |y: u32, what: &str| {
        format!(
            "<< /Type /Annot /Subtype /Link /Rect [20 {y} 240 {}] /Border [0 0 0] {what} >>",
            y + 30
        )
    };
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /Names << /Dests << /Names [(far) [4 0 R /XYZ 0 410 0]] >> >> >>"
            .to_string(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_string(),
        page("8 0 R 9 0 R 10 0 R 11 0 R 12 0 R 13 0 R 14 0 R 15 0 R", 5),
        page("16 0 R 17 0 R", 6),
        content(1),
        content(2),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        // 8: note, 9: its popup, 10: a reply to it
        format!("<< /Type /Annot /Subtype /Text /Rect [30 300 50 320] /Contents ({word} note) /P 3 0 R /Popup 9 0 R >>"),
        "<< /Type /Annot /Subtype /Popup /Rect [60 260 200 320] /Parent 8 0 R >>".to_string(),
        "<< /Type /Annot /Subtype /Text /Rect [30 270 50 290] /Contents (reply) /IRT 8 0 R /P 3 0 R >>".to_string(),
        "<< /Type /Annot /Subtype /Highlight /Rect [25 356 200 376] /QuadPoints [25 376 200 376 25 356 200 356] /C [1 1 0] /P 3 0 R /AP << /N 18 0 R >> >>".to_string(),
        link(100, "/Dest [4 0 R /XYZ 0 410 0]"),
        link(140, "/A << /S /GoTo /D (far) >>"),
        link(180, "/A << /S /URI /URI (https://example.com/) >>"),
        link(60, "/Dest (far)"),
        "<< /Type /Annot /Subtype /Text /Rect [30 300 50 320] /Contents (second) /P 4 0 R >>".to_string(),
        link(100, "/Dest [3 0 R /Fit]"),
        mark,
    ];
    write_pdf(file, &objects)
}

fn plain(file: &str, word: &str) -> PathBuf {
    write_pdf(
        file,
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 330 410] /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_string(),
            stream("", &format!("BT /F 18 Tf 25 360 Td ({word}) Tj ET")),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ],
    )
}

fn merged(inputs: &[&Path], out: &str) -> PdfDocument {
    let out = temp(out);
    let inputs: Vec<_> = inputs.iter().map(|p| (p.to_path_buf(), None)).collect();
    kitab_mupdf::tools::merge(&inputs, &out).expect("merges");
    open(&out)
}

fn assert_same_look(doc: &PdfDocument, page: i32, source: &Path, source_page: i32) {
    assert!(
        pixels(doc, page) == pixels(&open(source), source_page),
        "page {page} looks unlike page {source_page} of {}",
        source.display()
    );
}

#[test]
fn merge_keeps_notes_highlights_and_links() {
    let a = reviewed("cedar.pdf", "Cedar");
    let b = reviewed("violet.pdf", "Violet");
    let doc = merged(&[&a, &b], "notes.pdf");
    assert_eq!(doc.page_count().expect("count"), 4);
    assert_eq!(page_objects(&doc), 4, "no page dragged in twice");
    for start in [0, 2] {
        assert_eq!(
            subtypes(&doc, start),
            [
                "Text",
                "Popup",
                "Text",
                "Highlight",
                "Link",
                "Link",
                "Link",
                "Link"
            ]
        );
        assert_eq!(subtypes(&doc, start + 1), ["Text", "Link"]);
        let to = start + 1;
        assert_eq!(link_targets(&doc, start), [to, to, -1, to]);
        assert_eq!(link_targets(&doc, start + 1), [start]);
        let list = annots(&doc, start);
        let note = number(&list[0]);
        assert_eq!(
            number(&get(&list[0], "Popup").expect("popup")),
            number(&list[1])
        );
        assert_eq!(number(&get(&list[1], "Parent").expect("parent")), note);
        assert_eq!(number(&get(&list[2], "IRT").expect("reply")), note);
        assert_eq!(
            number(&get(&list[0], "P").expect("page")),
            page_number(&doc, start)
        );
    }
    for (page, source, source_page) in [(0, &a, 0), (1, &a, 1), (2, &b, 0), (3, &b, 1)] {
        assert_same_look(&doc, page, source, source_page);
    }
}

#[test]
fn merging_one_file_twice_gives_each_copy_its_own_annotations() {
    let a = reviewed("twice.pdf", "Twice");
    let doc = merged(&[&a, &a], "twice-out.pdf");
    assert_ne!(number(&annots(&doc, 0)[0]), number(&annots(&doc, 2)[0]));
    assert_eq!(link_targets(&doc, 2), [3, 3, -1, 3]);
}

#[test]
fn inserting_one_page_drops_links_to_the_pages_left_behind() {
    let base = plain("base.pdf", "Base");
    let from = reviewed("from.pdf", "From");
    let out = temp("inserted.pdf");
    let (put, total) =
        kitab_mupdf::cli_ops::insert_pages(&base, None, &from, None, Some(&[0]), 1, &out)
            .expect("inserts");
    assert_eq!((put, total), (1, 2));
    let doc = open(&out);
    assert_eq!(
        subtypes(&doc, 1),
        ["Text", "Popup", "Text", "Highlight", "Link"]
    );
    assert_eq!(link_targets(&doc, 1), [-1]);
    assert_eq!(page_objects(&doc), 2, "the other source page stays out");
    assert_same_look(&doc, 1, &from, 0);

    // Both, the other way round: the links follow their pages.
    let out = temp("inserted-both.pdf");
    kitab_mupdf::cli_ops::insert_pages(&base, None, &from, None, Some(&[1, 0]), 0, &out)
        .expect("inserts");
    let doc = open(&out);
    assert_eq!(link_targets(&doc, 0), [1]);
    assert_eq!(link_targets(&doc, 1), [0, 0, -1, 0]);
    assert_eq!(page_objects(&doc), 3);
}

/// A link on every page to the next one must not walk the whole file by
/// recursion, and neither may an endless chain of replies.
#[test]
fn long_chains_of_links_and_replies_merge() {
    const PAGES: usize = 3000;
    const REPLIES: usize = 20_000;
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        String::new(),
    ];
    let first_reply = 3 + PAGES * 2;
    for i in 0..PAGES {
        let (page, link) = (3 + i * 2, 4 + i * 2);
        let next = 3 + ((i + 1) % PAGES) * 2;
        let mut list = format!("{link} 0 R");
        if i == 0 {
            // Newest first, so each reply names one not yet copied.
            for r in (0..REPLIES).rev() {
                list += &format!(" {} 0 R", first_reply + r);
            }
        }
        debug_assert_eq!(page, objects.len() + 1);
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [{list}] >>"
        ));
        objects.push(format!(
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [{next} 0 R /Fit] >>"
        ));
    }
    for r in 0..REPLIES {
        let irt = match r {
            0 => String::new(),
            _ => format!("/IRT {} 0 R", first_reply + r - 1),
        };
        objects.push(format!(
            "<< /Type /Annot /Subtype /Text /Rect [0 0 10 10] {irt} >>"
        ));
    }
    let kids: String = (0..PAGES).map(|i| format!("{} 0 R ", 3 + i * 2)).collect();
    objects[1] = format!("<< /Type /Pages /Kids [{kids}] /Count {PAGES} >>");
    let long = write_pdf("long.pdf", &objects);
    let doc = merged(&[&long, &plain("tail.pdf", "tail")], "long-out.pdf");
    assert_eq!(doc.page_count().expect("count") as usize, PAGES + 1);
    assert_eq!(link_targets(&doc, 41), [42]);
    assert_eq!(annots(&doc, 0).len(), 1 + REPLIES);
}

/// An action that names itself twice over must not be followed for ever.
#[test]
fn a_looping_action_chain_merges() {
    let looping = write_pdf(
        "loop.pdf",
        &[
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [4 0 R] >>".to_string(),
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A 5 0 R >>".to_string(),
            "<< /S /URI /URI (https://example.com/) /Next [5 0 R 5 0 R] >>".to_string(),
        ],
    );
    let doc = merged(&[&looping, &looping], "loop-out.pdf");
    assert_eq!(subtypes(&doc, 1), ["Link"]);
}

#[test]
fn merge_keeps_the_annotations_fixture_looking_the_same() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/pdf/09-annotations.pdf");
    let source = open(&fixture);
    let pages = source.page_count().expect("count");
    let doc = merged(&[&fixture, &plain("after.pdf", "after")], "fixture.pdf");
    for page in 0..pages {
        assert_eq!(subtypes(&doc, page), subtypes(&source, page));
        assert_same_look(&doc, page, &fixture, page);
    }
}

/// A page with a blue box, covered by a red one on a layer that is off and a
/// green one on a layer that is on. `by_default_off` says it the other way.
fn layered(file: &str, by_default_off: bool) -> PathBuf {
    let config = if by_default_off {
        "/BaseState /OFF /ON [6 0 R]"
    } else {
        "/OFF [5 0 R]"
    };
    write_pdf(
        file,
        &[
            format!("<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R 6 0 R] /D << {config} /Order [5 0 R 6 0 R] /Locked [6 0 R] >> >> >>"),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Properties << /Red 5 0 R /Green 6 0 R >> >> >>".to_string(),
            stream("", "0 0 1 rg 20 60 140 70 re f /OC /Red BDC 1 0 0 rg 20 60 70 70 re f EMC /OC /Green BDC 0 1 0 rg 90 60 70 70 re f EMC"),
            "<< /Type /OCG /Name (Alternate) >>".to_string(),
            "<< /Type /OCG /Name (Stamp) >>".to_string(),
        ],
    )
}

/// The names of the layers that are off by default.
fn hidden_layers(doc: &PdfDocument) -> Vec<String> {
    let props = get(&doc.catalog().expect("catalog"), "OCProperties").expect("layers");
    let config = get(&props, "D").expect("config");
    assert_ne!(name_of(&config, "BaseState"), "OFF");
    let Some(off) = get(&config, "OFF") else {
        return Vec::new();
    };
    (0..off.len().expect("len") as i32)
        .map(|i| {
            get(&at(&off, i), "Name")
                .expect("name")
                .as_string()
                .expect("text")
        })
        .collect()
}

#[test]
fn merge_keeps_hidden_layers_hidden() {
    let a = layered("layers-a.pdf", false);
    let b = layered("layers-b.pdf", true);
    let tail = plain("layers-tail.pdf", "tail");
    for (inputs, out) in [
        ([a.as_path(), tail.as_path(), b.as_path()], "layers.pdf"),
        ([b.as_path(), tail.as_path(), a.as_path()], "layers-rev.pdf"),
    ] {
        let doc = merged(&inputs, out);
        assert_eq!(hidden_layers(&doc), ["Alternate", "Alternate"]);
        for (page, source) in inputs.iter().enumerate() {
            assert_same_look(&doc, page as i32, source, 0);
        }
        let props = get(&doc.catalog().expect("catalog"), "OCProperties").expect("layers");
        assert_eq!(get(&props, "OCGs").expect("layers").len().expect("len"), 4);
        let config = get(&props, "D").expect("config");
        for (key, len) in [("Order", 4), ("Locked", 2)] {
            assert_eq!(get(&config, key).expect(key).len().expect("len"), len);
        }
    }
}

#[test]
fn inserting_layered_pages_keeps_both_files_settings() {
    let base = layered("insert-base.pdf", true);
    let from = layered("insert-from.pdf", false);
    let out = temp("insert-layers.pdf");
    kitab_mupdf::cli_ops::insert_pages(&base, None, &from, None, None, 1, &out).expect("inserts");
    let doc = open(&out);
    assert_same_look(&doc, 0, &base, 0);
    assert_same_look(&doc, 1, &from, 0);
}

/// Two pages and a Contents list of each kind of entry: a styled direct one
/// with a closed child group, one by name, one by action and a web address.
fn outlined(file: &str, word: &str) -> PathBuf {
    let page = |n: u32| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 {n}] >>");
    write_pdf(
        file,
        &[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R /Dests << /second [4 0 R /Fit] >> >>"
                .to_string(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_string(),
            page(100),
            page(101),
            "<< /Type /Outlines /First 6 0 R /Last 9 0 R /Count 3 >>".to_string(),
            format!(
                "<< /Title ({word} one) /Parent 5 0 R /Next 8 0 R /First 7 0 R /Last 7 0 R /Count -1 /Dest [3 0 R /XYZ 0 90 0] /C [1 0 0] /F 2 >>"
            ),
            format!("<< /Title ({word} child) /Parent 6 0 R /Dest /second >>"),
            format!(
                "<< /Title ({word} two) /Parent 5 0 R /Prev 6 0 R /Next 9 0 R /A << /S /GoTo /D [4 0 R /Fit] >> >>"
            ),
            format!(
                "<< /Title ({word} web) /Parent 5 0 R /Prev 8 0 R /A << /S /URI /URI (https://example.com/) >> >>"
            ),
        ],
    )
}

/// (depth, title, page index) of every entry, as Kitab's engine would list it.
fn contents(doc: &PdfDocument) -> Vec<(usize, String, Option<u32>)> {
    fn walk(out: &mut Vec<(usize, String, Option<u32>)>, items: &[mupdf::Outline], depth: usize) {
        for item in items {
            out.push((
                depth,
                item.title.clone(),
                item.dest.map(|d| d.loc.page_number),
            ));
            walk(out, &item.down, depth + 1);
        }
    }
    let mut out = Vec::new();
    walk(&mut out, &doc.outlines().expect("outline"), 0);
    out
}

#[test]
fn merge_keeps_each_files_contents_list() {
    let a = outlined("outline-a.pdf", "A");
    let b = outlined("outline-b.pdf", "B");
    let tail = plain("outline-tail.pdf", "tail");
    let doc = merged(&[&tail, &a, &tail, &b], "outline.pdf");
    let expected = |word: &str, start: u32| {
        [
            (0, format!("{word} one"), Some(start)),
            (1, format!("{word} child"), Some(start + 1)),
            (0, format!("{word} two"), Some(start + 1)),
            (0, format!("{word} web"), None),
        ]
    };
    assert_eq!(
        contents(&doc),
        [expected("A", 1), expected("B", 4)].concat()
    );
    let root = get(&doc.catalog().expect("catalog"), "Outlines").expect("outline");
    assert_eq!(
        get(&root, "Count").expect("count").as_int().expect("int"),
        6
    );
    let first = get(&root, "First").expect("first");
    assert_eq!(
        get(&first, "Count").expect("closed").as_int().expect("int"),
        -1
    );
    assert_eq!(get(&first, "F").expect("style").as_int().expect("int"), 2);
    assert_eq!(get(&first, "C").expect("colour").len().expect("len"), 3);
}

/// A two-page form with filled-in answers: a text field shown on both pages, a
/// checkbox, a radio pair, a choice and a signed signature. `prefix` starts
/// every field name; `font` is the form's `/F1`.
fn form(file: &str, prefix: &str, answer: &str, font: &str) -> PathBuf {
    let on = |state: &str| {
        stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 12 12]",
            &format!("% {state}\n0 g 2 2 8 8 re f"),
        )
    };
    let widget = |rect: &str, page: u32, more: &str| {
        format!("<< /Type /Annot /Subtype /Widget /Rect [{rect}] /P {page} 0 R /F 4 {more} >>")
    };
    let page = |annots: &str| {
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [{annots}] >>")
    };
    write_pdf(
        file,
        &[
            "<< /Type /Catalog /Pages 2 0 R /AcroForm 5 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_string(),
            page("7 0 R 9 0 R 11 0 R 13 0 R 14 0 R"),
            page("8 0 R"),
            "<< /Fields [6 0 R 9 0 R 10 0 R 13 0 R 14 0 R] /CO [6 0 R] /DA (/F1 10 Tf 0 g) /DR << /Font << /F1 17 0 R >> >> >>".to_string(),
            // 6: text field, 7 and 8: its widgets on each page
            format!("<< /FT /Tx /T ({prefix}name) /V ({answer}) /Kids [7 0 R 8 0 R] >>"),
            widget("10 160 150 180", 3, "/Parent 6 0 R"),
            widget("10 160 150 180", 4, "/Parent 6 0 R"),
            widget("10 130 22 142", 3, &format!("/FT /Btn /T ({prefix}tick) /V /Yes /AS /Yes /AP << /N << /Yes 15 0 R /Off 16 0 R >> >>")),
            // 10: radio field, 11 its chosen widget on page one, 12 one on no page
            format!("<< /FT /Btn /Ff 32768 /T ({prefix}radio) /V /B /Kids [11 0 R 12 0 R] >>"),
            widget("10 100 22 112", 3, "/Parent 10 0 R /AS /B /AP << /N << /B 15 0 R /Off 16 0 R >> >>"),
            widget("30 100 42 112", 3, "/Parent 10 0 R /AS /Off /AP << /N << /A 15 0 R /Off 16 0 R >> >>"),
            widget("10 70 100 90", 3, &format!("/FT /Ch /Ff 131072 /T ({prefix}pick) /Opt [(red) (blue)] /V (blue) /DA (/F1 9 Tf 0 g)")),
            widget("10 20 100 50", 3, &format!("/FT /Sig /T ({prefix}sig) /V << /Type /Sig /Contents <00> >>")),
            on("on"),
            stream("/Type /XObject /Subtype /Form /BBox [0 0 12 12]", ""),
            format!("<< /Type /Font /Subtype /Type1 /BaseFont /{font} >>"),
        ],
    )
}

/// The form's fields as `name=value`, in order.
fn values(doc: &PdfDocument) -> Vec<String> {
    let Some(form) = get(&doc.catalog().expect("catalog"), "AcroForm") else {
        return Vec::new();
    };
    let fields = get(&form, "Fields").expect("fields");
    (0..fields.len().expect("len") as i32)
        .map(|i| {
            let field = at(&fields, i);
            let value = get(&field, "V").expect("value");
            let value = match value.is_name().expect("kind") {
                true => name_of(&field, "V"),
                false => value.as_string().expect("text"),
            };
            format!(
                "{}={value}",
                get(&field, "T").expect("name").as_string().expect("text")
            )
        })
        .collect()
}

#[test]
fn merge_keeps_filled_in_forms() {
    let a = form("form-a.pdf", "a.", "Ann", "Helvetica");
    let b = form("form-b.pdf", "b.", "Bob", "Courier");
    let doc = merged(&[&a, &b], "forms.pdf");
    assert_eq!(
        values(&doc),
        [
            "a.name=Ann",
            "a.tick=Yes",
            "a.radio=B",
            "a.pick=blue",
            "b.name=Bob",
            "b.tick=Yes",
            "b.radio=B",
            "b.pick=blue"
        ]
    );
    // Signed signatures stay out; widgets, their field and pages are linked.
    assert_eq!(subtypes(&doc, 0), ["Widget"; 4]);
    assert_eq!(subtypes(&doc, 3), ["Widget"]);
    assert_eq!(page_objects(&doc), 4);
    let text = number(&get(&annots(&doc, 2)[0], "Parent").expect("field"));
    assert_eq!(
        number(&get(&annots(&doc, 3)[0], "Parent").expect("field")),
        text
    );
    assert_eq!(
        number(&get(&annots(&doc, 2)[0], "P").expect("page")),
        page_number(&doc, 2)
    );
    // The second file's /F1 is another font: it gets its own name.
    let acro = get(&doc.catalog().expect("catalog"), "AcroForm").expect("form");
    let fonts = get(&get(&acro, "DR").expect("DR"), "Font").expect("fonts");
    assert_eq!(
        name_of(&get(&fonts, "F1").expect("F1"), "BaseFont"),
        "Helvetica"
    );
    assert_eq!(
        name_of(&get(&fonts, "F1_2").expect("F1_2"), "BaseFont"),
        "Courier"
    );
    let da = |i| {
        get(&at(&get(&acro, "Fields").expect("fields"), i), "DA")
            .expect("DA")
            .as_string()
            .expect("text")
    };
    assert_eq!(da(0), "/F1 10 Tf 0 g");
    assert_eq!(da(4), "/F1_2 10 Tf 0 g");
    assert_eq!(get(&acro, "CO").expect("order").len().expect("len"), 2);
    // Kitab's own engine reads them as fields.
    let fields: usize = (0..4)
        .map(|p| doc.load_pdf_page(p).expect("page").widgets().count())
        .sum();
    assert_eq!(fields, 10);
    for (page, source) in [(1, &a), (3, &b)] {
        assert_same_look(&doc, page, source, 1);
    }
}

#[test]
fn fields_of_one_name_never_share_a_value() {
    let a = form("same-a.pdf", "", "Ann", "Helvetica");
    let b = form("same-b.pdf", "", "Bob", "Helvetica");
    let doc = merged(&[&a, &b, &a], "same.pdf");
    let mut expected = Vec::new();
    for (suffix, answer) in [("", "Ann"), ("_2", "Bob"), ("_3", "Ann")] {
        expected.push(format!("name{suffix}={answer}"));
        expected.push(format!("tick{suffix}=Yes"));
        expected.push(format!("radio{suffix}=B"));
        expected.push(format!("pick{suffix}=blue"));
    }
    assert_eq!(values(&doc), expected);
    assert_eq!(subtypes(&doc, 2), ["Widget"; 4]);
    assert_same_look(&doc, 3, &b, 1);

    // The same when the pages go into a file that has the form already.
    let out = temp("same-inserted.pdf");
    kitab_mupdf::cli_ops::insert_pages(&a, None, &b, None, None, 2, &out).expect("inserts");
    assert_eq!(
        values(&open(&out))[5..],
        ["name_2=Bob", "tick_2=Yes", "radio_2=B", "pick_2=blue"]
    );
}

#[test]
fn inserting_part_of_a_form_brings_only_its_fields() {
    let base = plain("form-base.pdf", "Base");
    let from = form("form-from.pdf", "", "Ann", "Helvetica");
    let out = temp("form-part.pdf");
    kitab_mupdf::cli_ops::insert_pages(&base, None, &from, None, Some(&[1]), 1, &out)
        .expect("inserts");
    let doc = open(&out);
    assert_eq!(values(&doc), ["name=Ann"]);
    assert_eq!(subtypes(&doc, 1), ["Widget"]);
    assert_eq!(page_objects(&doc), 2);
}

#[test]
fn every_fixture_merges_and_looks_the_same() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/pdf");
    let tail = plain("all-tail.pdf", "tail");
    for entry in std::fs::read_dir(dir).expect("fixtures") {
        let path = entry.expect("entry").path();
        let file = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("name")
            .to_string();
        if !file.ends_with(".pdf") {
            continue;
        }
        let locked = file.starts_with("04a") || file.starts_with("04c");
        let password = locked.then(|| "kitab".to_string());
        let out = temp(&format!("all-{file}"));
        let inputs = [(path.clone(), password), (tail.clone(), None)];
        let done = kitab_mupdf::tools::merge(&inputs, &out);
        // The truncated file and the one that isn't a PDF can't be merged,
        // as before.
        let broken = file.starts_with("05a") || file.starts_with("05c");
        assert_eq!(done.is_ok(), !broken, "{file}: {done:?}");
        // Damaged files have no sound original to compare with, and signed
        // ones lose their signatures' pictures.
        if done.is_err() || file.starts_with("05") || file.starts_with("08") {
            continue;
        }
        let mut source = open(&path);
        if locked {
            assert!(source.authenticate("kitab").expect("unlocks"));
        }
        let doc = open(&out);
        for page in 0..source.page_count().expect("count") {
            assert!(
                pixels(&doc, page) == pixels(&source, page),
                "{file} page {page}"
            );
        }
    }
}
