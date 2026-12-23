// SPDX-License-Identifier: AGPL-3.0-or-later

//! MuPDF starts a new "line" whenever the pen steps back, as it does for a
//! vowel sign drawn before its consonant ("ি", "ਿ"): copy and the text
//! exports then had a line feed inside a syllable (GitHub #103).

use mupdf::{Rect, TextLine};
use unicode_normalization::char::is_combining_mark;

/// Says which of a page's lines only go on with the line before. One for
/// each page, shown its lines in order (MuPDF may start a new block too).
#[derive(Default)]
pub(crate) struct Joiner {
    /// The whole line so far.
    before: Option<Rect>,
    /// The last of MuPDF's lines began with a mark: what follows it may have
    /// been cut off from it too.
    after_mark: bool,
}

impl Joiner {
    pub(crate) fn continues(&mut self, line: &TextLine<'_>) -> bool {
        let first = line.chars().find_map(|c| Some((c.char()?, c.quad())));
        let Some((c, quad)) = first else {
            return false;
        };
        let mark = is_combining_mark(c);
        let height = quad.ll.y - quad.ul.y;
        let mid = quad.ul.y + height / 2.0;
        let joins = self.before.is_some_and(|b| {
            mid >= b.y0
                && mid <= b.y1
                && (mark || (self.after_mark && (quad.ul.x - b.x1).abs() < height))
        });
        let bounds = line.bounds();
        self.before = Some(match self.before {
            Some(b) if joins => Rect::new(
                b.x0.min(bounds.x0),
                b.y0.min(bounds.y0),
                b.x1.max(bounds.x1),
                b.y1.max(bounds.y1),
            ),
            _ => bounds,
        });
        self.after_mark = mark;
        joins
    }
}
