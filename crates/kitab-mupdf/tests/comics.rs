// SPDX-License-Identifier: AGPL-3.0-or-later

//! ZIP comics, made here: page order and what counts as a page (MuPDF's
//! reader, patched), and pictures a camera stored turned (Kitab's reader).

// Tests may unwrap (AGENTS.md rule 9).
#![allow(clippy::unwrap_used)]

mod common;

use common::engine;
use image::{ImageEncoder, codecs::jpeg::JpegEncoder};
use kitab_core::{Bitmap, RenderRequest};

/// A stored (uncompressed) ZIP of `files`.
fn zip(name: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
    fn crc(data: &[u8]) -> u32 {
        !data.iter().fold(!0u32, |c, &b| {
            (0..8).fold(c ^ u32::from(b), |c, _| {
                (c >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(c & 1))
            })
        })
    }
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let at = out.len() as u32;
        let mut common = Vec::new();
        common.extend([20u16, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
        for v in [crc(data), data.len() as u32, data.len() as u32] {
            common.extend(v.to_le_bytes());
        }
        common.extend((name.len() as u16).to_le_bytes());
        common.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(name.as_bytes());
        out.extend(*data);
        dir.extend(b"PK\x01\x02");
        dir.extend(20u16.to_le_bytes());
        dir.extend(&common);
        dir.extend([0u8; 10]);
        dir.extend(at.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let (at, len) = (out.len() as u32, dir.len() as u32);
    out.extend(dir);
    out.extend(b"PK\x05\x06");
    out.extend([0u8; 4]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend(len.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0u8; 2]);
    let path = std::env::temp_dir().join(format!("kitab-{}-{name}", std::process::id()));
    std::fs::write(&path, out).unwrap();
    path
}

/// A 60 × 40 JPEG, red top left and green top right, saying it is to be
/// shown as EXIF `orientation` has it.
fn jpeg(orientation: u8) -> Vec<u8> {
    let pixels: Vec<u8> = (0..40)
        .flat_map(|y| (0..60).map(move |x| (x, y)))
        .flat_map(|(x, y)| match (x < 30, y < 20) {
            (true, true) => [220, 0, 0],
            (false, true) => [0, 180, 0],
            _ => [0, 0, 200],
        })
        .collect();
    let mut jpg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpg, 95)
        .write_image(&pixels, 60, 40, image::ExtendedColorType::Rgb8)
        .unwrap();
    // An APP1 segment with a TIFF of one entry, Orientation.
    let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    exif.extend([orientation, 0, 0, 0, 0, 0, 0]);
    let mut out = vec![0xff, 0xd8, 0xff, 0xe1];
    out.extend((exif.len() as u16 + 2).to_be_bytes());
    out.extend(exif);
    out.extend(&jpg[2..]);
    out
}

fn webp() -> Vec<u8> {
    let mut out = Vec::new();
    image_webp::WebPEncoder::new(&mut out)
        .encode(&[90; 8 * 8 * 3], 8, 8, image_webp::ColorType::Rgb8)
        .unwrap();
    out
}

fn draw(id: kitab_mupdf::DocId, page: u32) -> Bitmap {
    let request = RenderRequest {
        page,
        scale: 1.0,
        rotation: 0,
        tile: None,
        generation: 0,
    };
    engine().render(id, request).unwrap().unwrap()
}

/// The colour (red, green or blue, by the strongest channel) at a quarter or
/// three quarters across and down.
fn corners(b: &Bitmap) -> [usize; 4] {
    [(1, 1), (3, 1), (1, 3), (3, 3)].map(|(x, y)| {
        let at = ((b.height * y / 4) * b.width + b.width * x / 4) as usize * 4;
        let bgr = &b.bgra[at..at + 3];
        (0..3).max_by_key(|&i| bgr[i]).unwrap()
    })
}

/// GitHub #138: a WebP page sends the whole comic to Kitab's reader, which
/// must turn its JPEGs as MuPDF's does, for all eight EXIF orientations.
#[test]
fn a_turned_picture_shows_upright_beside_a_webp_page() {
    for orientation in 1..=8 {
        let jpg = jpeg(orientation);
        let plain = zip("plain.cbz", &[("1.jpg", &jpg)]);
        let mixed = zip("mixed.cbz", &[("1.jpg", &jpg), ("2.webp", &webp())]);
        let (a, a_info) = engine().open(&plain, None).unwrap();
        let (b, b_info) = engine().open(&mixed, None).unwrap();
        assert_eq!(b_info.page_count, 2);
        let size = |i: &kitab_core::DocInfo| (i.page_sizes[0].w, i.page_sizes[0].h);
        assert_eq!(size(&a_info), size(&b_info), "orientation {orientation}");
        let (a_page, b_page) = (draw(a, 0), draw(b, 0));
        assert_eq!(
            corners(&a_page),
            corners(&b_page),
            "orientation {orientation}"
        );
        assert_eq!(a_page.width > a_page.height, orientation < 5);
        engine().close(a);
        engine().close(b);
        let _ = std::fs::remove_file(plain);
        let _ = std::fs::remove_file(mixed);
    }
}

/// GitHub #135: 13-digit names overflowed MuPDF's sort and swapped places.
#[test]
fn timestamp_named_pages_keep_their_order() {
    let path = zip(
        "stamps.cbz",
        &[
            ("Scan_1767398400000.jpg", &jpeg(6)),
            ("Scan_1767312000000.jpg", &jpeg(1)),
            ("Scan_01767312000001.jpg", &jpeg(6)),
        ],
    );
    let (id, info) = engine().open(&path, None).unwrap();
    let wide: Vec<bool> = info.page_sizes.iter().map(|s| s.w > s.h).collect();
    engine().close(id);
    let _ = std::fs::remove_file(path);
    // By number: …000000 (wide), …000001, …400000 (both tall).
    assert_eq!(wide, [true, false, false]);
}

/// GitHub #175: Finder's sidecars have picture names but are not pages.
#[test]
fn finder_sidecars_are_not_pages() {
    let jpg = jpeg(1);
    let path = zip(
        "finder.cbz",
        &[
            ("01.jpg", &jpg),
            ("02.jpg", &jpg),
            ("__MACOSX/._01.jpg", b"\0\x05\x16\x07"),
            ("__MACOSX/._02.jpg", b"\0\x05\x16\x07"),
            ("Vol/__MACOSX/02.jpg", b"\0"),
            ("Vol/._03.png", b"\0"),
        ],
    );
    let (id, info) = engine().open(&path, None).unwrap();
    engine().close(id);
    let _ = std::fs::remove_file(path);
    assert_eq!(info.page_count, 2);
}
