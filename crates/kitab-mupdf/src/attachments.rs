// SPDX-License-Identifier: AGPL-3.0-or-later

//! Files kept inside a PDF (GitHub #223): the document's own list
//! (`/Names /EmbeddedFiles`) and those pinned to a page (FileAttachment
//! annotations). Listing never reads a file's contents, and nothing here
//! opens or runs one. The names come from the PDF, so they're made safe
//! before they reach a file system.

use crate::tools::open_pdf;
use mupdf::pdf::{PdfDocument, PdfObject};
use std::collections::HashSet;
use std::path::Path;

/// The most attachments listed from one PDF.
const MAX_ATTACHMENTS: usize = 5_000;
/// How deep the name tree is followed, and how many of its nodes.
const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 50_000;
/// The longest file name offered, in bytes, extension included.
const MAX_NAME: usize = 150;

/// A file inside a PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// A plain file name, safe on every system: no folders, no control or
    /// direction-changing characters.
    pub name: String,
    /// What the PDF says about it, if anything.
    pub description: Option<String>,
    /// Its size in bytes as the PDF states it.
    pub size: Option<u64>,
    /// The page it's pinned to (0-based); `None` for the document's own.
    pub page: Option<u32>,
    /// The object holding its contents, for [`save`].
    object: i32,
}

/// The files inside the PDF at `path`, the document's own first, then those
/// on its pages. One that is in both places is listed once.
pub fn list(path: &Path, password: Option<&str>) -> Result<Vec<Attachment>, String> {
    let doc = open_pdf(path, password)?;
    Ok(find(&doc).into_iter().map(|(a, _)| a).collect())
}

/// Write one of [`list`]'s files to `out`. `out` is replaced only once the
/// whole file is written.
pub fn save(
    path: &Path,
    password: Option<&str>,
    file: &Attachment,
    out: &Path,
) -> Result<(), String> {
    if crate::tools::same_file(path, out) {
        return Err("choose a different file name than the PDF's".into());
    }
    let doc = open_pdf(path, password)?;
    // Found again rather than trusted: the PDF may have changed on disk.
    let (_, stream) = find(&doc)
        .into_iter()
        .find(|(a, _)| a == file)
        .ok_or("the PDF no longer has this attachment")?;
    let bytes = stream
        .read_stream()
        .map_err(|e| format!("could not read the attachment: {e}"))?;
    let mut tmp = out.as_os_str().to_owned();
    tmp.push(".kitab-tmp");
    let written = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, out));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not save the attachment: {e}")
    })
}

fn get(dict: &PdfObject, key: &str) -> Option<PdfObject> {
    dict.get_dict(key)
        .ok()
        .flatten()
        .filter(|v| !v.is_null().unwrap_or(true))
}

fn text(dict: &PdfObject, key: &str) -> Option<String> {
    let s = get(dict, key).filter(|v| v.is_string().unwrap_or(false))?;
    let s = s.as_string().ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn items(array: &PdfObject) -> Vec<PdfObject> {
    if !array.is_array().unwrap_or(false) {
        return Vec::new();
    }
    let len = array.len().unwrap_or(0).min(i32::MAX as usize);
    (0..len as i32)
        .filter_map(|i| array.get_array(i).ok().flatten())
        .collect()
}

fn find(doc: &PdfDocument) -> Vec<(Attachment, PdfObject)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |spec: &PdfObject, page: Option<u32>, note: Option<String>| {
        if out.len() < MAX_ATTACHMENTS
            && let Some((mut a, stream)) = describe(spec, page)
            && seen.insert(a.object)
        {
            a.description = a.description.or(note);
            out.push((a, stream));
        }
    };
    let tree = doc
        .catalog()
        .ok()
        .and_then(|c| get(&c, "Names"))
        .and_then(|n| get(&n, "EmbeddedFiles"));
    if let Some(tree) = tree {
        // The name tree in its own order. Bounded, so one that points back
        // at itself ends.
        let mut nodes = vec![(tree, 0)];
        let mut visited = 0;
        while let Some((node, depth)) = nodes.pop() {
            visited += 1;
            if visited > MAX_NODES {
                break;
            }
            if let Some(names) = get(&node, "Names") {
                for spec in items(&names).iter().skip(1).step_by(2) {
                    add(spec, None, None);
                }
            }
            if depth < MAX_DEPTH
                && let Some(kids) = get(&node, "Kids")
            {
                nodes.extend(items(&kids).into_iter().rev().map(|k| (k, depth + 1)));
            }
        }
    }
    for page in 0..doc.page_count().unwrap_or(0) {
        let Some(annots) = doc.find_page(page).ok().and_then(|p| get(&p, "Annots")) else {
            continue;
        };
        for annot in items(&annots) {
            let pinned = get(&annot, "Subtype")
                .and_then(|s| s.as_name().ok())
                .is_some_and(|s| s == b"FileAttachment");
            if pinned && let Some(spec) = get(&annot, "FS") {
                add(&spec, Some(page as u32), text(&annot, "Contents"));
            }
        }
    }
    out
}

/// A file specification that has its file in the PDF; one that only names a
/// file elsewhere is no attachment.
fn describe(spec: &PdfObject, page: Option<u32>) -> Option<(Attachment, PdfObject)> {
    let files = get(spec, "EF")?;
    let keys = ["UF", "F", "Unix", "DOS", "Mac"];
    let stream = keys
        .iter()
        .filter_map(|k| get(&files, k))
        .find(|s| s.is_stream().unwrap_or(false))?;
    let object = stream.as_indirect().ok()?;
    let size = get(&stream, "Params")
        .and_then(|p| get(&p, "Size"))
        .and_then(|s| s.as_int().ok())
        .and_then(|s| u64::try_from(s).ok());
    let name = keys.iter().find_map(|k| text(spec, k)).unwrap_or_default();
    let a = Attachment {
        name: file_name(&name),
        description: text(spec, "Desc"),
        size,
        page,
        object,
    };
    Some((a, stream))
}

/// `name` as a plain file name that Windows, macOS and Linux all take.
fn file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = last
        .chars()
        .filter(|c| {
            // Marks that turn text around can make "exe.pdf" out of a program.
            !c.is_control()
                && !matches!(*c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}' | '\u{61c}' | '\u{feff}')
        })
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let mut clean = clean.trim().trim_end_matches(['.', ' ']).to_string();
    if clean.len() > MAX_NAME {
        // Shortened from the middle, so it keeps saying what kind it is.
        let ext = match clean.rfind('.') {
            Some(i) if i > 0 && clean.len() - i <= 16 => clean.split_off(i),
            _ => String::new(),
        };
        let mut end = clean.len().min(MAX_NAME - ext.len());
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
        clean.push_str(&ext);
    }
    // Names Windows keeps for devices, whatever the extension.
    let stem = clean.split('.').next().unwrap_or("").trim_end();
    let upper = stem.to_ascii_uppercase();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.ends_with(|c: char| c.is_ascii_digit()));
    if clean.is_empty() {
        "attachment".into()
    } else if device {
        format!("_{clean}")
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kitab-attach-{}-{name}", std::process::id()))
    }

    /// Two pages; "data.csv" and "notes – final.txt" on the document, a
    /// photo pinned to page 2 (twice), the CSV pinned to page 1 too, and a
    /// link to a file that isn't inside. MuPDF rebuilds the missing xref.
    fn sample(name: &str, kids: &str) -> PathBuf {
        let path = temp(name);
        let pdf = format!(
            "%PDF-1.7\n\
1 0 obj\n<</Type/Catalog/Pages 2 0 R/Names<</EmbeddedFiles 5 0 R>>>>\nendobj\n\
2 0 obj\n<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>\nendobj\n\
3 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[14 0 R]>>\nendobj\n\
4 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[15 0 R 15 0 R]>>\nendobj\n\
5 0 obj\n<</Kids[6 0 R 7 0 R{kids}]>>\nendobj\n\
6 0 obj\n<</Names[(a) 8 0 R (gone) 16 0 R]>>\nendobj\n\
7 0 obj\n<</Names[(b) 10 0 R]>>\nendobj\n\
8 0 obj\n<</Type/Filespec/F(..\\\\..\\\\data.csv)/Desc(The figures)/EF<</F 9 0 R>>>>\nendobj\n\
9 0 obj\n<</Type/EmbeddedFile/Params<</Size 8>>/Length 8>>\nstream\na,b\n1,2\n\nendstream\nendobj\n\
10 0 obj\n<</F(old.txt)/UF<FEFF006E006F00740065007300202013002000660069006E0061006C002E007400780074>/EF<</F 11 0 R>>>>\nendobj\n\
11 0 obj\n<</Length 5>>\nstream\nhello\nendstream\nendobj\n\
12 0 obj\n<</F(photo.jpg)/EF<</F 13 0 R>>>>\nendobj\n\
13 0 obj\n<</Length 3>>\nstream\njpg\nendstream\nendobj\n\
14 0 obj\n<</Type/Annot/Subtype/FileAttachment/Rect[0 0 9 9]/FS 8 0 R>>\nendobj\n\
15 0 obj\n<</Type/Annot/Subtype/FileAttachment/Rect[0 0 9 9]/FS 12 0 R/Contents(On site)>>\nendobj\n\
16 0 obj\n<</Type/Filespec/F(elsewhere.txt)>>\nendobj\n\
trailer\n<</Root 1 0 R/Size 17>>\n%%EOF\n"
        );
        std::fs::write(&path, pdf).unwrap();
        path
    }

    #[test]
    fn attachments_are_listed_once_and_saved_whole() {
        let pdf = sample("list.pdf", "");
        let files = list(&pdf, None).unwrap();
        let got: Vec<_> = files
            .iter()
            .map(|a| (a.name.as_str(), a.description.as_deref(), a.size, a.page))
            .collect();
        assert_eq!(
            got,
            [
                ("data.csv", Some("The figures"), Some(8), None),
                ("notes \u{2013} final.txt", None, None, None),
                ("photo.jpg", Some("On site"), None, Some(1)),
            ]
        );
        let out = temp("out.csv");
        std::fs::write(&out, "older").unwrap();
        save(&pdf, None, &files[0], &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"a,b\n1,2\n");
        assert!(save(&pdf, None, &files[0], &pdf).is_err());
        assert!(pdf.metadata().unwrap().len() > 100);
        for p in [pdf, out] {
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn a_locked_pdf_keeps_its_attachments_behind_the_password() {
        let (pdf, locked, out) = (sample("p.pdf", ""), temp("locked.pdf"), temp("p.csv"));
        crate::tools::set_password(&pdf, None, Some("kitab"), &locked).unwrap();
        assert!(list(&locked, None).is_err());
        let files = list(&locked, Some("kitab")).unwrap();
        assert_eq!(files.len(), 3);
        save(&locked, Some("kitab"), &files[0], &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"a,b\n1,2\n");
        for p in [pdf, locked, out] {
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn a_list_that_points_at_itself_ends() {
        let pdf = sample("loop.pdf", " 5 0 R 5 0 R");
        assert_eq!(list(&pdf, None).unwrap().len(), 3);
        let _ = std::fs::remove_file(pdf);
    }

    #[test]
    fn names_from_the_pdf_are_made_safe() {
        for (given, safe) in [
            ("report.pdf", "report.pdf"),
            ("../../etc/passwd", "passwd"),
            ("C:\\Windows\\evil.exe", "evil.exe"),
            ("invoice\u{202e}fdp.exe", "invoicefdp.exe"),
            ("a:b?.txt", "a_b_.txt"),
            ("nul.txt", "_nul.txt"),
            ("COM1", "_COM1"),
            ("company.txt", "company.txt"),
            ("trailing. . ", "trailing"),
            ("..", "attachment"),
            ("folder/", "attachment"),
            ("\u{0}\n", "attachment"),
            ("تقرير.pdf", "تقرير.pdf"),
        ] {
            assert_eq!(file_name(given), safe, "{given:?}");
        }
        let long = file_name(&format!("{}.docx", "é".repeat(400)));
        assert!(long.len() <= MAX_NAME && long.ends_with("é.docx"));
    }
}
