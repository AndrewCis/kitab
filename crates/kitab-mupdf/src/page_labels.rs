// SPDX-License-Identifier: AGPL-3.0-or-later

//! A PDF's own page labels (the catalog's `/PageLabels` number tree, PDF
//! 32000-1 §12.4.2): "i", "ii", "1", "A-1"… Read through MuPDF's checked
//! object calls, so a broken tree gives no labels rather than an error.

use mupdf::pdf::{PdfDocument, PdfObject};

/// How deep a number tree may go, and how many ranges it may have.
const MAX_DEPTH: usize = 32;
const MAX_RANGES: usize = 100_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Range {
    /// The first page (0-based) the range applies to.
    pub start: u32,
    /// `D`, `R`, `r`, `A`, `a`, or none (the prefix alone).
    pub style: Option<u8>,
    pub prefix: String,
    /// The number of the range's first page (`/St`, 1 by default).
    pub first: u32,
}

/// Every page's label, or `None` when the file has none, or when they are
/// only the page numbers ("1", "2"…), which say nothing new.
pub(crate) fn page_labels(pdf: &PdfDocument, count: u32) -> Option<Vec<String>> {
    labels(ranges(pdf), count)
}

/// The label ranges in the file; empty when it has none.
pub(crate) fn ranges(pdf: &PdfDocument) -> Vec<Range> {
    let mut ranges = Vec::new();
    if let Ok(root) = pdf.catalog()
        && let Ok(Some(labels)) = root.get_dict("PageLabels")
    {
        collect(&labels, 0, &mut ranges);
    }
    ranges
}

/// After the pages were put in `order` (each one's place before, 0-based,
/// among `total`):
/// write the labels again from the `ranges` read beforehand, so every page
/// keeps its own (GitHub #193). MuPDF shifts the ranges page by page, which
/// gave a moved sheet "1" or its new neighbours' numbering. A file without
/// labels gets none, and one whose labels were only the page numbers keeps
/// counting from 1.
pub(crate) fn rewrite(
    pdf: &mut PdfDocument,
    ranges: Vec<Range>,
    order: &[u32],
    total: u32,
) -> Result<(), mupdf::Error> {
    if ranges.is_empty() {
        return Ok(());
    }
    let ranges = if labels(ranges.clone(), total).is_none() {
        vec![plain(0)]
    } else {
        reordered(ranges, order)
    };
    let mut nums = pdf.new_array()?;
    for r in &ranges {
        let mut dict = pdf.new_dict()?;
        if let Some(style) = r.style {
            dict.dict_put("S", pdf.new_name(&(style as char).to_string())?)?;
        }
        if !r.prefix.is_empty() {
            dict.dict_put("P", text(pdf, &r.prefix)?)?;
        }
        if r.first != 1 {
            dict.dict_put("St", pdf.new_int(r.first.min(i32::MAX as u32) as i32)?)?;
        }
        nums.array_push(pdf.new_int(r.start as i32)?)?;
        nums.array_push(dict)?;
    }
    let mut tree = pdf.new_dict()?;
    tree.dict_put("Nums", nums)?;
    pdf.catalog()?.dict_put("PageLabels", tree)
}

/// A text string: MuPDF writes the bytes as given, so anything but ASCII
/// goes as UTF-16, which every reader knows by its mark.
pub(crate) fn text(pdf: &PdfDocument, s: &str) -> Result<PdfObject, mupdf::Error> {
    if s.is_ascii() && !s.contains('\0') {
        return pdf.new_string(s);
    }
    let hex: String = s.encode_utf16().map(|u| format!("{u:04X}")).collect();
    pdf.new_object_from_str(&format!("<FEFF{hex}>"))
}

/// Page numbers, from the page at `start` on.
fn plain(start: u32) -> Range {
    Range {
        start,
        style: Some(b'D'),
        prefix: String::new(),
        first: start + 1,
    }
}

/// The ranges that give each page of `order` the label it had before.
fn reordered(mut ranges: Vec<Range>, order: &[u32]) -> Vec<Range> {
    ranges.sort_by_key(|r| r.start);
    ranges.dedup_by_key(|r| r.start);
    // Pages before the first range show their numbers (see `labels`).
    if ranges.first().is_none_or(|r| r.start > 0) {
        ranges.insert(0, plain(0));
    }
    let mut out: Vec<Range> = Vec::new();
    for (at, &page) in order.iter().enumerate() {
        let at = at as u32;
        let r = &ranges[ranges.partition_point(|r| r.start <= page) - 1];
        let first = r.first.saturating_add(page - r.start);
        // Without a number, every page of a range reads the same.
        let goes_on = out.last().is_some_and(|o| {
            o.style == r.style
                && o.prefix == r.prefix
                && (r.style.is_none() || o.first.saturating_add(at - o.start) == first)
        });
        if !goes_on {
            out.push(Range {
                start: at,
                style: r.style,
                prefix: r.prefix.clone(),
                first: if r.style.is_some() { first } else { 1 },
            });
        }
    }
    out
}

fn collect(node: &PdfObject, depth: usize, out: &mut Vec<Range>) {
    if depth > MAX_DEPTH || out.len() >= MAX_RANGES {
        return;
    }
    if let Ok(Some(nums)) = node.get_dict("Nums") {
        let n = nums.len().unwrap_or(0);
        let mut i = 0;
        while i + 1 < n && out.len() < MAX_RANGES {
            let start = nums.get_array(i as i32).ok().flatten();
            let dict = nums.get_array(i as i32 + 1).ok().flatten();
            if let (Some(start), Some(dict)) = (start, dict)
                && let Ok(start) = start.as_int()
                && let Ok(start) = u32::try_from(start)
            {
                out.push(range(start, &dict));
            }
            i += 2;
        }
    }
    if let Ok(Some(kids)) = node.get_dict("Kids") {
        for k in 0..kids.len().unwrap_or(0) {
            if let Ok(Some(kid)) = kids.get_array(k as i32) {
                collect(&kid, depth + 1, out);
            }
        }
    }
}

fn range(start: u32, dict: &PdfObject) -> Range {
    let style = dict
        .get_dict("S")
        .ok()
        .flatten()
        .and_then(|s| s.as_name().ok())
        .and_then(|n| match n.as_slice() {
            [c @ (b'D' | b'R' | b'r' | b'A' | b'a')] => Some(*c),
            _ => None,
        });
    let prefix = dict
        .get_dict("P")
        .ok()
        .flatten()
        // MuPDF knows all three text encodings, PDFDocEncoding included.
        .and_then(|p| p.as_string().ok())
        .unwrap_or_default();
    let first = dict
        .get_dict("St")
        .ok()
        .flatten()
        .and_then(|s| s.as_int().ok())
        .and_then(|s| u32::try_from(s).ok())
        .filter(|s| *s >= 1)
        .unwrap_or(1);
    Range {
        start,
        style,
        prefix,
        first,
    }
}

/// The labels for `count` pages from the ranges (in any order).
pub(crate) fn labels(mut ranges: Vec<Range>, count: u32) -> Option<Vec<String>> {
    ranges.sort_by_key(|r| r.start);
    ranges.dedup_by_key(|r| r.start);
    if ranges.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(count as usize);
    let mut ix = 0;
    for page in 0..count {
        while ix + 1 < ranges.len() && ranges[ix + 1].start <= page {
            ix += 1;
        }
        let r = &ranges[ix];
        if r.start > page {
            // Pages before the first range (a malformed tree): their numbers.
            out.push((page + 1).to_string());
            continue;
        }
        let n = r.first.saturating_add(page - r.start);
        let number = match r.style {
            Some(b'D') => n.to_string(),
            Some(b'R') => roman(n).to_uppercase(),
            Some(b'r') => roman(n),
            Some(b'A') => letters(n).to_uppercase(),
            Some(b'a') => letters(n),
            _ => String::new(),
        };
        out.push(format!("{}{number}", r.prefix));
    }
    let plain = out
        .iter()
        .enumerate()
        .all(|(i, l)| *l == (i + 1).to_string());
    (!plain).then_some(out)
}

/// 1 → "i", 4 → "iv", 1994 → "mcmxciv". Past 4999, the number itself.
fn roman(mut n: u32) -> String {
    if n == 0 || n >= 5000 {
        return n.to_string();
    }
    const TABLE: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut s = String::new();
    for (v, r) in TABLE {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// The spec's letters: a…z, then aa…zz, then aaa…
fn letters(n: u32) -> String {
    if n == 0 {
        return String::new();
    }
    let letter = (b'a' + ((n - 1) % 26) as u8) as char;
    let times = ((n - 1) / 26 + 1).min(64) as usize;
    std::iter::repeat_n(letter, times).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(start: u32, style: Option<u8>, prefix: &str, first: u32) -> Range {
        Range {
            start,
            style,
            prefix: prefix.into(),
            first,
        }
    }

    #[test]
    fn front_matter_then_numbers_then_appendix() {
        let ranges = vec![
            r(0, Some(b'r'), "", 1),
            r(3, Some(b'D'), "", 1),
            r(6, Some(b'A'), "App. ", 1),
        ];
        let l = labels(ranges, 8).unwrap();
        assert_eq!(l, ["i", "ii", "iii", "1", "2", "3", "App. A", "App. B"]);
    }

    #[test]
    fn pages_put_in_another_order_keep_their_labels() {
        let ranges = vec![
            r(0, Some(b'r'), "", 1),
            r(3, Some(b'D'), "D-", 101),
            r(7, None, "Cover", 1),
        ];
        let before = labels(ranges.clone(), 9).unwrap();
        for order in [
            vec![5, 0, 1, 2, 3, 4, 6, 7, 8],
            vec![8, 7, 6, 5, 4, 3, 2, 1, 0],
            vec![1, 2, 4, 8],
            vec![6],
        ] {
            let after = labels(reordered(ranges.clone(), &order), order.len() as u32).unwrap();
            let want: Vec<_> = order.iter().map(|p| before[*p as usize].clone()).collect();
            assert_eq!(after, want, "{order:?}");
        }
        // Pages that follow on share a range.
        assert_eq!(reordered(ranges.clone(), &[3, 4, 5, 6]).len(), 1);
        // Pages before the first range keep the number they show.
        let late = vec![r(2, Some(b'A'), "", 1)];
        assert_eq!(
            labels(reordered(late, &[2, 1, 0]), 3).unwrap(),
            ["A", "2", "1"]
        );
    }

    #[test]
    fn plain_numbers_are_no_labels() {
        assert_eq!(labels(vec![r(0, Some(b'D'), "", 1)], 5), None);
        assert_eq!(labels(vec![], 5), None);
    }

    #[test]
    fn styles_and_starts() {
        assert_eq!(roman(1994), "mcmxciv");
        assert_eq!(letters(1), "a");
        assert_eq!(letters(27), "aa");
        assert_eq!(letters(53), "aaa");
        let l = labels(vec![r(0, None, "Cover", 1), r(1, Some(b'D'), "", 10)], 3).unwrap();
        assert_eq!(l, ["Cover", "10", "11"]);
    }

    #[test]
    fn prefixes_in_every_text_encoding() {
        let pdf = mupdf::pdf::PdfDocument::new();
        let prefix = |hex: &str| {
            let dict = pdf
                .new_object_from_str(&format!("<< /P <{hex}> >>"))
                .unwrap();
            range(0, &dict).prefix
        };
        // PDFDocEncoding: 0x84 is an em dash, not Latin-1's control code.
        assert_eq!(prefix("418442"), "A\u{2014}B");
        assert_eq!(prefix("FEFF0041002D"), "A-");
        assert_eq!(prefix("EFBBBFE28094"), "\u{2014}");
    }
}
