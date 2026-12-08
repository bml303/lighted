//! Layout constants (sizes of the chrome, in physical pixels) and the pure
//! scrollbar geometry functions.

/// Gap between the line-number column and the document text, in physical
/// pixels. The git change bar lives inside this gap.
pub(crate) const LINE_NUMBER_GAP: f32 = 18.0;

/// The line-number column is always at least this many digits wide, so the
/// text doesn't shift when a short file grows past 9 lines.
pub(crate) const LINE_NUMBER_MIN_DIGITS: usize = 3;

/// Width of the cursor bar, in physical pixels.
pub(crate) const CURSOR_WIDTH: f32 = 3.0;

/// Height of the tab bar, in physical pixels.
pub(crate) const TAB_BAR_HEIGHT: f32 = 28.0;

/// Horizontal padding inside a tab.
pub(crate) const TAB_PADDING_X: f32 = 10.0;

/// Width of the close (×) hit zone at the right edge of a tab: the right
/// padding plus the × glyph and a little slack to its left.
pub(crate) const CLOSE_ZONE: f32 = 26.0;

/// Font size for tab labels.
pub(crate) const TAB_LABEL_FONT: f32 = 13.0;

/// Width of the file-tree sidebar, in physical pixels.
pub(crate) const SIDEBAR_WIDTH: f32 = 220.0;

/// Font size for sidebar entries.
pub(crate) const SIDEBAR_FONT: f32 = 14.0;

/// Row height for sidebar entries (also the hit-test granularity).
pub(crate) const SIDEBAR_LINE_HEIGHT: f32 = 20.0;

/// Height of the bottom status bar (diagnostic message), physical pixels.
pub(crate) const STATUS_BAR_HEIGHT: f32 = 24.0;

/// Height of the main menu bar (File / View), physical pixels.
pub(crate) const MENU_BAR_HEIGHT: f32 = 26.0;

/// Font size for menu titles and dropdown items.
pub(crate) const MENU_FONT: f32 = 13.0;

/// Horizontal padding inside a menu title / dropdown item.
pub(crate) const MENU_PADDING_X: f32 = 10.0;

/// Row height of a dropdown item.
pub(crate) const MENU_ROW_HEIGHT: f32 = 22.0;

/// Total top chrome (menu bar + tab bar); document/sidebar start below it.
pub(crate) const TOP_BAR_HEIGHT: f32 = MENU_BAR_HEIGHT + TAB_BAR_HEIGHT;

/// Width of the scrollbar column at the right edge of the document area,
/// in physical pixels (VSCode's default is 14).
pub(crate) const SCROLLBAR_WIDTH: f32 = 14.0;

/// Minimum scrollbar thumb height, in physical pixels: even a very long
/// document keeps a grabbable handle.
pub(crate) const SCROLLBAR_MIN_THUMB: f32 = 28.0;

/// A clickable tab in the tab bar (recomputed each render for hit-testing).
#[derive(Copy, Clone)]
pub(crate) struct TabHit {
    pub(crate) index: usize,
    pub(crate) x: f32,
    pub(crate) w: f32,
}

/// A screen-space rectangle `(x, y, width, height)` in physical pixels.
pub(crate) type MenuRect = (f32, f32, f32, f32);

/// Number of text lines fully visible in a viewport of `viewport_h` pixels.
pub(crate) fn visible_lines(viewport_h: f32, line_height: f32) -> usize {
    (viewport_h / line_height).floor().max(1.0) as usize
}

/// Compute the vertical scrollbar thumb rectangle from document geometry.
///
/// Pure function (no wgpu / cosmic-text state) so it is unit-testable.
///
/// * `viewport_h` — height of the visible document area, in physical pixels.
/// * `line_height` — height of one text line, in physical pixels.
/// * `n_lines` — total lines in the document.
/// * `scroll_line` — the 0-based line currently at the top of the viewport.
///
/// Returns `Some((thumb_y, thumb_h))` as offsets within the scrollbar track
/// (which spans the document viewport), or `None` when the document fits
/// entirely and no scrollbar is needed. The thumb height is proportional to
/// the visible fraction, clamped to a minimum so long documents stay
/// grabbable; `thumb_y` maps the scroll position linearly onto the track.
pub(crate) fn scrollbar_thumb(
    viewport_h: f32,
    line_height: f32,
    n_lines: usize,
    scroll_line: usize,
) -> Option<(f32, f32)> {
    if line_height <= 0.0 || viewport_h <= 0.0 {
        return None;
    }
    let visible = visible_lines(viewport_h, line_height);
    // Document fits: nothing to scroll, no scrollbar.
    if n_lines <= visible {
        return None;
    }
    // Thumb height ∝ visible fraction, with a floor so it stays grabbable.
    let frac = visible as f32 / n_lines as f32;
    let thumb_h = (viewport_h * frac).max(SCROLLBAR_MIN_THUMB).min(viewport_h);
    // How far the thumb can travel within the track.
    let travel = viewport_h - thumb_h;
    // The maximum scroll line is "total minus visible" (last page).
    let max_scroll = n_lines.saturating_sub(visible);
    let scroll_line = scroll_line.min(max_scroll);
    // Linear map of scroll position onto the track.
    let thumb_y = if max_scroll == 0 {
        0.0
    } else {
        travel * scroll_line as f32 / max_scroll as f32
    };
    Some((thumb_y, thumb_h))
}

/// Inverse of [`scrollbar_thumb`]: map a thumb offset within the track back
/// to the document line it represents. Used when dragging the thumb or
/// clicking the track. Returns `None` when the document needs no scrollbar.
pub(crate) fn scroll_line_for_thumb_y(
    viewport_h: f32,
    line_height: f32,
    n_lines: usize,
    thumb_y: f32,
) -> Option<usize> {
    if line_height <= 0.0 || viewport_h <= 0.0 {
        return None;
    }
    let visible = visible_lines(viewport_h, line_height);
    if n_lines <= visible {
        return None;
    }
    let frac = visible as f32 / n_lines as f32;
    let thumb_h = (viewport_h * frac).max(SCROLLBAR_MIN_THUMB).min(viewport_h);
    let travel = viewport_h - thumb_h;
    let max_scroll = n_lines.saturating_sub(visible);
    if travel <= 0.0 || max_scroll == 0 {
        return Some(0);
    }
    let frac = (thumb_y / travel).clamp(0.0, 1.0);
    Some((frac * max_scroll as f32).round() as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_hidden_when_document_fits() {
        // 100px viewport, 20px lines -> 5 visible lines; up to 5 fit.
        assert!(scrollbar_thumb(100.0, 20.0, 5, 0).is_none());
        assert!(scrollbar_thumb(100.0, 20.0, 1, 0).is_none());
    }

    #[test]
    fn scrollbar_thumb_proportions_and_range() {
        // 800px viewport, 20px lines -> 40 visible; 400 lines total.
        // Thumb = 800 * 40/400 = 80px; travel = 720; max_scroll = 360.
        let (y0, h) = scrollbar_thumb(800.0, 20.0, 400, 0).unwrap();
        assert_eq!(h, 80.0);
        assert_eq!(y0, 0.0);
        // Bottom of the document: thumb sits at the end of the track.
        let (y1, _) = scrollbar_thumb(800.0, 20.0, 400, 360).unwrap();
        assert_eq!(y1, 720.0);
        // Middle.
        let (ym, _) = scrollbar_thumb(800.0, 20.0, 400, 180).unwrap();
        assert_eq!(ym, 360.0);
        // A scroll line past the maximum is clamped.
        let (yc, _) = scrollbar_thumb(800.0, 20.0, 400, 9999).unwrap();
        assert_eq!(yc, 720.0);
    }

    #[test]
    fn scrollbar_thumb_has_minimum_height() {
        // Tiny visible fraction: the thumb never shrinks below the floor.
        let (_, h) = scrollbar_thumb(800.0, 20.0, 100_000, 0).unwrap();
        assert_eq!(h, SCROLLBAR_MIN_THUMB);
    }

    #[test]
    fn scrollbar_inverse_roundtrips() {
        // Dragging the thumb to any offset maps back to a scroll line, and
        // re-projecting that line lands on the same spot (within rounding).
        let (vh, lh, n) = (800.0, 20.0, 400usize);
        for &ty in &[0.0, 100.0, 360.0, 720.0] {
            let line = scroll_line_for_thumb_y(vh, lh, n, ty).unwrap();
            let (y2, _) = scrollbar_thumb(vh, lh, n, line).unwrap();
            assert!(
                (y2 - ty).abs() < 2.5,
                "roundtrip failed at {ty}: line {line} -> {y2}"
            );
        }
    }

    #[test]
    fn scrollbar_inverse_clamps_and_none_when_fits() {
        assert_eq!(scroll_line_for_thumb_y(800.0, 20.0, 400, -50.0), Some(0));
        assert_eq!(scroll_line_for_thumb_y(800.0, 20.0, 400, 5000.0), Some(360));
        assert!(scroll_line_for_thumb_y(800.0, 20.0, 5, 0.0).is_none());
    }
}
