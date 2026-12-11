//! Layout constants (sizes of the chrome, in physical pixels) and the pure
//! scrollbar geometry functions.

/// Gap between the line-number column and the document text, in physical
/// pixels. The git change bar lives inside this gap.
pub(crate) const LINE_NUMBER_GAP: f32 = 18.0;

/// The line-number column is always at least this many digits wide, so the
/// text doesn't shift when a short file grows past 9 lines.
pub(crate) const LINE_NUMBER_MIN_DIGITS: usize = 3;

/// Document font size, in physical pixels: the default and the zoom range.
pub(crate) const DEFAULT_FONT_SIZE: f32 = 16.0;
pub(crate) const MIN_FONT_SIZE: f32 = 8.0;
pub(crate) const MAX_FONT_SIZE: f32 = 40.0;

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
/// The narrowest the sidebar can be dragged.
pub(crate) const SIDEBAR_MIN_WIDTH: f32 = 100.0;

/// Font size for sidebar entries.
pub(crate) const SIDEBAR_FONT: f32 = 14.0;

/// Row height for sidebar entries (also the hit-test granularity).
pub(crate) const SIDEBAR_LINE_HEIGHT: f32 = 20.0;

/// Height of the bottom status bar (diagnostic message), physical pixels.
pub(crate) const STATUS_BAR_HEIGHT: f32 = 24.0;

/// Height of the main menu bar (File / View), logical pixels. On a Mac,
/// where the menus are in the screen's menu bar, it is the strip under
/// the transparent title bar, as high as the Mac's own title bar.
#[cfg(not(target_os = "macos"))]
pub(crate) const MENU_BAR_HEIGHT: f32 = 26.0;
#[cfg(target_os = "macos")]
pub(crate) const MENU_BAR_HEIGHT: f32 = 28.0;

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

/// Number of text rows fully visible in a viewport of `viewport_h` pixels.
pub(crate) fn visible_rows(viewport_h: f32, line_height: f32) -> usize {
    if line_height <= 0.0 {
        return 1;
    }
    (viewport_h / line_height).floor().max(1.0) as usize
}

/// The largest scroll position (document line at the top of the viewport)
/// that still fills the viewport: the first line of the last page.
///
/// A wrapped line takes several rows, so this cannot be computed from the
/// line count alone. `rows_from_end` yields the row count of each document
/// line, last line first; lines are taken from the end until `visible` rows
/// are used up. Only the tail of the document is ever inspected.
///
/// Returns 0 when the whole document fits.
pub(crate) fn max_scroll_line(
    rows_from_end: impl Iterator<Item = usize>,
    n_lines: usize,
    visible: usize,
) -> usize {
    let mut used = 0;
    let mut first = n_lines; // first line of the last page (exclusive so far)
    for rows in rows_from_end {
        if used + rows > visible {
            // This line no longer fits. If nothing fit at all (the last
            // line alone is taller than the viewport), it still goes on top.
            return first.min(n_lines.saturating_sub(1));
        }
        used += rows;
        first -= 1;
        if first == 0 {
            break;
        }
    }
    0
}

/// Compute the vertical scrollbar thumb from document geometry.
///
/// Pure function (no wgpu / cosmic-text state) so it is unit-testable.
///
/// * `track_h` — height of the scrollbar track, in physical pixels.
/// * `n_lines` — total lines in the document.
/// * `max_scroll` — the largest scroll line (see [`max_scroll_line`]).
/// * `scroll_line` — the 0-based line currently at the top of the viewport.
///
/// Returns `Some((thumb_y, thumb_h))` as offsets within the track, or `None`
/// when the document fits entirely and no scrollbar is needed. The thumb
/// height is proportional to the visible fraction (the share of lines on
/// the last page), clamped to a minimum so long documents stay grabbable;
/// `thumb_y` maps the scroll position linearly onto the track, so the thumb
/// reaches the bottom exactly when the document's end is in view.
pub(crate) fn scrollbar_thumb(
    track_h: f32,
    n_lines: usize,
    max_scroll: usize,
    scroll_line: usize,
) -> Option<(f32, f32)> {
    if track_h <= 0.0 || max_scroll == 0 || n_lines == 0 {
        return None;
    }
    let thumb_h = thumb_height(track_h, n_lines, max_scroll);
    let travel = track_h - thumb_h;
    let scroll_line = scroll_line.min(max_scroll);
    Some((travel * scroll_line as f32 / max_scroll as f32, thumb_h))
}

/// Thumb height ∝ the visible fraction, with a floor so it stays grabbable.
fn thumb_height(track_h: f32, n_lines: usize, max_scroll: usize) -> f32 {
    let on_last_page = n_lines.saturating_sub(max_scroll);
    let frac = on_last_page as f32 / n_lines as f32;
    (track_h * frac).max(SCROLLBAR_MIN_THUMB).min(track_h)
}

/// Inverse of [`scrollbar_thumb`]: map a thumb offset within the track back
/// to the scroll line it represents. Used when dragging the thumb or
/// clicking the track. Returns `None` when the document needs no scrollbar.
pub(crate) fn scroll_line_for_thumb_y(
    track_h: f32,
    n_lines: usize,
    max_scroll: usize,
    thumb_y: f32,
) -> Option<usize> {
    if track_h <= 0.0 || max_scroll == 0 || n_lines == 0 {
        return None;
    }
    let travel = track_h - thumb_height(track_h, n_lines, max_scroll);
    if travel <= 0.0 {
        return Some(0);
    }
    let frac = (thumb_y / travel).clamp(0.0, 1.0);
    Some((frac * max_scroll as f32).round() as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_scroll_without_wrapping_is_lines_minus_visible() {
        // 400 single-row lines, 40 rows visible: last page starts at 360.
        assert_eq!(max_scroll_line(std::iter::repeat(1), 400, 40), 360);
        // Fits entirely (with room to spare, and exactly).
        assert_eq!(max_scroll_line(std::iter::repeat(1), 5, 40), 0);
        assert_eq!(max_scroll_line(std::iter::repeat(1), 40, 40), 0);
        assert_eq!(max_scroll_line(std::iter::repeat(1), 41, 40), 1);
    }

    #[test]
    fn max_scroll_accounts_for_wrapped_lines() {
        // 100 lines, 10 rows visible, and the last 4 lines wrap to 3 rows
        // each: only 3 of them (9 rows) fit, so the last page starts at 97
        // — not at 90, which would leave the end below the viewport.
        let rows = [3usize, 3, 3, 3].into_iter().chain(std::iter::repeat(1));
        assert_eq!(max_scroll_line(rows, 100, 10), 97);
        // A last line taller than the viewport still gets shown on top.
        assert_eq!(
            max_scroll_line([50usize].into_iter().chain(std::iter::repeat(1)), 100, 10),
            99
        );
    }

    #[test]
    fn scrollbar_hidden_when_document_fits() {
        assert!(scrollbar_thumb(100.0, 5, 0, 0).is_none());
        assert!(scroll_line_for_thumb_y(100.0, 5, 0, 0.0).is_none());
    }

    #[test]
    fn scrollbar_thumb_proportions_and_range() {
        // 800px track; 400 lines, last page starts at 360 (40 visible).
        // Thumb = 800 * 40/400 = 80px; travel = 720.
        let (y0, h) = scrollbar_thumb(800.0, 400, 360, 0).unwrap();
        assert_eq!(h, 80.0);
        assert_eq!(y0, 0.0);
        // End of the document: thumb sits at the end of the track.
        let (y1, _) = scrollbar_thumb(800.0, 400, 360, 360).unwrap();
        assert_eq!(y1, 720.0);
        // Middle.
        let (ym, _) = scrollbar_thumb(800.0, 400, 360, 180).unwrap();
        assert_eq!(ym, 360.0);
        // A scroll line past the maximum is clamped.
        let (yc, _) = scrollbar_thumb(800.0, 400, 360, 9999).unwrap();
        assert_eq!(yc, 720.0);
    }

    #[test]
    fn scrollbar_thumb_has_minimum_height() {
        // Tiny visible fraction: the thumb never shrinks below the floor.
        let (_, h) = scrollbar_thumb(800.0, 100_000, 99_960, 0).unwrap();
        assert_eq!(h, SCROLLBAR_MIN_THUMB);
    }

    #[test]
    fn scrollbar_inverse_roundtrips() {
        // Dragging the thumb to any offset maps back to a scroll line, and
        // re-projecting that line lands on the same spot (within rounding).
        let (th, n, max) = (800.0, 400usize, 360usize);
        for &ty in &[0.0, 100.0, 360.0, 720.0] {
            let line = scroll_line_for_thumb_y(th, n, max, ty).unwrap();
            let (y2, _) = scrollbar_thumb(th, n, max, line).unwrap();
            assert!(
                (y2 - ty).abs() < 2.5,
                "roundtrip failed at {ty}: line {line} -> {y2}"
            );
        }
    }

    #[test]
    fn scrollbar_inverse_clamps() {
        assert_eq!(scroll_line_for_thumb_y(800.0, 400, 360, -50.0), Some(0));
        assert_eq!(scroll_line_for_thumb_y(800.0, 400, 360, 5000.0), Some(360));
    }
}
