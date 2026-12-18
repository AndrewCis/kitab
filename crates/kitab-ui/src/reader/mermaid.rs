// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mermaid diagrams in Markdown (PLAN.md D5, §3.4): the fence's source is laid
//! out to SVG by `mermaid-svg` (pure Rust, no JS, no web view) in colours from
//! the theme's tokens, then drawn by `resvg` (the copy GPUI already carries)
//! into an image, all off the UI thread. Results are kept per source, theme
//! and zoom; a diagram that can't be read shows its source and the error.

use super::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// Diagrams kept per document before the oldest set is dropped.
const MAX_KEPT: usize = 48;
/// Device pixels per diagram pixel at 100 % zoom (sharp on HiDPI screens).
const DENSITY: f32 = 2.0;
/// No side of a drawn diagram is longer than this, in device pixels.
const MAX_SIDE: f32 = 4096.0;
/// Sources longer than this are shown as source.
const MAX_SOURCE: usize = 64 * 1024;
/// A diagram drawn again for the viewer (zoomed in): no side longer than
/// this, and no more pixels than `MAX_SHARP_AREA`.
pub(super) const MAX_SHARP_SIDE: f32 = 8192.0;
pub(super) const MAX_SHARP_AREA: f32 = 32.0e6;
/// A saved or copied picture: no side longer than this, and no more pixels
/// than `MAX_SAVE_AREA` (a 4x picture of a huge diagram is shrunk to fit).
pub(crate) const MAX_SAVE_SIDE: f32 = 16384.0;
pub(crate) const MAX_SAVE_AREA: f32 = 64.0e6;

pub(super) enum Diagram {
    Pending,
    Ready {
        image: Arc<RenderImage>,
        /// Logical size at 100 % zoom.
        w: f32,
        h: f32,
    },
    Failed(String),
}

/// A diagram drawn again, sharper, for the viewer: `scale` device pixels
/// per diagram pixel.
pub(super) struct Sharp {
    pub scale: f32,
    pub image: Arc<RenderImage>,
}

#[derive(Default)]
pub(super) struct Diagrams {
    pub map: HashMap<u64, Diagram>,
    /// The look and zoom the kept diagrams were drawn at: when it changes,
    /// they are let go of (each zoom step would otherwise keep its own).
    look: u64,
    /// Sharper drawings for the viewer, by `key(src, st, 0.0)`.
    pub sharp: HashMap<u64, Sharp>,
    /// Sharper drawings asked for and not back yet: the scale and the ask's
    /// number (a later ask for the same diagram wins).
    pub sharp_asked: HashMap<u64, (f32, u64)>,
    pub sharp_serial: u64,
}

impl Diagrams {
    /// Let go of every diagram; their pictures go into `out`, for
    /// `Window::drop_image` to free their GPU memory.
    pub(super) fn release_into(&mut self, out: &mut Vec<Arc<RenderImage>>) {
        out.extend(self.map.drain().filter_map(|(_, d)| match d {
            Diagram::Ready { image, .. } => Some(image),
            _ => None,
        }));
        out.extend(self.sharp.drain().map(|(_, s)| s.image));
        self.sharp_asked.clear();
    }

    /// The picture to show `src` with at the reader's `scale`, and its
    /// natural size; with `sharp`, the sharper drawing when there is one.
    /// None until the diagram is drawn.
    pub(super) fn picture(
        &self,
        src: &str,
        st: &Style,
        scale: f32,
        sharp: bool,
    ) -> Option<(Arc<RenderImage>, f32, f32)> {
        let Some(Diagram::Ready { image, w, h }) = self.map.get(&key(src, st, scale)) else {
            return None;
        };
        let image = match self.sharp.get(&key(src, st, 0.0)) {
            Some(s) if sharp && s.scale > scale * DENSITY => s.image.clone(),
            _ => image.clone(),
        };
        Some((image, *w, *h))
    }
}

/// Colours for a saved or copied diagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Colours {
    /// The theme's, as the diagram shows in the reader.
    Theme,
    /// Dark lines and text on light fills, for documents and slides.
    Light,
}

/// The colours a diagram is drawn in, from the theme's tokens.
pub(super) fn theme_for(st: &Style) -> mermaid_svg::Theme {
    theme_of(&st.theme)
}

/// [`theme_for`] from any theme's tokens.
fn theme_of(theme: &kitab_theme::Theme) -> mermaid_svg::Theme {
    let c = &theme.colors;
    let hex = |v: kitab_theme::Rgba| std::borrow::Cow::Owned(v.to_string());
    let dark = theme.appearance != kitab_theme::Appearance::Light;
    let base = if dark {
        mermaid_svg::Theme::dark()
    } else {
        mermaid_svg::Theme::neutral()
    };
    mermaid_svg::Theme {
        fg: hex(c.text),
        fg_muted: hex(c.muted),
        bg: hex(c.page),
        actor_fill: hex(c.raised),
        actor_stroke: hex(c.accent),
        lifeline: hex(c.muted),
        arrow_stroke: hex(c.muted),
        note_fill: hex(c.highlight),
        note_stroke: hex(c.warn),
        activation_fill: hex(c.hover),
        activation_stroke: hex(c.accent),
        frame_label_fill: hex(c.hover),
        flow_node_fill: hex(c.raised),
        flow_node_stroke: hex(c.accent),
        flow_edge_stroke: hex(c.muted),
        flow_label_bg: hex(c.page),
        flow_cluster_fill: hex(c.panel),
        flow_cluster_stroke: hex(c.line),
        font_family: "Segoe UI, Helvetica, Arial, sans-serif".into(),
        responsive: false,
        ..base
    }
}

/// The colours and background for a saved or copied diagram: the theme's
/// tokens and `bg`, or the Light theme's (dark lines on white).
pub(crate) fn export_theme(st: &Style, colours: Colours) -> (mermaid_svg::Theme, String) {
    let light = match colours {
        Colours::Theme => None,
        Colours::Light => kitab_theme::builtin("light").ok(),
    };
    let theme = light.as_ref().unwrap_or(&st.theme);
    (theme_of(theme), theme.colors.page.to_string())
}

/// The key a diagram is kept under: its source, the colours and the zoom.
pub(super) fn key(src: &str, st: &Style, scale: f32) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    st.theme.id.hash(&mut h);
    st.theme.colors.accent.to_string().hash(&mut h);
    st.theme.colors.page.to_string().hash(&mut h);
    ((scale * 100.0).round() as i64).hash(&mut h);
    h.finish()
}

/// Every system font, loaded once, the first time a diagram is drawn (off
/// the UI thread), so diagram text uses the same faces as the app.
fn fonts() -> Arc<resvg::usvg::fontdb::Database> {
    static DB: std::sync::LazyLock<Arc<resvg::usvg::fontdb::Database>> =
        std::sync::LazyLock::new(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        });
    DB.clone()
}

/// The scale to draw at: `want`, or less so that no side is longer than
/// `max_side` and there are no more than `max_area` pixels.
pub(crate) fn capped_scale(lw: f32, lh: f32, want: f32, max_side: f32, max_area: f32) -> f32 {
    let mut s = want;
    let longest = lw.max(lh) * s;
    if longest > max_side {
        s *= max_side / longest;
    }
    let area = lw * lh * s * s;
    if area > max_area {
        s *= (max_area / area).sqrt();
    }
    s
}

/// The diagram laid out as SVG.
fn layout(src: &str, theme: &mermaid_svg::Theme) -> Result<String, String> {
    if src.len() > MAX_SOURCE {
        return Err(crate::i18n::tr("this diagram is too long to draw").into());
    }
    mermaid_svg::render_with(src, theme).map_err(|e| format!("{e}"))
}

/// The diagram as SVG text, for Save as SVG; `bg` (a CSS colour) is painted
/// behind it when given.
pub(crate) fn svg_text(
    src: &str,
    theme: &mermaid_svg::Theme,
    bg: Option<&str>,
) -> Result<String, String> {
    let svg = layout(src, theme)?;
    let Some(bg) = bg else { return Ok(svg) };
    // Behind everything: just inside the root element, over its view box.
    let Some(open) = svg.find("<svg") else {
        return Ok(svg);
    };
    let Some(end) = svg[open..].find('>').map(|e| open + e + 1) else {
        return Ok(svg);
    };
    let rect = match view_box(&svg[open..end]) {
        Some([x, y, w, h]) => {
            format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{bg}"/>"#)
        }
        None => format!(r#"<rect width="100%" height="100%" fill="{bg}"/>"#),
    };
    Ok(format!("{}{rect}{}", &svg[..end], &svg[end..]))
}

/// The four numbers of an SVG root's `viewBox`.
fn view_box(head: &str) -> Option<[f32; 4]> {
    let at = head.find("viewBox=\"")? + "viewBox=\"".len();
    let rest = &head[at..];
    let v: Vec<f32> = rest[..rest.find('"')?]
        .split([' ', ','])
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    (v.len() == 4).then(|| [v[0], v[1], v[2], v[3]])
}

/// Draw laid-out SVG at `want` pixels per diagram pixel (capped): the
/// premultiplied RGBA pixmap, and the logical size at 100 %.
fn raster(
    svg: &str,
    want: f32,
    max_side: f32,
    max_area: f32,
    bg: Option<resvg::tiny_skia::Color>,
) -> Result<(resvg::tiny_skia::Pixmap, f32, f32), String> {
    let options = resvg::usvg::Options {
        fontdb: fonts(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_str(svg, &options).map_err(|e| e.to_string())?;
    let size = tree.size();
    let (lw, lh) = (size.width(), size.height());
    let s = capped_scale(lw, lh, want, max_side, max_area);
    let (w, h) = (
        (lw * s).ceil().max(1.0) as u32,
        (lh * s).ceil().max(1.0) as u32,
    );
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h)
        .ok_or_else(|| crate::i18n::tr("the diagram has no size").to_string())?;
    if let Some(bg) = bg {
        pixmap.fill(bg);
    }
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(s, s),
        &mut pixmap.as_mut(),
    );
    Ok((pixmap, lw, lh))
}

/// tiny-skia is premultiplied RGBA; GPUI images are BGRA.
fn to_bgra(pixmap: resvg::tiny_skia::Pixmap) -> Vec<u8> {
    let mut px = pixmap.take();
    for p in px.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    px
}

/// Lay out and draw `src`: BGRA pixels, their size, and the logical size at
/// 100 % zoom.
pub fn draw(
    src: &str,
    theme: &mermaid_svg::Theme,
    scale: f32,
) -> Result<(Vec<u8>, u32, u32, f32, f32), String> {
    draw_at(src, theme, scale * DENSITY, MAX_SIDE, f32::MAX)
}

/// [`draw`] at `want` device pixels per diagram pixel, capped.
pub(super) fn draw_at(
    src: &str,
    theme: &mermaid_svg::Theme,
    want: f32,
    max_side: f32,
    max_area: f32,
) -> Result<(Vec<u8>, u32, u32, f32, f32), String> {
    let svg = layout(src, theme)?;
    let (pixmap, lw, lh) = raster(&svg, want, max_side, max_area, None)?;
    let (w, h) = (pixmap.width(), pixmap.height());
    Ok((to_bgra(pixmap), w, h, lw, lh))
}

/// The diagram as a PNG file's bytes at `scale` pixels per diagram pixel
/// (capped), on `bg` (a `#rrggbb` colour) when given, else see-through.
pub(crate) fn png(
    src: &str,
    theme: &mermaid_svg::Theme,
    scale: f32,
    bg: Option<&str>,
) -> Result<(Vec<u8>, u32, u32), String> {
    let svg = layout(src, theme)?;
    let fill = bg.and_then(parse_hex);
    let (pixmap, ..) = raster(&svg, scale, MAX_SAVE_SIDE, MAX_SAVE_AREA, fill)?;
    let (w, h) = (pixmap.width(), pixmap.height());
    let straight: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    let image = image::RgbaImage::from_raw(w, h, straight)
        .ok_or_else(|| crate::i18n::tr("the picture has no size"))?;
    let mut out = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok((out, w, h))
}

/// `#rrggbb` or `#rrggbbaa` as a colour.
fn parse_hex(hex: &str) -> Option<resvg::tiny_skia::Color> {
    let h = hex.trim().strip_prefix('#')?;
    if h.len() != 6 && h.len() != 8 {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    let a = if h.len() == 8 { byte(6)? } else { 255 };
    Some(resvg::tiny_skia::Color::from_rgba8(
        byte(0)?,
        byte(2)?,
        byte(4)?,
        a,
    ))
}

/// A sharper drawing is asked for in steps of this much, so a zoom that
/// moves a little doesn't draw again.
const SHARP_STEP: f32 = 1.25;
/// Zooming settles for this long before the diagram is drawn again.
const SHARP_WAIT: std::time::Duration = std::time::Duration::from_millis(140);

impl Reader {
    /// The picture to show `src` with at `want` device pixels per diagram
    /// pixel: the sharp one when it is sharper than the reader's own, and
    /// its natural size. None until the diagram is drawn.
    pub(super) fn diagram_picture(
        &self,
        src: &str,
        st: &Style,
    ) -> Option<(Arc<RenderImage>, f32, f32)> {
        let md = self.md.as_ref()?;
        md.diagrams.picture(src, st, self.md_scale(), true)
    }

    /// Ask for `src` drawn at `want` device pixels per diagram pixel, once
    /// zooming settles, when what is kept is blurry (or far too big) there.
    pub(super) fn want_sharp(&mut self, src: &str, st: &Style, want: f32, cx: &mut Context<Self>) {
        let scale = self.md_scale();
        let Some(md) = self.md.as_mut() else { return };
        let Some(Diagram::Ready { w, h, .. }) = md.diagrams.map.get(&key(src, st, scale)) else {
            return;
        };
        let (w, h) = (*w, *h);
        let want = capped_scale(w, h, want, MAX_SHARP_SIDE, MAX_SHARP_AREA);
        let base = scale * DENSITY;
        let sk = key(src, st, 0.0);
        let have = md
            .diagrams
            .sharp
            .get(&sk)
            .map_or(base, |s| s.scale.max(base));
        // Sharp enough, and not more than three times the pixels needed.
        let kept = md.diagrams.sharp.get(&sk).map(|s| s.scale);
        if want <= have * 1.02 && kept.is_none_or(|k| k <= want * 3.0) {
            return;
        }
        // A step up from what is needed, so small zooms reuse it.
        let steps = (want.max(0.01).ln() / SHARP_STEP.ln()).ceil();
        let target = capped_scale(w, h, SHARP_STEP.powf(steps), MAX_SHARP_SIDE, MAX_SHARP_AREA);
        if md
            .diagrams
            .sharp_asked
            .get(&sk)
            .is_some_and(|(t, _)| (t - target).abs() < 0.01)
        {
            return;
        }
        md.diagrams.sharp_serial += 1;
        let serial = md.diagrams.sharp_serial;
        md.diagrams.sharp_asked.insert(sk, (target, serial));
        let theme = theme_for(st);
        let src = src.to_string();
        let timer = cx.background_executor().timer(SHARP_WAIT);
        cx.spawn(async move |this, cx| {
            timer.await;
            let current = this
                .update(cx, |r, _| {
                    r.md.as_ref().is_some_and(|md| {
                        md.diagrams
                            .sharp_asked
                            .get(&sk)
                            .is_some_and(|(_, s)| *s == serial)
                    })
                })
                .unwrap_or(false);
            if !current {
                return;
            }
            let drawn = cx
                .background_spawn(async move {
                    draw_at(&src, &theme, target, MAX_SHARP_SIDE, MAX_SHARP_AREA)
                })
                .await;
            let _ = this.update(cx, |r, cx| {
                let Some(md) = r.md.as_mut() else { return };
                if md
                    .diagrams
                    .sharp_asked
                    .get(&sk)
                    .is_none_or(|(_, s)| *s != serial)
                {
                    return;
                }
                md.diagrams.sharp_asked.remove(&sk);
                let Ok((px, pw, ph, ..)) = drawn else { return };
                let Some(buffer) = RgbaImage::from_raw(pw, ph, px) else {
                    return;
                };
                let sharp = Sharp {
                    scale: target,
                    image: Arc::new(RenderImage::new([Frame::new(buffer)])),
                };
                if let Some(old) = md.diagrams.sharp.insert(sk, sharp) {
                    r.preview_released.push(old.image);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The diagram for `src` at the current look and zoom, asked for if new.
    pub(super) fn diagram(&mut self, src: &str, st: &Style, cx: &mut Context<Self>) {
        let scale = self.md_scale();
        let k = key(src, st, scale);
        let look = key("", st, scale);
        let Some(md) = self.md.as_mut() else { return };
        if md.diagrams.map.contains_key(&k) {
            return;
        }
        if md.diagrams.look != look || md.diagrams.map.len() >= MAX_KEPT {
            md.diagrams.look = look;
            md.diagrams.release_into(&mut self.preview_released);
        }
        md.diagrams.map.insert(k, Diagram::Pending);
        let theme = theme_for(st);
        let src = src.to_string();
        cx.spawn(async move |this, cx| {
            let drawn = cx
                .background_spawn(async move { draw(&src, &theme, scale) })
                .await;
            let _ = this.update(cx, |r, cx| {
                let Some(md) = r.md.as_mut() else { return };
                let entry = match drawn {
                    Ok((px, w, h, lw, lh)) => match RgbaImage::from_raw(w, h, px) {
                        Some(buffer) => Diagram::Ready {
                            image: Arc::new(RenderImage::new([Frame::new(buffer)])),
                            w: lw,
                            h: lh,
                        },
                        None => Diagram::Failed("the diagram couldn't be drawn".into()),
                    },
                    Err(e) => Diagram::Failed(e),
                };
                if let Some(Diagram::Ready { image, .. }) = md.diagrams.map.insert(k, entry) {
                    r.preview_released.push(image);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_blocks() -> Vec<String> {
        let md = include_str!("../../../../tests/fixtures/md/02-mermaid.md");
        let doc = kitab_md::parse(md);
        doc.blocks
            .iter()
            .filter_map(|b| match b {
                kitab_md::Block::Mermaid(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_fixture_diagram_draws_and_the_broken_one_says_why() {
        let theme = mermaid_svg::Theme::neutral();
        let blocks = fixture_blocks();
        assert_eq!(blocks.len(), 11, "MANIFEST: ten diagrams and one broken");
        let (good, bad) = blocks.split_at(10);
        for src in good {
            let (px, w, h, lw, lh) =
                draw(src, &theme, 1.0).unwrap_or_else(|e| panic!("{e}\n{src}"));
            assert_eq!(px.len(), (w * h * 4) as usize);
            assert!(lw > 10.0 && lh > 10.0);
            // Something was drawn: not every pixel is transparent.
            assert!(px.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        }
        assert!(draw(&bad[0], &theme, 1.0).is_err());
    }

    #[test]
    fn saved_svg_gets_its_background_behind_everything() {
        let theme = mermaid_svg::Theme::neutral();
        let src = fixture_blocks().remove(0);
        let plain = svg_text(&src, &theme, None).expect("lays out");
        let white = kitab_theme::builtin("light")
            .expect("light")
            .colors
            .bg
            .to_string();
        let filled = svg_text(&src, &theme, Some(&white)).expect("lays out");
        let root_end = filled.find('>').expect("a root element") + 1;
        assert!(
            filled[root_end..].starts_with("<rect"),
            "{}",
            &filled[..root_end + 80]
        );
        assert!(filled.contains(&format!(r#"fill="{white}""#)));
        assert!(filled.len() > plain.len());
        // Still an SVG resvg reads.
        let options = resvg::usvg::Options::default();
        assert!(resvg::usvg::Tree::from_str(&filled, &options).is_ok());
    }

    #[test]
    fn saved_png_is_a_png_of_the_asked_size() {
        let theme = mermaid_svg::Theme::neutral();
        let src = fixture_blocks().remove(0);
        let (_, _, _, lw, lh) = draw(&src, &theme, 1.0).expect("draws");
        let white = kitab_theme::builtin("light")
            .expect("light")
            .colors
            .bg
            .to_string();
        let (bytes, w, h) = png(&src, &theme, 2.0, Some(&white)).expect("saves");
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!((w, h), ((lw * 2.0).ceil() as u32, (lh * 2.0).ceil() as u32));
        let back = image::load_from_memory(&bytes)
            .expect("reads back")
            .to_rgba8();
        // Filled: the corner is the background, opaque white.
        assert_eq!(back.get_pixel(0, 0).0, [255, 255, 255, 255]);
        let (bytes, ..) = png(&src, &theme, 1.0, None).expect("saves");
        let back = image::load_from_memory(&bytes)
            .expect("reads back")
            .to_rgba8();
        assert_eq!(
            back.get_pixel(0, 0).0[3],
            0,
            "see-through without a background"
        );
    }

    #[test]
    fn capped_scale_keeps_side_and_area_limits() {
        assert_eq!(capped_scale(100.0, 50.0, 2.0, 4096.0, f32::MAX), 2.0);
        let s = capped_scale(10_000.0, 100.0, 4.0, 16384.0, 64.0e6);
        assert!(10_000.0 * s <= 16384.0 + 0.5);
        let s = capped_scale(5000.0, 5000.0, 4.0, 1.0e9, 64.0e6);
        assert!(5000.0 * 5000.0 * s * s <= 64.0e6 * 1.001);
    }

    #[test]
    fn huge_diagrams_are_capped() {
        let theme = mermaid_svg::Theme::neutral();
        let src = fixture_blocks().remove(0);
        let (_, w, h, ..) = draw(&src, &theme, 40.0).expect("draws");
        assert!(w as f32 <= MAX_SIDE + 1.0 && h as f32 <= MAX_SIDE + 1.0);
        assert!(draw(&"graph LR\n".repeat(10_000), &theme, 1.0).is_err());
    }
}
