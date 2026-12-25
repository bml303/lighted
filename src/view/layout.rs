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
    /// The part of it that shows: its left edge and width.
    pub(crate) x: f32,
    pub(crate) w: f32,
    /// Where its label starts (left of `x`, for a tab cut off there).
    pub(crate) label_x: f32,
    /// Not all of it shows: it is cut off at the pane's edge.
    pub(crate) cut: bool,
}

/// A tab held by the left mouse button, and where the press started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TabDrag {
    Editor { view: usize, start: (f32, f32) },
    Terminal { index: usize, start: (f32, f32) },
}

impl TabDrag {
    pub(crate) fn start(self) -> (f32, f32) {
        match self {
            TabDrag::Editor { start, .. } | TabDrag::Terminal { start, .. } => start,
        }
    }
}

/// Where a dragged tab would be inserted, and the vertical marker to draw.
/// `to` is the insertion position after removing the dragged tab when it is
/// moving within its current pane or terminal row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TabDropTarget {
    Editor { pane: usize, to: usize, x: f32 },
    Terminal { to: usize, x: f32 },
}

/// The visual state of a drag that has passed the click/drag threshold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TabDragPreview {
    pub(crate) drag: TabDrag,
    pub(crate) target: Option<TabDropTarget>,
}

/// How much of a neighbouring tab shows beside the pane's current one
/// when the tabs do not all fit: enough to click on.
const TAB_PEEK: f32 = 32.0;

/// Where the tabs of a pane `pane_w` wide go, `widths` wide each, in
/// order: for each that shows, its place among them, the left edge and
/// width of the part that shows (from the pane's left edge), where its
/// whole width would start, and whether it is cut off.
///
/// When they do not all fit, the strip is moved so that the `current`
/// one shows whole, with a bit of its neighbours. (They were laid out
/// from the pane's left edge whatever tab was showing: those past the
/// right edge could not be reached with the mouse, nor seen.)
pub(crate) fn tab_strip(
    widths: &[f32],
    current: Option<usize>,
    pane_w: f32,
) -> Vec<(usize, f32, f32, f32, bool)> {
    let mut starts = Vec::with_capacity(widths.len());
    let mut total = 0.0;
    for width in widths {
        starts.push(total);
        total += width;
    }
    let mut offset: f32 = 0.0;
    if let Some(current) = current.filter(|c| *c < widths.len() && total > pane_w) {
        let after = if current + 1 < widths.len() {
            TAB_PEEK
        } else {
            0.0
        };
        let before = if current > 0 { TAB_PEEK } else { 0.0 };
        offset = (starts[current] + widths[current] + after - pane_w)
            .min(total - pane_w)
            // (Its start, whatever else: a tab may be wider than the pane.)
            .min(starts[current] - before)
            .max(0.0);
    }
    let mut placed = Vec::new();
    for (place, (&start, &width)) in starts.iter().zip(widths).enumerate() {
        let whole = start - offset;
        let (left, right) = (whole.max(0.0), (whole + width).min(pane_w));
        if right - left <= 0.0 {
            continue;
        }
        placed.push((place, left, right - left, whole, right - left < width - 0.5));
    }
    placed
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
    fn the_current_tab_shows_when_the_tabs_do_not_fit() {
        let widths = [100.0; 5];
        let shown = |current, pane_w| -> Vec<(usize, f32, f32, bool)> {
            tab_strip(&widths, Some(current), pane_w)
                .into_iter()
                .map(|(place, x, w, _, cut)| (place, x, w, cut))
                .collect()
        };
        // They all fit: from the left edge, whole.
        let all = shown(4, 500.0);
        assert_eq!(all.len(), 5);
        assert!(
            all.iter()
                .all(|&(place, x, w, cut)| x == place as f32 * 100.0 && w == 100.0 && !cut)
        );

        // They do not, and the first is current: as before, the third
        // cut off at the edge. (Its end is not where its × is.)
        assert_eq!(
            shown(0, 250.0),
            [
                (0, 0.0, 100.0, false),
                (1, 100.0, 100.0, false),
                (2, 200.0, 50.0, true)
            ]
        );
        // The fourth is current: it shows whole, with a bit of the
        // fifth to click on, and of the tabs before it what there is
        // room for. (It was past the edge: not seen, not reached.)
        assert_eq!(
            shown(3, 250.0),
            [
                (1, 0.0, 18.0, true),
                (2, 18.0, 100.0, false),
                (3, 118.0, 100.0, false),
                (4, 218.0, 32.0, true)
            ]
        );
        // The last: up to the edge.
        assert_eq!(
            shown(4, 250.0),
            [
                (2, 0.0, 50.0, true),
                (3, 50.0, 100.0, false),
                (4, 150.0, 100.0, false)
            ]
        );
        // A label starts where its tab would, cut off or not.
        assert_eq!(tab_strip(&widths, Some(4), 250.0)[0].3, -50.0);
        // A tab wider than the pane shows from its start.
        let wide = tab_strip(&[100.0, 400.0, 100.0], Some(1), 250.0);
        let current = wide.iter().find(|tab| tab.0 == 1).unwrap();
        assert_eq!((current.1, current.3, current.4), (32.0, 32.0, true));
        // No tabs, no pane: nothing, and no panic.
        assert!(tab_strip(&[], None, 250.0).is_empty());
        assert!(tab_strip(&widths, Some(9), 0.0).is_empty());
    }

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
