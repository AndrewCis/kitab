// SPDX-License-Identifier: AGPL-3.0-or-later

// Tests may unwrap (AGENTS.md rule 9).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use std::path::PathBuf;

fn fixture(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/md")
        .join(name);
    std::fs::read_to_string(p).expect("fixture")
}

fn expected(name: &str) -> serde_json::Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/expected.json");
    let all: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(p).expect("expected.json")).expect("json");
    all["md"][name].clone()
}

fn all_text(doc: &MdDoc) -> String {
    doc.blocks
        .iter()
        .map(plain_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Heading and Mermaid counts match expected.json for every fixture
/// (AGENTS.md rule 21).
#[test]
fn every_fixture_matches_expected_counts() {
    for name in [
        "01-gfm-kitchen-sink.md",
        "02-mermaid.md",
        "03-code-highlighting.md",
        "04-frontmatter.md",
        "05-frontmatter-invalid.md",
        "06-math.md",
        "07-unicode-rtl.md",
        "08-links-and-anchors.md",
        "09-hostile.md",
        "10-large.md",
    ] {
        let doc = parse(&fixture(name));
        let want = expected(name);
        assert_eq!(
            doc.outline.len() as u64,
            want["headings"].as_u64().unwrap(),
            "{name}: headings"
        );
        assert_eq!(
            doc.mermaid_count() as u64,
            want["mermaid_blocks"].as_u64().unwrap(),
            "{name}: mermaid blocks"
        );
    }
}

#[test]
fn kitchen_sink_has_every_block_kind() {
    let doc = parse(&fixture("01-gfm-kitchen-sink.md"));
    let has = |f: &dyn Fn(&Block) -> bool| doc.blocks.iter().any(f);
    assert!(has(&|b| matches!(b, Block::Table { .. })));
    assert!(has(
        &|b| matches!(b, Block::Code { lang, .. } if lang == "rust")
    ));
    assert!(has(&|b| matches!(b, Block::Rule)));
    assert!(has(&|b| matches!(b, Block::Details { .. })));
    assert!(has(&|b| matches!(b, Block::Footnote { .. })));
    assert!(has(&|b| matches!(b, Block::Quote(_))));
    let tasks = doc.blocks.iter().find_map(|b| match b {
        Block::List { items, .. } if items.iter().any(|i| i.task.is_some()) => Some(items),
        _ => None,
    });
    let tasks = tasks.expect("a task list");
    assert_eq!(tasks.iter().filter(|i| i.task == Some(true)).count(), 2);
    // Bare URLs become links.
    let text_links: Vec<_> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(i) => Some(i),
            _ => None,
        })
        .flatten()
        .filter_map(|i| match i {
            Inline::Text { link: Some(l), .. } => Some(l.clone()),
            _ => None,
        })
        .collect();
    assert!(
        text_links
            .iter()
            .any(|l| l == "https://kitab.example.invalid/docs")
    );
    // <kbd>, <sub> and <sup> survive as styles.
    let styles: Vec<SpanStyle> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(i) => Some(i),
            _ => None,
        })
        .flatten()
        .filter_map(|i| match i {
            Inline::Text { style, .. } => Some(*style),
            _ => None,
        })
        .collect();
    assert!(styles.iter().any(|s| s.kbd));
    assert!(styles.iter().any(|s| s.sub));
    assert!(styles.iter().any(|s| s.sup));
}

#[test]
fn frontmatter_valid_and_invalid() {
    let doc = parse(&fixture("04-frontmatter.md"));
    assert_eq!(doc.title.as_deref(), Some("Frontmatter sample"));
    assert_eq!(doc.author.as_deref(), Some("Kitab test suite"));
    match &doc.blocks[0] {
        Block::Frontmatter(pairs) => {
            assert!(
                pairs
                    .iter()
                    .any(|(k, v)| k == "tags" && v == "markdown, metadata")
            );
        }
        other => panic!("frontmatter block expected, got {other:?}"),
    }
    let doc = parse(&fixture("05-frontmatter-invalid.md"));
    assert!(matches!(&doc.blocks[0], Block::Code { lang, .. } if lang == "yaml"));
    // The title falls back to the first heading, then the file name (UI).
    assert_eq!(doc.title.as_deref(), Some("Invalid frontmatter"));
    // Outline entries point at the right blocks after the frontmatter block.
    assert!(matches!(
        doc.blocks[doc.outline[0].block],
        Block::Heading { .. }
    ));
}

#[test]
fn math_blocks_and_dollar_amounts() {
    let doc = parse(&fixture("06-math.md"));
    let maths = doc
        .blocks
        .iter()
        .filter(|b| matches!(b, Block::Math(_)))
        .count();
    assert_eq!(maths, 3, "two $$ blocks and one ```math fence");
    let text = all_text(&doc);
    assert!(
        text.contains("costs $12 and the other costs $15"),
        "dollars stay text"
    );
}

#[test]
fn hostile_input_is_inert() {
    let doc = parse(&fixture("09-hostile.md"));
    let text = all_text(&doc);
    assert!(
        !text.contains("pwned"),
        "script and handlers dropped: {text}"
    );
    assert!(!text.contains("display: none"), "style dropped");
    assert!(!text.contains("alert"), "svg script dropped: {text}");
    // No link with a dangerous scheme survives anywhere.
    fn links(blocks: &[Block], out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Paragraph(i) | Block::Heading { content: i, .. } => {
                    for x in i {
                        if let Inline::Text { link: Some(l), .. } = x {
                            out.push(l.clone());
                        }
                        if let Inline::Image { src, .. } = x {
                            out.push(src.clone());
                        }
                    }
                }
                Block::Quote(b)
                | Block::Details { body: b, .. }
                | Block::Footnote { body: b, .. } => links(b, out),
                Block::List { items, .. } => {
                    for i in items {
                        links(&i.blocks, out)
                    }
                }
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    links(&doc.blocks, &mut found);
    for l in &found {
        let l = l.to_ascii_lowercase();
        assert!(
            !l.starts_with("javascript:") && !l.starts_with("data:"),
            "{l}"
        );
    }
    // The safe text still renders, and the unclosed fence becomes code.
    assert!(text.contains("must not run"));
    assert!(matches!(doc.blocks.last(), Some(Block::Code { .. })));
}

#[test]
fn deep_nesting_stays_shallow() {
    let deep = format!("{}deep\n\n{}item\n", "> ".repeat(500), "- ".repeat(500));
    let doc = parse(&deep);
    fn depth(blocks: &[Block]) -> usize {
        blocks
            .iter()
            .map(|b| match b {
                Block::Quote(b) => 1 + depth(b),
                Block::List { items, .. } => {
                    1 + items.iter().map(|i| depth(&i.blocks)).max().unwrap_or(0)
                }
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }
    assert!(depth(&doc.blocks) <= 40, "depth {}", depth(&doc.blocks));
    assert!(all_text(&doc).contains("deep"));
}

#[test]
fn a_repeated_heading_takes_an_unused_anchor() {
    let doc = parse("# A\n\n# A-1\n\n# A\n\n# A");
    let slugs: Vec<_> = doc.outline.iter().map(|h| h.slug.as_str()).collect();
    assert_eq!(slugs, ["a", "a-1", "a-2", "a-3"]);
}

#[test]
fn an_exact_anchor_wins_over_a_trimmed_one() {
    let doc = parse("# Signal\n\n# Signal-");
    assert_eq!(doc.anchor("#signal-"), Some(1));
    assert_eq!(doc.anchor("#signal"), Some(0));
}

#[test]
fn anchors_follow_github_slugs() {
    let doc = parse(&fixture("08-links-and-anchors.md"));
    assert!(doc.anchor("#section-a").is_some());
    assert!(doc.anchor("#what-about-punctuation-and-émojis").is_some());
    assert_eq!(
        slugify("What about punctuation, and émojis? 🚀"),
        "what-about-punctuation-and-émojis-"
    );
}

#[test]
fn unicode_bullets_become_lists_outside_fences() {
    let doc = parse("• one\n• two\n\n```\n• not a list\n```\n");
    assert!(matches!(&doc.blocks[0], Block::List { items, .. } if items.len() == 2));
    assert!(matches!(&doc.blocks[1], Block::Code { text, .. } if text == "• not a list"));
}

#[test]
fn large_document_parses_quickly() {
    let src = fixture("10-large.md");
    let started = std::time::Instant::now();
    let doc = parse(&src);
    let ms = started.elapsed().as_millis();
    assert_eq!(doc.outline.len(), 401);
    assert!(all_text(&doc).contains("kitab-md-needle-400"));
    // Generous for debug builds and slow CI; release is far faster.
    assert!(ms < 3000, "{ms} ms");
}

#[test]
fn frontmatter_edge_cases_from_md_viewer_pwa() {
    // BOM, trailing spaces on the fence, `...` closing it.
    let doc = parse("\u{feff}---  \ntitle: Hi\n...\n# Body\n");
    assert_eq!(doc.title.as_deref(), Some("Hi"));
    assert!(matches!(&doc.blocks[1], Block::Heading { .. }));
    // A horizontal rule later in the file isn't frontmatter.
    let doc = parse("# Title\n\n---\n\ntext\n");
    assert!(doc.blocks.iter().any(|b| matches!(b, Block::Rule)));
    // More bullet glyphs.
    let doc = parse("► one\n➤ two\n· three\n");
    assert!(matches!(&doc.blocks[0], Block::List { items, .. } if items.len() == 3));
}

#[test]
fn every_block_knows_its_source_line() {
    let doc = parse("---\ntitle: T\n---\n# One\n\npara\n\n- a\n- b\n");
    assert_eq!(doc.block_lines.len(), doc.blocks.len());
    assert_eq!(doc.block_lines, vec![0, 3, 5, 7]);
}

#[test]
fn html_image_size_is_kept() {
    let doc = crate::parse(
        "<div align=\"center\">\n\n<img src=\"logo.png\" width=\"96\" alt=\"Logo\" />\n\n<img src=\"b.png\" width=\"40px\" height=\"20\" />\n\n<img src=\"c.png\" width=\"50%\" />\n\n</div>\n",
    );
    let mut sizes = Vec::new();
    fn walk(blocks: &[Block], out: &mut Vec<(String, Option<f32>, Option<f32>)>) {
        for b in blocks {
            match b {
                Block::Paragraph(i) | Block::Heading { content: i, .. } => {
                    for x in i {
                        if let Inline::Image {
                            src, width, height, ..
                        } = x
                        {
                            out.push((src.clone(), *width, *height));
                        }
                    }
                }
                Block::Quote(b) | Block::Details { body: b, .. } => walk(b, out),
                _ => {}
            }
        }
    }
    walk(&doc.blocks, &mut sizes);
    assert_eq!(
        sizes,
        vec![
            ("logo.png".to_string(), Some(96.0), None),
            ("b.png".to_string(), Some(40.0), Some(20.0)),
            // A percentage: the image's own size, up to the column.
            ("c.png".to_string(), None, None),
        ]
    );
}

#[test]
fn html_alignment_follows_the_blocks() {
    let doc = crate::parse(
        "<div align=\"center\">\n\n<img src=\"logo.png\" width=\"96\" />\n\n# Title\n\n**Tagline.**\n\n</div>\n\nAfter.\n\n<p align=\"right\">Signed</p>\n\n<center>\n\nMiddle\n\n</center>\n",
    );
    assert_eq!(doc.aligns.len(), doc.blocks.len());
    assert_eq!(
        doc.aligns,
        vec![
            Align::Center,
            Align::Center,
            Align::Center,
            Align::None,
            Align::Right,
            Align::Center,
        ]
    );
    // The heading inside stays in the outline, as it was.
    assert_eq!(doc.outline.len(), 1);
}

/// MDX reads as its Markdown: frontmatter, headings and the Markdown inside
/// components show; imports, exports and comments don't; a component with
/// no inside shows as its name in code; fenced code stays as written.
#[test]
fn mdx_reads_as_its_markdown() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/mdx/01-components.mdx");
    let src = std::fs::read_to_string(p).expect("mdx fixture");
    let doc = crate::Syntax::Mdx.parse(&src);
    assert_eq!(doc.title.as_deref(), Some("MDX fixture"));
    let text = all_text(&doc);
    for want in [
        "kitab-mdx-needle-badge",
        "kitab-mdx-needle-callout",
        "kitab-mdx-needle-details",
        "<Chart />",
        "Tab Heading",
    ] {
        assert!(text.contains(want), "missing {want}: {text}");
    }
    for gone in [
        "kitab-mdx-hidden",
        "@theme/Tabs",
        "draft: false",
        "<Callout",
    ] {
        assert!(!text.contains(gone), "{gone} shows: {text}");
    }
    // The fence keeps its import and tag as code.
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, Block::Code { text, .. } if text.contains("import X from 'x'")))
    );
    assert_eq!(
        doc.outline
            .iter()
            .map(|h| h.text.as_str())
            .collect::<Vec<_>>(),
        ["MDX Fixture", "Tab Heading"]
    );
    // Lines stay put: the heading's line is its line in the file.
    let line = src
        .lines()
        .position(|l| l == "# MDX Fixture")
        .expect("heading");
    let at = doc.outline[0].block;
    assert_eq!(doc.block_lines[at], line);
    assert_eq!(
        crate::Syntax::from_path(std::path::Path::new("Doc.MDX")),
        crate::Syntax::Mdx
    );
}

// ── Obsidian and GitHub extras: callouts, wikilinks, YouTube cards ──────

fn links(inl: &[Inline]) -> Vec<(String, Option<String>)> {
    inl.iter()
        .filter_map(|i| match i {
            Inline::Text { text, link, .. } => Some((text.clone(), link.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn obsidian_callouts_keep_their_kind_title_and_body() {
    let doc =
        parse("> [!tip] Read **this** first\n> The body, on its own line.\n> Still the body.\n");
    let Some(Block::Callout { kind, title, body }) = doc.blocks.first() else {
        panic!("not a callout: {:?}", doc.blocks);
    };
    assert_eq!(kind, "tip");
    assert_eq!(inline_text(title), "Read this first");
    assert_eq!(body.len(), 1);
    assert_eq!(
        plain_text(&body[0]),
        "The body, on its own line. Still the body."
    );
    assert_eq!(callout_tone(kind), CalloutTone::Ok);
}

#[test]
fn github_alerts_and_bare_markers_are_callouts() {
    let doc = parse("> [!WARNING]\n> Mind the gap.\n");
    let Some(Block::Callout { kind, title, body }) = doc.blocks.first() else {
        panic!("not a callout: {:?}", doc.blocks);
    };
    assert_eq!(kind, "warning");
    assert!(title.is_empty());
    assert_eq!(plain_text(&body[0]), "Mind the gap.");
    assert_eq!(plain_text(&doc.blocks[0]), "Warning\nMind the gap.");
    // A title alone, a fold marker, a kind of the writer's own.
    let doc = parse("> [!faq]- Why?\n");
    let Some(Block::Callout { kind, title, body }) = doc.blocks.first() else {
        panic!("not a callout: {:?}", doc.blocks);
    };
    assert_eq!(
        (kind.as_str(), inline_text(title).as_str()),
        ("faq", "Why?")
    );
    assert!(body.is_empty());
    let doc = parse("> [!recipe] Soup\n> Water.\n");
    assert!(matches!(&doc.blocks[0], Block::Callout { kind, .. } if kind == "recipe"));
    assert_eq!(callout_tone("recipe"), CalloutTone::Muted);
}

#[test]
fn quotes_that_only_look_like_callouts_stay_quotes() {
    for src in [
        "> Plain quote\n> on two lines\n",
        "> [!] empty kind\n",
        "> [!not a kind] spaces\n",
        "> [!9lives] starts with a digit\n",
        "> [!note without a bracket\n",
        "> Text first\n> [!note] later\n",
    ] {
        let doc = parse(src);
        assert!(
            matches!(doc.blocks.first(), Some(Block::Quote(_))),
            "{src:?} gave {:?}",
            doc.blocks
        );
    }
    // A plain quote still joins its lines with a space.
    assert_eq!(plain_text(&parse("> one\n> two\n").blocks[0]), "one two");
}

#[test]
fn callouts_nest_and_hostile_depth_stays_bounded() {
    let doc = parse("> [!note] Outer\n> > [!bug] Inner\n> > Deep.\n");
    let Some(Block::Callout { body, .. }) = doc.blocks.first() else {
        panic!("{:?}", doc.blocks);
    };
    assert!(matches!(&body[0], Block::Callout { kind, .. } if kind == "bug"));
    // Thousands of nested callout markers: parsed without a stack overflow.
    let deep = "> [!note] x\n".to_string() + &">".repeat(5000) + " [!note] y\n";
    let _ = parse(&deep);
}

#[test]
fn wikilinks_point_at_notes_and_pictures() {
    let doc = parse("See [[Other note]], [[Plans#Next week|the plan]] and [[#Top]].\n");
    let Block::Paragraph(inl) = &doc.blocks[0] else {
        panic!("{:?}", doc.blocks);
    };
    let l = links(inl);
    assert!(
        l.contains(&("Other note".into(), Some("Other note.md".into()))),
        "{l:?}"
    );
    assert!(
        l.contains(&("the plan".into(), Some("Plans.md#Next week".into()))),
        "{l:?}"
    );
    assert!(l.contains(&("#Top".into(), Some("#Top".into()))), "{l:?}");
    // A file with its own extension keeps it.
    let doc = parse("[[paper.pdf]]\n");
    let Block::Paragraph(inl) = &doc.blocks[0] else {
        panic!()
    };
    assert_eq!(links(inl)[0].1.as_deref(), Some("paper.pdf"));
    // ![[picture]] shows it; ![[Note]] links to the note.
    let doc = parse("![[diagram.png]]\n\n![[Another note]]\n");
    let Block::Paragraph(pic) = &doc.blocks[0] else {
        panic!()
    };
    assert!(matches!(&pic[0], Inline::Image { src, .. } if src == "diagram.png"));
    let Block::Paragraph(embed) = &doc.blocks[1] else {
        panic!()
    };
    assert_eq!(links(embed)[0].1.as_deref(), Some("Another note.md"));
}

#[test]
fn wikilinks_never_make_unsafe_targets() {
    let doc = parse("[[javascript:alert(1)]] [[C:/Windows/evil]]\n");
    let Block::Paragraph(inl) = &doc.blocks[0] else {
        panic!()
    };
    assert!(
        links(inl).iter().all(|(_, l)| l.is_none()),
        "{:?}",
        links(inl)
    );
}

#[test]
fn a_youtube_link_on_its_own_line_is_a_video_card() {
    let doc = parse(
        "https://youtu.be/dQw4w9WgXcQ?t=42\n\n[The talk](https://www.youtube.com/watch?v=dQw4w9WgXcQ)\n\n![](https://www.youtube.com/embed/dQw4w9WgXcQ)\n",
    );
    assert_eq!(
        doc.blocks,
        vec![
            Block::Video {
                url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42".into(),
                title: String::new()
            },
            Block::Video {
                url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                title: "The talk".into()
            },
            Block::Video {
                url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                title: String::new()
            },
        ]
    );
}

#[test]
fn youtube_links_inside_text_stay_links_and_iframes_become_cards() {
    let doc = parse("Watch [this](https://youtu.be/dQw4w9WgXcQ) later.\n");
    assert!(matches!(&doc.blocks[0], Block::Paragraph(_)));
    let doc = parse(
        "<iframe width=\"560\" src=\"https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?start=5\"></iframe>\n",
    );
    assert_eq!(
        doc.blocks,
        vec![Block::Video {
            url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=5".into(),
            title: String::new()
        }]
    );
    // Any other iframe is still dropped, content and all.
    let doc = parse("<iframe src=\"https://evil.example/\">secret</iframe>\n");
    assert!(!all_text(&doc).contains("secret"));
    assert!(!doc.blocks.iter().any(|b| matches!(b, Block::Video { .. })));
}

#[test]
fn a_long_quote_parses_in_linear_time() {
    // Every line end of a quote asks whether it is a callout's title: that
    // check must not grow with the paragraph (a 5,000-line quote).
    let src = "> [!note] Title\n".to_string()
        + &"> word word word word\n".repeat(5000)
        + "\n"
        + &"> plain word word word\n".repeat(5000);
    let started = std::time::Instant::now();
    let doc = parse(&src);
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert!(matches!(doc.blocks.first(), Some(Block::Callout { .. })));
    assert!(matches!(doc.blocks.get(1), Some(Block::Quote(_))));
}
