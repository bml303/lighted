//! Showing a Markdown preview: the styled lines `markdown::render` lays
//! out, turned into fonts, sizes and colors. A preview is an ordinary view
//! (it scrolls, its text can be selected and searched), except that its
//! text buffer is built here instead of from a highlighter.

use glyphon::cosmic_text::{AttrsList, BufferLine, LineEnding, Style as FontStyle, Weight};
use glyphon::{Attrs, Color, Family, Metrics, Shaping};

use crate::editor::Editor;
use crate::markdown::{Line, Tone};
use crate::theme::{Rgb, Theme};
use crate::view::WindowState;
use crate::view::doc::mark_changed;
use crate::view::layout::MenuRect;

/// Space left of a preview's text, where a document has line numbers.
const PREVIEW_MARGIN: f32 = 12.0;

/// `a` mixed toward `b`: 0.0 is all `a`, 1.0 all `b`.
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let channel = |a: u8, b: u8| (a as f32 * (1.0 - t) + b as f32 * t) as u8;
    (channel(a.0, b.0), channel(a.1, b.1), channel(a.2, b.2))
}

/// One preview line as a cosmic-text line: prose in a proportional font,
/// code in the monospace one, headings bigger.
pub(crate) fn preview_line(
    line: &Line,
    theme: &Theme,
    font_size: f32,
    line_height: f32,
) -> BufferLine {
    let color = |rgb: Rgb| Color::rgb(rgb.0, rgb.1, rgb.2);
    let base = Attrs::new()
        .family(Family::SansSerif)
        .color(color(theme.foreground));
    let mut attrs = AttrsList::new(&base);
    for (range, style) in &line.spans {
        let mut span = base.clone();
        if style.mono {
            span = span.family(Family::Monospace);
        }
        if style.bold {
            span = span.weight(Weight::BOLD);
        }
        if style.italic {
            span = span.style(FontStyle::Italic);
        }
        if style.scale != 1.0 {
            span = span.metrics(Metrics::new(
                (font_size * style.scale).round(),
                (line_height * style.scale).round(),
            ));
        }
        span = span.color(color(match style.tone {
            Tone::Text => theme.foreground,
            Tone::Dim => mix(theme.foreground, theme.background, 0.5),
            Tone::Link => theme.info,
            Tone::Code => theme.syntax.get("string").copied().unwrap_or(theme.warning),
            Tone::Syntax(rgb) => rgb,
        }));
        attrs.add_span(range.clone(), &span);
    }
    BufferLine::new(&line.text, LineEnding::default(), attrs, Shaping::Advanced)
}

impl WindowState {
    /// Make view `idx` show `lines`, which must be the text `editor` now
    /// holds, line for line. The scroll position stays.
    pub(crate) fn set_preview(&mut self, idx: usize, lines: &[Line], editor: &Editor) {
        debug_assert_eq!(lines.len(), editor.lines().len());
        let (font_size, line_height) = (self.font_size, self.line_height);
        let pane = self.panes.of(idx);
        // (Previews have no minimap.)
        let width = self.text_width_in(pane, PREVIEW_MARGIN) + self.minimap_width(pane);
        let view = &mut self.views[idx];
        view.text_buffer.lines = lines
            .iter()
            .map(|line| preview_line(line, &self.theme, font_size, line_height))
            .collect();
        mark_changed(&mut view.text_buffer);
        view.revision = editor.revision();
        view.preview_code = Some(lines.iter().map(|line| line.code).collect());
        // No line numbers: just a margin.
        view.line_number_digits = 0;
        view.line_number_width = PREVIEW_MARGIN;
        let height = self.text_viewport_height();
        let view = &mut self.views[idx];
        view.text_buffer.set_wrap(glyphon::Wrap::WordOrGlyph);
        view.text_buffer.set_size(Some(width), Some(height));
        view.text_buffer
            .shape_until_scroll(&mut self.font_system, false);
        self.update_scroll_range(idx);
        self.window.request_redraw();
    }

    /// The backgrounds of the code blocks visible in preview `idx`: one
    /// rectangle per row, as wide as the text area.
    pub(crate) fn preview_code_rects(&self, idx: usize) -> Vec<MenuRect> {
        let view = &self.views[idx];
        let Some(code) = view.preview_code.as_ref() else {
            return Vec::new();
        };
        let (ox, oy) = self.text_origin_of(idx);
        let pane = self.panes.of(idx);
        let width = self.text_width_in(pane, view.line_number_width) + self.minimap_width(pane);
        view.text_buffer
            .layout_runs()
            .filter(|run| code.get(run.line_i).copied().unwrap_or(false))
            .map(|run| (ox - 4.0, oy + run.line_top, width + 4.0, run.line_height))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyphon::{Buffer, FontSystem};

    #[test]
    fn a_preview_lays_out_with_bigger_headings() {
        let theme = Theme::default();
        let source = "# Title\n\nSome *prose* with `code`.\n\n```\nlet x = 1;\n```\n";
        let lines = crate::markdown::render(source, &mut |_, _| Vec::new());
        let mut font_system = FontSystem::new();
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(16.0, 20.0));
        buffer.set_size(Some(400.0), Some(600.0));
        buffer.lines = lines
            .iter()
            .map(|line| preview_line(line, &theme, 16.0, 20.0))
            .collect();
        mark_changed(&mut buffer);
        buffer.shape_until_scroll(&mut font_system, false);

        let heights: Vec<(usize, f32)> = buffer
            .layout_runs()
            .map(|run| (run.line_i, run.line_height))
            .collect();
        // One row per line, the heading's taller than the prose's.
        assert_eq!(heights.len(), lines.len());
        assert!(heights[0].1 > heights[2].1, "{heights:?}");
        assert_eq!(heights[2].1, 20.0);
    }
}
