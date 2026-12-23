// SPDX-License-Identifier: AGPL-3.0-or-later

// Tests may unwrap (AGENTS.md rule 9).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::parse;
use crate::model::*;
use std::path::PathBuf;

fn fixture(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/adoc")
        .join(name);
    std::fs::read_to_string(p).expect("fixture")
}

fn expected(name: &str) -> serde_json::Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/expected.json");
    let all: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(p).expect("expected.json")).expect("json");
    all["adoc"][name].clone()
}

fn all_text(doc: &MdDoc) -> String {
    doc.blocks
        .iter()
        .map(plain_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every block at any depth, in order.
fn walk(blocks: &[Block]) -> Vec<&Block> {
    let mut out = Vec::new();
    for b in blocks {
        out.push(b);
        match b {
            Block::Quote(v) | Block::Footnote { body: v, .. } | Block::Details { body: v, .. } => {
                out.extend(walk(v))
            }
            Block::List { items, .. } => {
                for i in items {
                    out.extend(walk(&i.blocks));
                }
            }
            _ => {}
        }
    }
    out
}

/// Every inline at any depth (table cells too).
fn inlines(doc: &MdDoc) -> Vec<Inline> {
    let mut out = Vec::new();
    for b in walk(&doc.blocks) {
        match b {
            Block::Heading { content, .. } | Block::Paragraph(content) => {
                out.extend(content.clone())
            }
            Block::Details { summary, .. } => out.extend(summary.clone()),
            Block::Table { head, rows, .. } => {
                for c in head.iter().chain(rows.iter().flatten()) {
                    out.extend(c.clone());
                }
            }
            _ => {}
        }
    }
    out
}

fn links(doc: &MdDoc) -> Vec<(String, String)> {
    inlines(doc)
        .into_iter()
        .filter_map(|i| match i {
            Inline::Text {
                text,
                link: Some(l),
                ..
            } => Some((text, l)),
            _ => None,
        })
        .collect()
}

fn styled(doc: &MdDoc, f: impl Fn(&SpanStyle) -> bool) -> Vec<String> {
    inlines(doc)
        .into_iter()
        .filter_map(|i| match i {
            Inline::Text { text, style, .. } if f(&style) => Some(text),
            _ => None,
        })
        .collect()
}

/// Heading counts and needles match expected.json (AGENTS.md rule 21).
#[test]
fn every_fixture_matches_expected() {
    for name in [
        "01-kitchen-sink.adoc",
        "02-attributes-conditionals.adoc",
        "03-hostile.adoc",
        "04-diagrams-math.adoc",
    ] {
        let doc = parse(&fixture(name));
        let want = expected(name);
        assert_eq!(
            doc.outline.len() as u64,
            want["headings"].as_u64().unwrap(),
            "{name}: headings {:?}",
            doc.outline.iter().map(|h| &h.text).collect::<Vec<_>>()
        );
        assert_eq!(
            doc.mermaid_count() as u64,
            want["mermaid_blocks"].as_u64().unwrap(),
            "{name}: mermaid blocks"
        );
        assert_eq!(doc.block_lines.len(), doc.blocks.len(), "{name}: lines");
        assert_eq!(doc.aligns.len(), doc.blocks.len(), "{name}: aligns");
        let text = all_text(&doc);
        for needle in want["needles"].as_array().unwrap() {
            let n = needle.as_str().unwrap();
            assert!(text.contains(n), "{name}: missing {n}");
        }
        for needle in want["absent"].as_array().unwrap() {
            let n = needle.as_str().unwrap();
            assert!(!text.contains(n), "{name}: should not show {n}");
        }
    }
}

#[test]
fn header_gives_title_author_and_byline() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    assert_eq!(doc.title.as_deref(), Some("AsciiDoc Kitchen Sink"));
    assert_eq!(doc.author.as_deref(), Some("Ada Lovelace, Charles Babbage"));
    assert!(matches!(&doc.blocks[0], Block::Heading { level: 1, .. }));
    let byline = plain_text(&doc.blocks[1]);
    assert_eq!(
        byline,
        "Ada Lovelace, Charles Babbage · Version 1.2, 2026-12-01: First fixture"
    );
    // Attribute entries and comments never show.
    let text = all_text(&doc);
    assert!(!text.contains(":toc:"));
    assert!(!text.contains("line comment"));
    assert!(text.contains("Welcome to Kitab"));
}

#[test]
fn sections_have_asciidoctor_ids_and_lines() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    let slugs: Vec<_> = doc.outline.iter().map(|h| h.slug.as_str()).collect();
    assert!(slugs.contains(&"_inline_formatting"), "{slugs:?}");
    assert!(slugs.contains(&"_a_subsection"));
    assert!(slugs.contains(&"tables-section"), "explicit [[id]]");
    assert!(!doc.outline.iter().any(|h| h.text == "A Discrete Heading"));
    let lists = doc.outline.iter().find(|h| h.text == "Lists").unwrap();
    assert_eq!(lists.level, 2);
    assert!(matches!(doc.blocks[lists.block], Block::Heading { .. }));
    // The editor's line for the heading is its source line.
    let src = fixture("01-kitchen-sink.adoc");
    let line = src.lines().position(|l| l == "== Lists").unwrap();
    assert_eq!(doc.block_lines[lists.block], line);
    assert_eq!(doc.anchor("#_lists"), Some(lists.block));
    assert_eq!(
        doc.anchor("tables-section"),
        doc.outline
            .iter()
            .find(|h| h.slug == "tables-section")
            .map(|h| h.block)
    );
}

#[test]
fn inline_styles() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    let bold = styled(&doc, |s| s.bold);
    assert!(bold.contains(&"Kitab".to_string()), "{bold:?}");
    assert!(bold.contains(&"un".to_string()), "unconstrained: {bold:?}");
    assert!(styled(&doc, |s| s.italic).contains(&"it".to_string()));
    assert!(styled(&doc, |s| s.code).contains(&"monospace".to_string()));
    assert!(styled(&doc, |s| s.sub).contains(&"2".to_string()));
    assert!(styled(&doc, |s| s.sup).contains(&"2".to_string()));
    assert!(styled(&doc, |s| s.strike).contains(&"Struck out".to_string()));
    let kbd = styled(&doc, |s| s.kbd);
    assert_eq!(kbd, ["Ctrl", "Shift", "N"]);
    let text = all_text(&doc);
    assert!(text.contains("*not bold*"), "passthrough keeps marks");
    assert!(text.contains("An escaped *asterisk* stays plain"));
    assert!(text.contains("© ™ — and … and it’s done"), "{text}");
    assert!(text.contains("File › Export › PDF"));
    // " +" at a line end is a hard break.
    assert!(inlines(&doc).iter().any(|i| matches!(i, Inline::Break)));
}

#[test]
fn links_and_cross_references() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    let l = links(&doc);
    let has = |text: &str, target: &str| l.iter().any(|(t, g)| t == text && g == target);
    assert!(
        has(
            "https://kitab.example.invalid/docs",
            "https://kitab.example.invalid/docs"
        ),
        "{l:?}"
    );
    assert!(
        has("the docs", "https://kitab.example.invalid/docs"),
        "{l:?}"
    );
    assert!(has("another file", "other.adoc"));
    assert!(has("write to us", "mailto:hello@example.invalid"));
    assert!(has(
        "https://kitab.example.invalid/angle",
        "https://kitab.example.invalid/angle"
    ));
    // <<id>> takes the section's title; <<id,text>> its own.
    assert!(has("Lists", "#_lists"), "{l:?}");
    assert!(has("the tables", "#tables-section"));
    assert!(has("admonitions", "#_admonitions"));
    assert!(
        has("chapter.adoc", "chapter.adoc"),
        "include shows as a link"
    );
}

#[test]
fn footnotes_number_and_reuse() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    let refs: Vec<_> = inlines(&doc)
        .into_iter()
        .filter_map(|i| match i {
            Inline::FootnoteRef { label, number } => Some((label, number)),
            _ => None,
        })
        .collect();
    assert_eq!(
        refs,
        [("1".into(), 1), ("shared".into(), 2), ("shared".into(), 2)]
    );
    let notes: Vec<_> = doc
        .blocks
        .iter()
        .filter(|b| matches!(b, Block::Footnote { .. }))
        .collect();
    assert_eq!(notes.len(), 2);
    assert_eq!(plain_text(notes[1]), "A named note.");
    // A titled block starts on its title line, for the editor.
    let src = fixture("01-kitchen-sink.adoc");
    let at = doc
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table { .. }))
        .unwrap();
    assert_eq!(
        doc.block_lines[at],
        src.lines().position(|l| l == ".Fruit").unwrap()
    );
    // Footnotes go last, where md_follow finds them by label.
    assert!(matches!(doc.blocks.last(), Some(Block::Footnote { .. })));
}

#[test]
fn lists_nest_and_continue() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    let lists: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::List { start, items } => Some((start, items)),
            _ => None,
        })
        .collect();
    // Bullets: three items, the second holding a nested list holding another.
    let (start, bullets) = lists[0];
    assert_eq!(*start, None);
    assert_eq!(bullets.len(), 3);
    let nested = bullets[1]
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::List { items, .. } => Some(items),
            _ => None,
        })
        .expect("nested");
    assert!(matches!(nested[0].blocks.last(), Some(Block::List { .. })));
    // Numbered with a sub-step.
    let (start, steps) = lists[1];
    assert_eq!(*start, Some(1));
    assert_eq!(steps.len(), 3);
    // Checklist.
    let (_, tasks) = lists[2];
    let states: Vec<_> = tasks.iter().map(|i| i.task).collect();
    assert_eq!(states, [Some(true), Some(false), Some(true)]);
    // Explicit numbers keep their start.
    assert_eq!(*lists[3].0, Some(3));
    // Description list: bold term, then the definition (same line or next).
    let (_, terms) = lists[4];
    assert_eq!(terms.len(), 3);
    assert_eq!(plain_text(&terms[1].blocks[0]), "RAM");
    assert_eq!(
        plain_text(&terms[1].blocks[1]),
        "Memory that forgets when the power goes."
    );
    // `;;` after `::` is a deeper level, nested in the item before it.
    assert!(matches!(
        terms[2].blocks.last(),
        Some(Block::List { items, .. }) if plain_text(&items[0].blocks[0]) == "SSD"
    ));
    // `+` attaches a paragraph and a listing to the item.
    let (_, cont) = lists[5];
    assert_eq!(cont.len(), 2);
    assert!(matches!(cont[0].blocks[1], Block::Paragraph(_)));
    assert!(matches!(cont[0].blocks[2], Block::Code { .. }));
}

#[test]
fn admonitions_become_labelled_quotes() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    let quotes: Vec<String> = doc
        .blocks
        .iter()
        .filter(|b| matches!(b, Block::Quote(_)))
        .map(plain_text)
        .collect();
    assert!(
        quotes
            .iter()
            .any(|q| q.starts_with("Note: A note paragraph")),
        "{quotes:?}"
    );
    assert!(quotes.iter().any(|q| q.starts_with("Tip: Tips help.")));
    assert!(
        quotes
            .iter()
            .any(|q| q.starts_with("Warning: Mind the gap\nA warning block"))
    );
    assert!(
        quotes
            .iter()
            .any(|q| q.starts_with("Caution: Caution paragraph"))
    );
    assert!(quotes.iter().any(|q| q.contains("— Ada Lovelace, Notes")));
    assert!(
        quotes.iter().any(|q| q.starts_with("Line one\nLine two")),
        "verse keeps lines"
    );
}

#[test]
fn tables_psv_and_csv() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    let tables: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Table { aligns, head, rows } => Some((aligns, head, rows)),
            _ => None,
        })
        .collect();
    let (aligns, head, rows) = tables[0];
    assert_eq!(aligns, &[Align::Left, Align::Center, Align::Right]);
    let cell = |c: &Inlines| inline_text(c);
    assert_eq!(
        head.iter().map(cell).collect::<Vec<_>>(),
        ["Name", "Colour", "Count"]
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[1].iter().map(cell).collect::<Vec<_>>(),
        ["Banana", "Yellow", "12"]
    );
    let (_, head, rows) = tables[1];
    assert_eq!(
        head.iter().map(cell).collect::<Vec<_>>(),
        ["Language", "Year"]
    );
    assert_eq!(cell(&rows[1][0]), "Go, the language");
    // The table's title shows above it.
    let at = doc
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table { .. }))
        .unwrap();
    assert_eq!(plain_text(&doc.blocks[at - 1]), "Fruit");
}

#[test]
fn code_and_other_blocks() {
    let doc = parse(&fixture("01-kitchen-sink.adoc"));
    let all = walk(&doc.blocks);
    let code: Vec<(&str, &str)> = all
        .iter()
        .filter_map(|b| match b {
            Block::Code { lang, text, .. } => Some((lang.as_str(), text.as_str())),
            _ => None,
        })
        .collect();
    let rust = code.iter().find(|(l, _)| *l == "rust").expect("rust");
    assert!(rust.1.starts_with("fn main() {\n    println!"));
    assert!(code.contains(&("", "no language here")));
    assert!(code.contains(&("python", "print(\"fenced\")")));
    assert!(code.contains(&("", "literal block\n  keeps   spacing")));
    assert!(code.contains(&("", "An indented literal paragraph.")));
    // Rust code is coloured.
    assert!(all.iter().any(
        |b| matches!(b, Block::Code { lang, tokens, .. } if lang == "rust" && !tokens.is_empty())
    ));
    // Collapsible example, image with size and centring, rule, markdown quote.
    assert!(all.iter().any(
        |b| matches!(b, Block::Details { summary, .. } if inline_text(summary) == "Click to open")
    ));
    let img = doc.blocks.iter().position(
        |b| matches!(b, Block::Paragraph(i) if matches!(i.as_slice(), [Inline::Image { .. }])),
    );
    let img = img.expect("block image");
    match &doc.blocks[img] {
        Block::Paragraph(i) => match &i[0] {
            Inline::Image {
                src,
                alt,
                width,
                height,
            } => {
                assert_eq!(src, "../md/assets/sample.png");
                assert_eq!(alt, "A sample picture");
                assert_eq!((*width, *height), (Some(320.0), Some(180.0)));
            }
            _ => unreachable!(),
        },
        _ => unreachable!(),
    }
    assert_eq!(doc.aligns[img], Align::Center);
    assert!(doc.blocks.iter().any(|b| matches!(b, Block::Rule)));
    assert!(doc.blocks.iter().any(|b| matches!(b, Block::Quote(q) if plain_text(&q[0]) == "A Markdown-style quote on two lines.")));
    // The open block's paragraph stands on its own.
    assert!(
        doc.blocks
            .iter()
            .any(|b| plain_text(b) == "An open block’s paragraph.")
    );
}

#[test]
fn attributes_and_conditionals() {
    let doc = parse(&fixture("02-attributes-conditionals.adoc"));
    let text = all_text(&doc);
    assert!(text.contains("The second edition."), "{text}");
    assert!(text.contains("{missing-attr} stays"));
    assert!(text.contains("{edition} is escaped"));
    assert!(text.contains("a b, +, &, C++"));
    assert!(text.contains("Any of two: shown."));
    assert!(text.contains("Unset: {edition}."));
    // :sectnums: numbers sections; :idprefix: and :idseparator: shape ids.
    let titles: Vec<_> = doc.outline.iter().map(|h| h.text.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Attributes and Conditionals",
            "1. First Section",
            "1.1. Nested",
            "2. Second Section",
            "3. Second Section"
        ]
    );
    let slugs: Vec<_> = doc.outline.iter().map(|h| h.slug.as_str()).collect();
    assert_eq!(slugs[1], "first-section");
    assert_eq!(slugs[4], "second-section-2");
    let l = links(&doc);
    assert!(
        l.contains(&("First Section".into(), "#first-section".into())),
        "{l:?}"
    );
    assert!(l.contains(&("Second Section".into(), "#second-section-2".into())));
}

#[test]
fn hostile_input_is_inert() {
    let doc = parse(&fixture("03-hostile.adoc"));
    let text = all_text(&doc);
    for bad in [
        "alert(\"passthrough\")",
        "display: none",
        "evil.example",
        "alert(3)",
        "needle-in-comment",
    ] {
        assert!(!text.contains(bad), "{bad} leaked: {text}");
    }
    assert!(text.contains("Allowed bold"));
    assert!(text.contains("kept text"));
    // No link or image may use a scheme other than http(s), mailto or a path.
    for (_, target) in links(&doc) {
        let t = target.to_ascii_lowercase();
        assert!(
            !t.starts_with("javascript:") && !t.starts_with("data:") && !t.starts_with("file:"),
            "{target}"
        );
    }
    for i in inlines(&doc) {
        if let Inline::Image { src, .. } = i {
            let s = src.to_ascii_lowercase();
            assert!(s.starts_with("http") || !s.contains(':'), "{src}");
        }
    }
    // Code is text, shown as written.
    assert!(
        walk(&doc.blocks)
            .iter()
            .any(|b| matches!(b, Block::Code { text, .. } if text.contains("<script>")))
    );
    // The unclosed literal block runs to the end of the file.
    assert!(
        matches!(doc.blocks.last(), Some(Block::Code { text, .. }) if text.starts_with("An unclosed literal"))
    );
}

#[test]
fn diagrams_and_math() {
    let doc = parse(&fixture("04-diagrams-math.adoc"));
    assert_eq!(doc.mermaid_count(), 2);
    let maths: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Math(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        maths,
        [r"\int_0^1 x^2 \, dx = \frac{1}{3}", r"e^{i\pi} + 1 = 0"]
    );
    assert_eq!(styled(&doc, |s| s.math), ["a^2 + b^2 = c^2", r"\sqrt{2}"]);
    assert!(styled(&doc, |s| s.code).contains(&"sqrt(4) = 2".to_string()));
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, Block::Code { lang, .. } if lang == "asciimath"))
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, Block::Code { lang, .. } if lang == "plantuml"))
    );
}

#[test]
fn deep_nesting_stays_shallow() {
    // 2,000 nested example blocks, each delimiter one '=' longer.
    let mut src = String::new();
    for n in 4..2004 {
        src.push_str(&"=".repeat(n));
        src.push('\n');
    }
    src.push_str("deep\n");
    for n in (4..2004).rev() {
        src.push_str(&"=".repeat(n));
        src.push('\n');
    }
    let doc = parse(&src);
    fn depth(b: &Block) -> usize {
        match b {
            Block::Quote(v) => 1 + v.iter().map(depth).max().unwrap_or(0),
            _ => 0,
        }
    }
    let d = doc.blocks.iter().map(depth).max().unwrap_or(0);
    assert!(d <= super::MAX_DEPTH + 1, "depth {d}");
    // Deep lists through continuations stay bounded too.
    let mut list = String::new();
    for _ in 0..500 {
        list.push_str("* a\n+\n====\n");
    }
    let _ = parse(&list);
}

#[test]
fn large_document_parses_fast() {
    let mut src = String::from("= Large\n\n");
    for s in 1..=400 {
        src.push_str(&format!("== Section {s}\n\n"));
        for _ in 0..8 {
            src.push_str("Some *bold* and _italic_ text with a https://example.invalid/link[link] and `code`.\n");
        }
        src.push_str(&format!(
            "\n|===\n|a |b\n|c |d\n|===\n\nkitab-adoc-needle-{s:03}\n\n"
        ));
    }
    let started = std::time::Instant::now();
    let doc = parse(&src);
    assert_eq!(doc.outline.len(), 401);
    assert!(all_text(&doc).contains("kitab-adoc-needle-400"));
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    // A hostile line: thousands of unmatched marks.
    let line = "*_`#^~+ ".repeat(20_000);
    let started = std::time::Instant::now();
    let _ = parse(&line);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

#[test]
fn small_cases() {
    let p = |s: &str| parse(s);
    // No header: the first section is the title.
    let d = p("== Only Section\n\ntext");
    assert_eq!(d.title, None);
    assert_eq!(d.outline[0].level, 2);
    let d = p("# Markdown Title\n\nbody");
    assert_eq!(d.title.as_deref(), Some("Markdown Title"));
    // CRLF and a BOM.
    let d = p("\u{feff}= T\r\n\r\nPara\r\n");
    assert_eq!(all_text(&d), "T\nPara");
    // Constrained marks need word edges.
    let d = p("snake_case_name and 2 * 3 * 4 and C# and issue #12 and #13");
    assert_eq!(
        all_text(&d),
        "snake_case_name and 2 * 3 * 4 and C# and issue #12 and #13"
    );
    // Trailing punctuation leaves a bare URL.
    let d = p("See https://example.invalid/a_(b).");
    assert_eq!(links(&d)[0].1, "https://example.invalid/a_(b)");
    // An empty document.
    assert!(p("").blocks.is_empty());
    assert!(p("\n\n// only a comment\n").blocks.is_empty());
    // A table without a header row.
    let d = p("|===\n|a |b\n|c |d\n|===");
    match &d.blocks[0] {
        Block::Table { head, rows, .. } => {
            assert!(head.is_empty());
            assert_eq!(rows.len(), 2);
        }
        b => panic!("{b:?}"),
    }
    // Column spans fill the row; `|a|b|` keeps `a` as text.
    let d = p("[cols=3]\n|===\n2+|wide |c\n|a|b|z\n|===");
    match &d.blocks[0] {
        Block::Table { rows, .. } => {
            assert_eq!(
                rows[0].iter().map(|c| inline_text(c)).collect::<Vec<_>>(),
                ["wide", "", "c"]
            );
            assert_eq!(
                rows[1].iter().map(|c| inline_text(c)).collect::<Vec<_>>(),
                ["a", "b", "z"]
            );
        }
        b => panic!("{b:?}"),
    }
    // A delimited block in a paragraph's way ends it.
    let d = p("para\n----\ncode\n----");
    assert!(matches!(d.blocks[1], Block::Code { .. }));
    // Markdown fences, `[source]` with :source-language:.
    let d = p(":source-language: ruby\n\n[source]\n----\nputs 1\n----");
    assert!(matches!(&d.blocks[0], Block::Code { lang, .. } if lang == "ruby"));
}

#[test]
fn syntax_picks_the_parser_by_extension() {
    use crate::Syntax;
    use std::path::Path;
    assert_eq!(Syntax::from_path(Path::new("a.adoc")), Syntax::AsciiDoc);
    assert_eq!(Syntax::from_path(Path::new("B.ASCIIDOC")), Syntax::AsciiDoc);
    assert_eq!(Syntax::from_path(Path::new("c.md")), Syntax::Markdown);
    assert_eq!(Syntax::from_path(Path::new("key.asc")), Syntax::Markdown);
    let d = Syntax::AsciiDoc.parse("= T\n\n*b*");
    assert_eq!(d.title.as_deref(), Some("T"));
}

/// GitHub #141: a reference to a titled block goes to it, not only one to a
/// section; so does one to a block nested in another.
#[test]
fn references_reach_blocks_as_well_as_sections() {
    let doc = parse(
        "= Book\n\n<<example>>\n\n[[example]]\n.Example title\n----\nARRIVAL\n----\n\n\
         ====\n[#inner]\nNested.\n====\n",
    );
    let title = doc
        .blocks
        .iter()
        .rposition(|b| plain_text(b) == "Example title")
        .unwrap();
    assert_eq!(doc.anchor("#example"), Some(title));
    assert_eq!(doc.anchor("#inner"), Some(doc.blocks.len() - 1));
    assert_eq!(doc.anchor("#nowhere"), None);
}
