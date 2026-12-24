// SPDX-License-Identifier: AGPL-3.0-or-later

//! How tall a GPUI `list` is and how far down it is, for a scroll bar. GPUI
//! measures only the items near the view and counts the rest as 0 px, so a
//! scroll bar built on its own numbers (`max_offset_for_scrollbar`) shrank
//! and jumped as items came into view. Here the items not measured yet are
//! estimated: each has a weight (its share of the height, from what it
//! holds), at the px per weight of the items measured so far.
//!
//! Used by Markdown's reader (blocks weighed by their source) and Home's
//! cards (rows alike).

use gpui::{ListOffset, ListState, px};

/// Every item's height as last measured, `None` for one not measured yet.
pub(crate) fn heights(list: &ListState) -> Vec<Option<f32>> {
    list.kitab_item_heights()
        .into_iter()
        .map(|h| h.map(f32::from))
        .collect()
}

/// The px per weight of the items measured so far, if any are.
fn px_per_weight(heights: &[Option<f32>], weights: &[f32]) -> Option<f32> {
    let (mut h, mut w) = (0.0, 0.0);
    for (hi, wi) in heights.iter().zip(weights) {
        if let Some(hi) = hi {
            h += hi;
            w += wi;
        }
    }
    (w > 0.0 && h > 0.0).then_some(h / w)
}

/// An item's height: as measured, else estimated.
fn est_height(heights: &[Option<f32>], weights: &[f32], ratio: f32, ix: usize) -> f32 {
    heights[ix].unwrap_or_else(|| weights.get(ix).copied().unwrap_or(1.0) * ratio)
}

/// How far down the view's top is and how tall the whole list is, in px,
/// from the items measured and the rest estimated; `None` before any item
/// is measured. The part from the top item down is what the list laid out,
/// so at the very end `above` is exactly `total - view` and a thumb reaches
/// the bottom.
pub(crate) fn extent(
    heights: &[Option<f32>],
    weights: &[f32],
    top: usize,
    offset: f32,
) -> Option<(f32, f32)> {
    let ratio = px_per_weight(heights, weights)?;
    let top = top.min(heights.len());
    let above: f32 = (0..top)
        .map(|i| est_height(heights, weights, ratio, i))
        .sum::<f32>()
        + offset;
    let below: f32 = (top..heights.len())
        .map(|i| est_height(heights, weights, ratio, i))
        .sum::<f32>()
        - offset;
    Some((above, above + below))
}

/// The item and the offset into it `y` px down the list.
pub(crate) fn seek(heights: &[Option<f32>], weights: &[f32], y: f32) -> (usize, f32) {
    let Some(ratio) = px_per_weight(heights, weights) else {
        return (0, 0.0);
    };
    let mut at = 0.0;
    for ix in 0..heights.len() {
        let h = est_height(heights, weights, ratio, ix);
        if y < at + h || ix + 1 == heights.len() {
            return (ix, (y - at).max(0.0));
        }
        at += h;
    }
    (0, 0.0)
}

/// How far through the list is (0 at the top, 1 at the end) and how much of
/// it shows (0–1], for a view `vh` px tall.
pub(crate) fn fraction(
    list: &ListState,
    heights: &[Option<f32>],
    weights: &[f32],
    vh: f32,
) -> (f32, f32) {
    let vh = vh.max(1.0);
    let top = list.logical_scroll_top();
    let Some((above, total)) = extent(heights, weights, top.item_ix, f32::from(top.offset_in_item))
    else {
        return (0.0, 1.0);
    };
    let max = total - vh;
    if max <= 0.5 {
        return (0.0, 1.0);
    }
    ((above / max).clamp(0.0, 1.0), (vh / total).clamp(0.0, 1.0))
}

/// Scroll the list to `f` of the way through (0 = top, 1 = end).
pub(crate) fn scroll_to_fraction(
    list: &ListState,
    heights: &[Option<f32>],
    weights: &[f32],
    vh: f32,
    f: f32,
) {
    let top = list.logical_scroll_top();
    let Some((_, total)) = extent(heights, weights, top.item_ix, f32::from(top.offset_in_item))
    else {
        return;
    };
    // At the very end, past the last item: the list brings its bottom to
    // the view's bottom.
    let (ix, offset) = if f >= 1.0 {
        (heights.len().saturating_sub(1), total)
    } else {
        seek(
            heights,
            weights,
            f.max(0.0) * (total - vh.max(1.0)).max(0.0),
        )
    };
    list.scroll_to(ListOffset {
        item_ix: ix,
        offset_in_item: px(offset),
    });
}

#[cfg(test)]
mod tests {
    use super::{extent, seek};

    #[test]
    fn unmeasured_items_are_estimated_not_zero() {
        // Two items measured at 10 px per weight; three not yet.
        let w = [2.0, 2.0, 2.0, 2.0, 2.0];
        let h = [Some(20.0), Some(20.0), None, None, None];
        let (above, total) = extent(&h, &w, 0, 0.0).unwrap();
        assert_eq!(above, 0.0);
        assert_eq!(total, 100.0);
    }

    #[test]
    fn at_the_end_the_view_top_is_total_minus_view() {
        // Top items never measured (a jump); the last three are, 30 px each,
        // and the view (60 px) ends at the bottom: its top is 30 px into
        // item 2.
        let w = [1.0; 5];
        let h = [None, None, Some(30.0), Some(30.0), Some(30.0)];
        let (above, total) = extent(&h, &w, 2, 30.0).unwrap();
        assert_eq!(total - above, 60.0);
    }

    #[test]
    fn nothing_measured_gives_no_estimate() {
        assert!(extent(&[None, None], &[1.0, 1.0], 0, 0.0).is_none());
    }

    #[test]
    fn seeking_lands_in_the_item_at_that_depth() {
        let w = [1.0; 4];
        let h = [Some(10.0), Some(10.0), None, None];
        assert_eq!(seek(&h, &w, 0.0), (0, 0.0));
        assert_eq!(seek(&h, &w, 25.0), (2, 5.0));
        // Past the end: the last item.
        assert_eq!(seek(&h, &w, 500.0), (3, 470.0));
    }
}
