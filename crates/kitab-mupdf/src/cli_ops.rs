// SPDX-License-Identifier: AGPL-3.0-or-later

//! Engine operations only the `kitab` command line needs: pages from one
//! PDF put into another, and a rendered page saved as a PNG. Like the other
//! tools they read the source and write a new file next to the target, then
//! rename it, so the original is never changed and a failure leaves nothing.

use crate::tools::{open_pdf, same_file, save_pdf};
use kitab_core::Bitmap;
use mupdf::pdf::PageSelection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Write `src` with pages of `from` put in before page `before` (0-based;
/// the page count puts them at the end). `from_pages` (0-based, in this
/// order) picks the pages; `None` takes all of them. Returns (pages put in,
/// pages in the new file).
pub fn insert_pages(
    src: &Path,
    password: Option<&str>,
    from: &Path,
    from_password: Option<&str>,
    from_pages: Option<&[u32]>,
    before: u32,
    out: &Path,
) -> Result<(u32, u32), String> {
    if same_file(src, out) || same_file(from, out) {
        return Err("choose a different file name than the originals".into());
    }
    let mut doc = open_pdf(src, password)?;
    let other = open_pdf(from, from_password)?;
    let total = doc.page_count().map_err(|e| e.to_string())?.max(0) as u32;
    if before > total {
        return Err(format!(
            "page {} is outside 1–{}",
            before + 1,
            total.saturating_add(1)
        ));
    }
    let pages: Vec<usize> = match from_pages {
        Some([]) => return Err("no pages chosen".into()),
        Some(pages) => pages.iter().map(|p| *p as usize).collect(),
        None => (0..other.page_count().map_err(|e| e.to_string())?.max(0) as usize).collect(),
    };
    crate::graft::add_pages(&mut doc, &other, &pages, before as usize, false)
        .map_err(|e| format!("could not insert the pages: {e}"))?;
    let now = doc.page_count().map_err(|e| e.to_string())?.max(0) as u32;
    save_pdf(&doc, out)?;
    Ok((pages.len() as u32, now))
}

/// Write a PDF of `src`'s pages `order` (0-based, without repeats), in
/// exactly that order: the others are dropped, then each page is moved into
/// place. Returns the page count.
///
/// `PdfDocument::select_pages` (behind `tools::extract_pages` and
/// `pages::move_pages`) keeps pages in their original order, so "keep 3,1"
/// or a move came out unchanged; this does what the command asks. A moved
/// page keeps its object, so outline entries and links still find it.
pub fn arrange_pages(
    src: &Path,
    password: Option<&str>,
    order: &[u32],
    out: &Path,
) -> Result<u32, String> {
    if order.is_empty() {
        return Err("no pages chosen".into());
    }
    if same_file(src, out) {
        return Err("choose a different file name than the original".into());
    }
    let mut doc = open_pdf(src, password)?;
    arrange_in(&mut doc, order)?;
    save_pdf(&doc, out)?;
    Ok(order.len() as u32)
}

/// Put the pages of `doc` in `order` (0-based, each at most once); pages
/// left out are dropped.
pub(crate) fn arrange_in(doc: &mut mupdf::pdf::PdfDocument, order: &[u32]) -> Result<(), String> {
    if order.is_empty() {
        return Err("no pages chosen".into());
    }
    let total = doc.page_count().map_err(|e| e.to_string())?.max(0) as u32;
    let mut seen = HashSet::new();
    if order.iter().any(|p| *p >= total || !seen.insert(*p)) {
        return Err("a page the document doesn't have, or one chosen twice".into());
    }
    let labels = crate::page_labels::ranges(doc);
    let mut kept: Vec<u32> = order.to_vec();
    kept.sort_unstable();
    let unchanged = kept == order && kept.len() == total as usize;
    // A moved page hangs under another part of the page tree, so it takes
    // along what it had from its old parents.
    if kept != order {
        for &p in order {
            pin_inherited(doc, p)?;
        }
    }
    if kept.len() < total as usize {
        keep_pages(doc, &kept)?;
    }
    // `kept` is now the document's order; move each page to its place.
    for (i, want) in order.iter().enumerate() {
        let Some(j) = kept.iter().position(|p| p == want) else {
            continue;
        };
        if j != i {
            doc.move_page(j, i)
                .map_err(|e| format!("could not move a page: {e}"))?;
            let p = kept.remove(j);
            kept.insert(i, p);
        }
    }
    if unchanged {
        return Ok(());
    }
    crate::page_labels::rewrite(doc, labels, order, total).map_err(|e| e.to_string())
}

/// Drop every page but `kept` (0-based, ascending), and with them the form
/// fields shown only on the dropped ones: their names and values would stay
/// in the file otherwise. Fields shown nowhere at all are left alone.
fn keep_pages(doc: &mut mupdf::pdf::PdfDocument, kept: &[u32]) -> Result<(), String> {
    let err = |e: mupdf::Error| e.to_string();
    let form = doc
        .trailer()
        .and_then(|t| t.get_dict("Root"))
        .ok()
        .flatten()
        .and_then(|r| r.get_dict("AcroForm").ok().flatten());
    // Only a form needs its pages' boxes read.
    let total = match form {
        Some(_) => doc.page_count().map_err(err)?.max(0) as u32,
        None => 0,
    };
    let kept_set: HashSet<u32> = kept.iter().copied().collect();
    let (mut gone, mut stay) = (HashSet::new(), HashSet::new());
    for p in 0..total {
        let into = if kept_set.contains(&p) {
            &mut stay
        } else {
            &mut gone
        };
        let page = doc.find_page(i32::try_from(p).map_err(|e| e.to_string())?);
        let Some(annots) = page.map_err(err)?.get_dict("Annots").map_err(err)? else {
            continue;
        };
        for i in 0..annots.len().map_err(err)? {
            if let Some(a) = annots.get_array(i as i32).map_err(err)?
                && a.is_indirect().map_err(err)?
            {
                into.insert(a.as_indirect().map_err(err)?);
            }
        }
    }
    gone.retain(|a| !stay.contains(a));
    unlink_dropped(doc, &kept_set)?;
    doc.select_pages(PageSelection::Pages(
        kept.iter().map(|p| *p as usize).collect(),
    ))
    .map_err(|e| format!("could not select those pages: {e}"))?;
    let Some(form) = form else {
        return Ok(());
    };
    if let Some(mut fields) = form.get_dict("Fields").map_err(err)? {
        prune_fields(&mut fields, &mut gone, &mut HashSet::new(), 0)?;
    }
    // The calculation order names fields too.
    if let Some(mut order) = form.get_dict("CO").map_err(err)? {
        prune_fields(&mut order, &mut gone, &mut HashSet::new(), 0)?;
    }
    Ok(())
}

/// Take out what leads to the pages about to be dropped (all but `kept`).
fn unlink_dropped(doc: &mupdf::pdf::PdfDocument, kept: &HashSet<u32>) -> Result<(), String> {
    let err = |e: mupdf::Error| e.to_string();
    let (mut stay, mut gone) = (Vec::new(), HashSet::new());
    for p in 0..doc.page_count().map_err(err)? {
        let page = doc.find_page(p).map_err(err)?;
        if kept.contains(&(p as u32)) {
            stay.push(page);
        } else {
            gone.insert(page.as_indirect().map_err(err)?);
        }
    }
    crate::graft::unlink_pages(doc, &stay, &gone).map_err(err)
}

/// Take out of `list` (fields, or a field's kids) the boxes in `gone`, and
/// the fields whose kids all went, which join `gone`.
fn prune_fields(
    list: &mut mupdf::pdf::PdfObject,
    gone: &mut HashSet<i32>,
    seen: &mut HashSet<i32>,
    depth: u32,
) -> Result<(), String> {
    let err = |e: mupdf::Error| e.to_string();
    for i in (0..list.len().map_err(err)?).rev() {
        let i = i as i32;
        let Some(field) = list.get_array(i).map_err(err)? else {
            continue;
        };
        let number = if field.is_indirect().map_err(err)? {
            Some(field.as_indirect().map_err(err)?)
        } else {
            None
        };
        let mut out = number.is_some_and(|n| gone.contains(&n));
        // A hostile file could link fields in a circle.
        if !out
            && depth < 32
            && number.is_none_or(|n| seen.insert(n))
            && let Some(mut kids) = field.get_dict("Kids").map_err(err)?
            && kids.len().map_err(err)? > 0
        {
            prune_fields(&mut kids, gone, seen, depth + 1)?;
            out = kids.len().map_err(err)? == 0;
        }
        if out {
            gone.extend(number);
            list.array_delete(i).map_err(err)?;
        }
    }
    Ok(())
}

/// Write onto page `index` itself its size, crop, turn and resources,
/// those its parents in the page tree give it too.
fn pin_inherited(doc: &mupdf::pdf::PdfDocument, index: u32) -> Result<(), String> {
    let err = |e: mupdf::Error| e.to_string();
    let i = i32::try_from(index).map_err(|e| e.to_string())?;
    let mut page = doc.find_page(i).map_err(err)?;
    let get = |key: &str| page.get_dict_inheritable(key).map_err(err);
    let media = get("MediaBox")?;
    // A crop or turn it doesn't have is written as the default, or the new
    // parent's would apply.
    let crop = match get("CropBox")? {
        Some(c) => Some(c),
        None => get("MediaBox")?,
    };
    let rotate = match get("Rotate")? {
        Some(r) => r,
        None => mupdf::pdf::PdfObject::new_int(0).map_err(err)?,
    };
    let resources = get("Resources")?;
    for (key, value) in [
        ("MediaBox", media),
        ("CropBox", crop),
        ("Resources", resources),
    ] {
        if let Some(value) = value {
            page.dict_put(key, value).map_err(err)?;
        }
    }
    page.dict_put("Rotate", rotate).map_err(err)
}

/// Save a rendered page (BGRA on white, as [`crate::Engine::render`] gives
/// it) to `out` as an RGB PNG.
pub fn write_png(bitmap: &Bitmap, out: &Path) -> Result<(), String> {
    let (w, h) = (bitmap.width as usize, bitmap.height as usize);
    if w == 0 || h == 0 || bitmap.bgra.len() < w * h * 4 {
        return Err("the page drew nothing".into());
    }
    let wi = i32::try_from(bitmap.width).map_err(|e| e.to_string())?;
    let hi = i32::try_from(bitmap.height).map_err(|e| e.to_string())?;
    let mut pix = mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_rgb(), wi, hi, false)
        .map_err(|e| e.to_string())?;
    let stride = pix.stride().unsigned_abs();
    let samples = pix.samples_mut();
    for y in 0..h {
        let src = &bitmap.bgra[y * w * 4..(y + 1) * w * 4];
        let row = &mut samples[y * stride..y * stride + w * 3];
        for (dst, px) in row
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0)
        {
            // Opaque, so premultiplied and straight colour are the same.
            *dst = [px[2], px[1], px[0]];
        }
    }
    let tmp: PathBuf = out.with_extension("png.kitab-tmp");
    let name = tmp.to_str().ok_or("the file name is not valid Unicode")?;
    pix.save_as(name, mupdf::ImageFormat::PNG)
        .map_err(|e| format!("could not write the PNG: {e}"))?;
    std::fs::rename(&tmp, out).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not save the PNG: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/pdf")
            .join(name)
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kitab-cli-ops-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join(name)
    }

    /// GitHub #126: what led to a removed page stayed, kept that page in
    /// the file, and was read as page 1.
    #[test]
    fn nothing_leads_to_a_removed_page() {
        let page = |marker: &str, annots: &str| {
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Marker ({marker}) \
                 /Annots [{annots}] >>"
            )
        };
        let entry = |title: &str, to: u32, links: &str| {
            format!("<< /Title ({title}) /Parent 6 0 R /Dest [{to} 0 R /Fit] {links} >>")
        };
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R /OpenAction [4 0 R /Fit] \
             /Names << /Dests << /Names [(cedar) [3 0 R /Fit] (violet) [4 0 R /Fit]] >> >> >>"
                .to_string(),
            "<< /Type /Pages /Count 3 /Kids [3 0 R 4 0 R 5 0 R] >>".to_string(),
            page("CEDAR", "10 0 R 11 0 R"),
            page("VIOLET", ""),
            page("GARNET", ""),
            "<< /Type /Outlines /First 7 0 R /Last 9 0 R /Count 3 >>".to_string(),
            entry("Cedar", 3, "/Next 8 0 R"),
            entry("Violet", 4, "/Prev 7 0 R /Next 9 0 R"),
            entry("Garnet", 5, "/Prev 8 0 R"),
            "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest (violet) >>".to_string(),
            "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /A << /S /GoTo /D [5 0 R /Fit] >> >>"
                .to_string(),
        ];
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        let (src, out) = (temp("unlink-src.pdf"), temp("unlink-out.pdf"));
        std::fs::write(&src, crate::test_pdf::build(&refs)).expect("writes");
        arrange_pages(&src, None, &[2, 0], &out).expect("keeps");
        let bytes = String::from_utf8_lossy(&std::fs::read(&out).expect("reads")).into_owned();
        assert!(!bytes.contains("VIOLET"), "the removed page is gone");
        assert!(!bytes.contains("(violet)"), "and its name");
        let doc = mupdf::pdf::PdfDocument::open(out.to_str().expect("utf-8")).expect("opens");
        let outline: Vec<(String, Option<u32>)> = doc
            .outlines()
            .expect("outline")
            .into_iter()
            .map(|o| (o.title, o.dest.map(|d| d.loc.page_number)))
            .collect();
        assert_eq!(
            outline,
            [("Cedar".into(), Some(1)), ("Garnet".into(), Some(0))]
        );
        let links = doc
            .find_page(1)
            .expect("Cedar")
            .get_dict("Annots")
            .expect("annots")
            .expect("annots")
            .len()
            .expect("len");
        assert_eq!(links, 1, "the link to Garnet stays");
    }

    #[test]
    fn pages_from_another_pdf_go_in_where_asked() {
        let src = fixture("01-text-outline.pdf");
        let from = fixture("10-scanned-and-images.pdf");
        let out = temp("inserted.pdf");
        let (added, total) =
            insert_pages(&src, None, &from, None, Some(&[1]), 0, &out).expect("inserts");
        assert_eq!((added, total), (1, 41));
        let (added, total) =
            insert_pages(&src, None, &from, None, None, 40, &out).expect("appends");
        assert_eq!(total, 40 + added);
        assert!(insert_pages(&src, None, &from, None, None, 42, &out).is_err());
        assert!(insert_pages(&src, None, &from, None, None, 0, &src).is_err());
        let _ = std::fs::remove_file(out);
    }
    /// The first needle on each page of `path`, page by page.
    fn needles(path: &Path) -> Vec<String> {
        let doc = mupdf::pdf::PdfDocument::open(path.to_str().expect("utf-8")).expect("opens");
        let n = doc.page_count().expect("count");
        (0..n)
            .map(|i| {
                let text = doc
                    .load_page(i)
                    .expect("page")
                    .to_text_page(mupdf::TextPageFlags::empty())
                    .expect("text")
                    .to_text()
                    .expect("text");
                let at = text.find("kitab-needle-").expect("needle");
                text[at..at + 15].to_string()
            })
            .collect()
    }

    /// The saved file's form fields, by name with how many boxes each has
    /// left, and whether `text` is anywhere in its objects.
    fn form_of(path: &Path, text: &str) -> (Vec<(String, usize)>, bool) {
        let doc = mupdf::pdf::PdfDocument::open(path.to_str().expect("utf-8")).expect("opens");
        let fields = doc
            .trailer()
            .expect("trailer")
            .get_dict("Root")
            .expect("root")
            .expect("root")
            .get_dict("AcroForm")
            .expect("form")
            .expect("form")
            .get_dict("Fields")
            .expect("fields")
            .expect("fields");
        let names = (0..fields.len().expect("len"))
            .map(|i| {
                let f = fields.get_array(i as i32).expect("field").expect("field");
                let kids = f.get_dict("Kids").expect("kids");
                (
                    f.get_dict("T")
                        .expect("T")
                        .map(|t| t.as_string().expect("name"))
                        .unwrap_or_default(),
                    kids.map_or(0, |k| k.len().expect("len")),
                )
            })
            .collect();
        let found = (1..doc.xref_len().expect("xref")).any(|n| {
            doc.xref_object(n as i32).ok().flatten().is_some_and(|o| {
                format!("{:?}", o.resolve().ok().flatten().map(|o| o.to_string())).contains(text)
            })
        });
        (names, found)
    }

    #[test]
    fn a_removed_pages_fields_leave_the_file() {
        let src = fixture("11-form-two-pages.pdf");
        let out = temp("fields.pdf");
        let all = |n: usize| {
            [("address", n), ("notes", 0), ("locked", 0)].map(|(a, b)| (a.to_string(), b))
        };
        assert_eq!(form_of(&src, "Fixed"), (all(2).to_vec(), true));
        // The second page holds only a box of "address".
        arrange_pages(&src, None, &[0], &out).expect("keeps page 1");
        assert_eq!(form_of(&out, "Fixed"), (all(1).to_vec(), true));
        // The first holds the rest: they go, values and all, and "address"
        // stays for its box on page 2.
        crate::pages::delete_pages(&src, None, &[0], &out).expect("deletes page 1");
        assert_eq!(
            form_of(&out, "Fixed"),
            (vec![("address".to_string(), 1)], false)
        );
        let _ = std::fs::remove_file(out);
    }

    /// Two sections, each passing its pages a size, a turn and resources.
    #[test]
    fn a_page_moved_between_sections_looks_the_same() {
        use crate::test_pdf::{build, stream};
        let ink = stream("", "/R gs 0 0 40 20 re f");
        let pdf = build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Pages /Parent 2 0 R /Kids [5 0 R] /Count 1 /MediaBox [0 0 200 100] \
             /Rotate 90 /Resources << /ExtGState << /R << /ca 1 >> >> >> >>",
            "<< /Type /Pages /Parent 2 0 R /Kids [6 0 R] /Count 1 /MediaBox [0 0 300 400] \
             /CropBox [0 0 150 160] /Resources << /ExtGState << /R << /ca 0.5 >> >> >> >>",
            "<< /Type /Page /Parent 3 0 R /Contents 7 0 R >>",
            "<< /Type /Page /Parent 4 0 R /Contents 7 0 R >>",
            &ink,
        ]);
        let src = temp("sections.pdf");
        std::fs::write(&src, pdf).expect("writes");
        let looks = |path: &Path| -> Vec<(i32, i32, Vec<u8>)> {
            let doc = mupdf::pdf::PdfDocument::open(path.to_str().expect("utf-8")).expect("opens");
            (0..doc.page_count().expect("count"))
                .map(|i| {
                    let pix = doc
                        .load_page(i)
                        .expect("page")
                        .to_pixmap(
                            &mupdf::Matrix::IDENTITY,
                            &mupdf::Colorspace::device_rgb(),
                            false,
                            true,
                        )
                        .expect("draws");
                    (
                        pix.width() as i32,
                        pix.height() as i32,
                        pix.samples().to_vec(),
                    )
                })
                .collect()
        };
        let before = looks(&src);
        let out = temp("sections-moved.pdf");
        for order in [[1, 0], [0, 1]] {
            arrange_pages(&src, None, &order, &out).expect("arranges");
            let after = looks(&out);
            for (at, &from) in order.iter().enumerate() {
                assert_eq!(after[at], before[from as usize], "page {from} at {at}");
            }
        }
        let _ = std::fs::remove_file(out);
    }

    /// GitHub #193: a drawing set's moved sheet keeps "D-103", and so does
    /// every other page, in the saved file.
    #[test]
    fn moved_and_kept_pages_keep_their_labels() {
        let src = temp("labels.pdf");
        let doc = open_pdf(&fixture("01-text-outline.pdf"), None).expect("opens");
        let total = doc.page_count().expect("count") as u32;
        let tree = "<</Nums[0<</S/r>>2<</S/D/P(D-)/St 101>>6<</S/D/P<FEFF00C9007400610067006500200416>>>]>>";
        doc.catalog()
            .expect("root")
            .dict_put("PageLabels", doc.new_object_from_str(tree).expect("tree"))
            .expect("put");
        save_pdf(&doc, &src).expect("saves");
        let labels = |p: &Path| {
            let d = open_pdf(p, None).expect("opens");
            let n = d.page_count().expect("count") as u32;
            crate::page_labels::page_labels(&d, n).expect("labels")
        };
        let before = labels(&src);
        assert_eq!(before[4], "D-103");
        assert_eq!(before[6], "Étage Ж1");
        let out = temp("labels-out.pdf");
        let check = |order: &[u32]| {
            let want: Vec<_> = order.iter().map(|p| before[*p as usize].clone()).collect();
            assert_eq!(labels(&out), want);
        };
        arrange_pages(&src, None, &[4, 0, 6, 1], &out).expect("arranges");
        check(&[4, 0, 6, 1]);
        crate::pages::move_pages(&src, None, &[4], 0, &out).expect("moves");
        check(&crate::pages::moved_order(total, &[4], 0));
        crate::pages::delete_pages(&src, None, &[1, 3], &out).expect("deletes");
        let left: Vec<u32> = (0..total).filter(|p| ![1, 3].contains(p)).collect();
        check(&left);
        crate::pages::arrange(&src, None, &[(5, 90), (2, 0)], &out).expect("arranges");
        check(&[5, 2]);
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn pages_come_out_in_the_order_asked() {
        let src = fixture("01-text-outline.pdf");
        let out = temp("arranged.pdf");
        assert_eq!(
            arrange_pages(&src, None, &[16, 0, 2], &out).expect("arranges"),
            3
        );
        assert_eq!(
            needles(&out),
            ["kitab-needle-17", "kitab-needle-01", "kitab-needle-03"]
        );
        assert!(arrange_pages(&src, None, &[1, 1], &out).is_err());
        assert!(arrange_pages(&src, None, &[40], &out).is_err());
        assert!(arrange_pages(&src, None, &[0], &src).is_err());
        let _ = std::fs::remove_file(out);
    }
}
