//! The file-tree sidebar: listing a directory and hit-testing its rows.

use glyphon::{Attrs, Buffer, Color, Family, Metrics, Shaping};

use crate::editor::PADDING;
use crate::git;
use crate::view::WindowState;
use crate::view::layout::{SIDEBAR_FONT, SIDEBAR_LINE_HEIGHT, SIDEBAR_WIDTH, TOP_BAR_HEIGHT};
use crate::view::style::rgb;

/// One row in the file-tree sidebar.
#[derive(Clone)]
pub(crate) struct SidebarEntry {
    pub(crate) name: String,
    pub(crate) path: std::path::PathBuf,
    pub(crate) is_dir: bool,
}

impl WindowState {
    /// Which sidebar row (if any) is at screen y? Rows are SIDEBAR_LINE_HEIGHT
    /// tall, starting just below the top chrome (menu + tab bars).
    pub(crate) fn sidebar_row_at(&self, y: f32) -> Option<usize> {
        if !self.sidebar_open {
            return None;
        }
        let rel = y - TOP_BAR_HEIGHT - PADDING;
        if rel < 0.0 {
            return None;
        }
        let row = (rel / SIDEBAR_LINE_HEIGHT) as usize;
        if row < self.sidebar_entries.len() {
            Some(row)
        } else {
            None
        }
    }

    /// (Re)list `sidebar_root` in the sidebar: read the directory, sort
    /// (dirs first, ".." leading), and re-shape the sidebar text buffer.
    pub(crate) fn rebuild_sidebar(&mut self) {
        let mut entries: Vec<SidebarEntry> = Vec::new();
        if let Some(root) = self.sidebar_root.as_ref() {
            if let Some(parent) = root.parent() {
                entries.push(SidebarEntry {
                    name: "..".to_string(),
                    path: parent.to_path_buf(),
                    is_dir: true,
                });
            }
            if let Ok(rd) = std::fs::read_dir(root) {
                for entry in rd.flatten() {
                    let path = entry.path();
                    entries.push(SidebarEntry {
                        name: entry.file_name().to_string_lossy().to_string(),
                        is_dir: path.is_dir(),
                        path,
                    });
                }
            }
        }
        // Sort: ".." first, then directories, then files; case-insensitive by name.
        let rank = |e: &SidebarEntry| {
            if e.name == ".." {
                0
            } else if e.is_dir {
                1
            } else {
                2
            }
        };
        entries.sort_by(|a, b| {
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        self.sidebar_entries = entries;

        // Rebuild the shaped text buffer: one line per entry, colored by
        // git state (Phase 3e), using the theme's VCS colors:
        // untracked = created (green), modified/added/renamed = modified,
        // clean = foreground.
        let statuses = self
            .sidebar_root
            .as_ref()
            .and_then(|root| git::repo_root(root))
            .map(|root| {
                let map = git::statuses(&root);
                (root, map)
            });
        let entry_state = |e: &SidebarEntry| -> Option<git::FileState> {
            let (root, map) = statuses.as_ref()?;
            let rel = e.path.strip_prefix(root).ok()?;
            map.get(rel.to_string_lossy().as_ref()).copied()
        };
        let fg = self.theme.foreground;
        let base = Attrs::new()
            .family(Family::Monospace)
            .color(Color::rgb(fg.0, fg.1, fg.2));
        let mut buf = Buffer::new(
            &mut self.font_system,
            Metrics::new(SIDEBAR_FONT, SIDEBAR_LINE_HEIGHT),
        );
        buf.set_size(Some(SIDEBAR_WIDTH - 2.0 * PADDING), None);
        let mut spans: Vec<(&str, Attrs)> = Vec::new();
        for (i, e) in self.sidebar_entries.iter().enumerate() {
            let color = match entry_state(e) {
                Some(git::FileState::Untracked) => rgb(self.theme.created),
                Some(git::FileState::Modified)
                | Some(git::FileState::Added)
                | Some(git::FileState::Renamed) => rgb(self.theme.modified),
                _ => rgb(self.theme.foreground),
            };
            spans.push((e.name.as_str(), base.clone().color(color)));
            if i + 1 < self.sidebar_entries.len() {
                spans.push(("\n", base.clone()));
            }
        }
        buf.set_rich_text(spans, &base, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);
        self.sidebar_buffer = buf;
    }
}
