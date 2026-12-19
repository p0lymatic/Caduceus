//! Horizontal Find reveal for plain Markdown code.
use super::{QUERY_BYTES, ROW_BYTES};
use crate::ui::markdown::CODE_SCROLLER;
use gtk4::{graphene::Point, pango, prelude::*};
use std::ops::Range;

fn ascii_range(text: &str, query: &str, bytes: usize) -> Option<Range<i32>> {
    if query.is_empty()
        || query.len() > QUERY_BYTES
        || !query.bytes().all(|b| matches!(b, b' '..=b'~' | b'\t'))
        || bytes > ROW_BYTES
    {
        return None;
    }
    let source = text.get(..bytes)?;
    if !source
        .bytes()
        .all(|b| matches!(b, b' '..=b'~' | b'\t' | b'\n'))
    {
        return None;
    }
    // Here ASCII case-insensitive search is exactly the same as the Find
    // fold, and each transformed byte corresponds to its one source byte.
    let start = source
        .to_ascii_lowercase()
        .find(&query.to_ascii_lowercase())?;
    Some(i32::try_from(start).ok()?..i32::try_from(start + query.len()).ok()?)
}

fn horizontal_span(
    label: &gtk4::Label,
    viewport: &gtk4::Viewport,
    query: &str,
    bytes: usize,
) -> Option<(f64, f64)> {
    let layout = label.layout();
    // Match only the entire indexed plain code label. Pango's character
    // count must match the indexed byte count for complete ASCII text;
    // check before copying layout text, especially for a capped block.
    if usize::try_from(layout.character_count()).ok()? != bytes
        || layout.is_wrapped()
        || layout.is_ellipsized()
    {
        return None;
    }
    let text = layout.text();
    if text.len() != bytes {
        return None;
    }
    let range = ascii_range(&text, query, bytes)?;
    let (number, _) = layout.index_to_line_x(range.start, false);
    let line = layout.line_readonly(number)?;
    let line_end = line.start_index().checked_add(line.length())?;
    // Require one complete source line within the indexed ASCII prefix.
    // The part beyond the cap could contain other directional/combining
    // text, and a discontinuous Pango range is not safe to guess about.
    if line.resolved_direction() != pango::Direction::Ltr
        || range.start < line.start_index()
        || range.end > line_end
        || usize::try_from(line_end).ok()? > bytes
    {
        return None;
    }
    let ranges = line.x_ranges(range.start, range.end);
    let [left, right] = ranges[..] else {
        return None;
    };
    if right <= left {
        return None;
    }
    let offset = label.layout_offsets().0 as f32;
    let x = |pango_x: i32| {
        let local = Point::new(offset + pango_x as f32 / pango::SCALE as f32, 0.);
        label
            .compute_point(viewport, &local)
            .map(|p| f64::from(p.x()))
    };
    Some((x(left)?, x(right)?))
}

pub(super) fn unwrapped(label: &gtk4::Label) -> bool {
    label.has_css_class("code-content") && !label.wraps()
}

/// A non-code label or ambiguous hit is not a failure; leave its horizontal
/// position alone. Return false only when code viewport geometry needs another frame.
pub(super) fn reveal(label: &gtk4::Label, query: &str, bytes: usize) -> bool {
    if !unwrapped(label) {
        return true;
    }
    // Only the viewport whose one, direct child is the matched code label:
    // never a table, tool, or the transcript's enclosing scroller.
    let Some(viewport) = label.parent().and_downcast::<gtk4::Viewport>() else {
        return true;
    };
    let Some(scroll) = viewport
        .parent()
        .and_downcast::<gtk4::ScrolledWindow>()
        .filter(|s| s.has_css_class(CODE_SCROLLER))
    else {
        return true;
    };
    if viewport.direction() != gtk4::TextDirection::Ltr {
        return true;
    }
    let adjustment = scroll.hadjustment();
    let page = adjustment.page_size();
    if !label.is_mapped() || page <= 0. {
        return false;
    }
    let Some((left, right)) = horizontal_span(label, &viewport, query, bytes) else {
        return true;
    };
    if right <= left || right - left > page || (left >= 0. && right <= page) {
        return true;
    }
    // compute_point reports painted coordinates relative to the scrolled
    // viewport. Add the current value to express them in adjustment space.
    let current = adjustment.value();
    let (left, right) = ((current + left).floor(), (current + right).ceil());
    let (lower, upper) = (adjustment.lower(), adjustment.upper());
    if left < lower - 1. || right > upper + 1. {
        return false; // allow the existing bounded post-allocation retry
    }
    adjustment.clamp_page(left.max(lower), right.min(upper));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_ascii_offsets_keep_tabs_lines_case_and_literal_punctuation() {
        let source = "head\n\tprefix [Far-Hit] then [far-hit]";
        let query = "[fAR-hIT]";
        let span = ascii_range(source, query, source.len()).unwrap();
        assert_eq!(span, 13..22);
        assert_eq!(&source[span.start as usize..span.end as usize], "[Far-Hit]");
        assert_eq!(ascii_range(source, "\tPREFIX", source.len()), Some(5..12));
        assert_eq!(ascii_range(source, query, 21), None);
        assert_eq!(ascii_range(source, query, 22), Some(13..22));
    }

    #[test]
    fn ambiguous_and_out_of_budget_text_have_no_horizontal_source_range() {
        assert_eq!(ascii_range("Straße", "STRASSE", "Straße".len()), None);
        assert_eq!(ascii_range("literal", "líteral", 7), None);
        assert_eq!(ascii_range("é!ASCII", "ascii", 1), None);
        assert_eq!(ascii_range("a\u{202e}b", "a", "a\u{202e}b".len()), None);
        assert_eq!(ascii_range("a\nb", "a\nb", 3), None);
        assert_eq!(ascii_range("a\u{0007}b", "b", 3), None);
        assert_eq!(ascii_range("foo", "", 3), None);
        assert_eq!(ascii_range("foo", "foo", 4), None);
        let source = "a".repeat(ROW_BYTES + 1);
        assert_eq!(ascii_range(&source, "a", source.len()), None);
        assert_eq!(
            ascii_range(&source, &"a".repeat(QUERY_BYTES + 1), ROW_BYTES),
            None
        );
    }
}
