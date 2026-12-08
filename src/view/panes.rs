//! Panes: the document area divided into columns, each with its own tabs.
//!
//! Every open document is a tab of exactly one pane. A pane shows one of
//! its tabs (`current`); the pane holding `WindowState::active` is the
//! focused one, the one that takes the keyboard. Documents are named by
//! their index into `Application::editors`, like everywhere else.

use crate::view::WindowState;
use crate::view::layout::{MENU_BAR_HEIGHT, STATUS_BAR_HEIGHT};

pub(crate) struct Pane {
    /// The pane's documents, in tab order.
    pub(crate) tabs: Vec<usize>,
    /// The one of them it shows.
    pub(crate) current: usize,
}

/// The panes, left to right. Never empty once the first document exists.
#[derive(Default)]
pub(crate) struct Panes {
    pub(crate) list: Vec<Pane>,
}

impl Panes {
    /// The pane `doc` is a tab of (the first pane if it is in none).
    pub(crate) fn of(&self, doc: usize) -> usize {
        self.list
            .iter()
            .position(|pane| pane.tabs.contains(&doc))
            .unwrap_or(0)
    }

    /// Add `doc` as the last tab of `pane` and show it there.
    pub(crate) fn add(&mut self, pane: usize, doc: usize) {
        if self.list.is_empty() {
            self.list.push(Pane {
                tabs: Vec::new(),
                current: doc,
            });
        }
        let pane = pane.min(self.list.len() - 1);
        self.list[pane].tabs.push(doc);
        self.list[pane].current = doc;
    }

    /// Make `doc` the tab its pane shows.
    pub(crate) fn show(&mut self, doc: usize) {
        let pane = self.of(doc);
        if let Some(pane) = self.list.get_mut(pane) {
            pane.current = doc;
        }
    }

    /// Document `doc` was closed, and every document after it moved down
    /// one index. Its pane shows a neighbouring tab instead; a pane left
    /// without tabs disappears. Returns the document now shown where the
    /// closed one was (as a new index).
    pub(crate) fn remove(&mut self, doc: usize) -> usize {
        let p = self.of(doc);
        if let Some(pane) = self.list.get_mut(p)
            && let Some(at) = pane.tabs.iter().position(|d| *d == doc)
        {
            pane.tabs.remove(at);
            if pane.current == doc
                && let Some(next) = pane.tabs.get(at.min(pane.tabs.len().saturating_sub(1)))
            {
                pane.current = *next;
            }
            if pane.tabs.is_empty() && self.list.len() > 1 {
                self.list.remove(p);
            }
        }
        let moved = |d: &mut usize| {
            if *d > doc {
                *d -= 1;
            }
        };
        for pane in &mut self.list {
            pane.tabs.iter_mut().for_each(moved);
            moved(&mut pane.current);
        }
        self.list
            .get(p.min(self.list.len().saturating_sub(1)))
            .map_or(0, |pane| pane.current)
    }

    /// Move `doc` into a new pane right of its own. Not possible (false)
    /// when it is its pane's only tab: that would leave an empty pane.
    pub(crate) fn split(&mut self, doc: usize) -> bool {
        let p = self.of(doc);
        let Some(pane) = self.list.get_mut(p) else {
            return false;
        };
        let Some(at) = pane.tabs.iter().position(|d| *d == doc) else {
            return false;
        };
        if pane.tabs.len() < 2 {
            return false;
        }
        pane.tabs.remove(at);
        pane.current = pane.tabs[at.min(pane.tabs.len() - 1)];
        self.list.insert(
            p + 1,
            Pane {
                tabs: vec![doc],
                current: doc,
            },
        );
        true
    }

    /// Move `doc` to the pane left (`dir` −1) or right (+1) of its own, as
    /// that pane's last tab. A pane left without tabs disappears. False if
    /// there is no pane on that side.
    pub(crate) fn move_to_neighbor(&mut self, doc: usize, dir: i32) -> bool {
        let p = self.of(doc);
        let target = p as i32 + dir;
        if target < 0 || target as usize >= self.list.len() {
            return false;
        }
        let target = target as usize;
        let Some(at) = self.list[p].tabs.iter().position(|d| *d == doc) else {
            return false;
        };
        let pane = &mut self.list[p];
        pane.tabs.remove(at);
        if let Some(next) = pane.tabs.get(at.min(pane.tabs.len().saturating_sub(1))) {
            pane.current = *next;
        }
        self.list[target].tabs.push(doc);
        self.list[target].current = doc;
        if self.list[p].tabs.is_empty() {
            self.list.remove(p);
        }
        true
    }
}

impl WindowState {
    /// Left edge of the document area: right of the sidebar, when open.
    fn doc_left(&self) -> f32 {
        if self.sidebar_open {
            self.sidebar_width
        } else {
            0.0
        }
    }

    /// The left edge and width of pane `p`: the panes share the document
    /// area equally.
    pub(crate) fn pane_rect(&self, p: usize) -> (f32, f32) {
        let left = self.doc_left();
        let n = self.panes.list.len().max(1);
        // Whole pixels, so neighbouring panes meet exactly.
        let w = ((self.width() - left) / n as f32).floor().max(1.0);
        (left + p as f32 * w, w)
    }

    /// The pane under the point `(x, y)`, tab bar included.
    pub(crate) fn pane_at(&self, x: f32, y: f32) -> Option<usize> {
        if y < MENU_BAR_HEIGHT || y >= self.height() - STATUS_BAR_HEIGHT || x < self.doc_left() {
            return None;
        }
        (0..self.panes.list.len())
            .rev()
            .find(|p| x >= self.pane_rect(*p).0)
    }

    /// The pane that has the keyboard.
    pub(crate) fn focused_pane(&self) -> usize {
        self.panes.of(self.active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(panes: &Panes) -> Vec<(Vec<usize>, usize)> {
        panes
            .list
            .iter()
            .map(|p| (p.tabs.clone(), p.current))
            .collect()
    }

    fn one_pane(docs: usize) -> Panes {
        let mut panes = Panes::default();
        for doc in 0..docs {
            panes.add(0, doc);
        }
        panes
    }

    #[test]
    fn documents_are_added_to_a_pane_and_shown() {
        let mut panes = one_pane(3);
        assert_eq!(layout(&panes), [(vec![0, 1, 2], 2)]);
        panes.show(0);
        assert_eq!(layout(&panes), [(vec![0, 1, 2], 0)]);
        assert_eq!(panes.of(1), 0);
    }

    #[test]
    fn splitting_moves_a_tab_into_a_new_pane() {
        let mut panes = one_pane(3);
        assert!(panes.split(1));
        assert_eq!(layout(&panes), [(vec![0, 2], 2), (vec![1], 1)]);
        assert_eq!(panes.of(1), 1);
        // A pane's only tab cannot be split off.
        assert!(!panes.split(1));
        // The new pane goes right next to the one split.
        assert!(panes.split(0));
        assert_eq!(layout(&panes), [(vec![2], 2), (vec![0], 0), (vec![1], 1)]);
    }

    #[test]
    fn closing_a_document_renumbers_the_rest() {
        let mut panes = one_pane(4);
        panes.split(1); // [0 2 3] [1]
        panes.show(2);
        // Closing the shown tab shows its neighbour; later indices drop.
        assert_eq!(panes.remove(2), 2);
        assert_eq!(layout(&panes), [(vec![0, 2], 2), (vec![1], 1)]);
        // Closing a pane's last tab removes the pane.
        assert_eq!(panes.remove(1), 1);
        assert_eq!(layout(&panes), [(vec![0, 1], 1)]);
        // A tab that is not shown closes without changing what is.
        assert_eq!(panes.remove(0), 0);
        assert_eq!(layout(&panes), [(vec![0], 0)]);
    }

    #[test]
    fn tabs_move_between_neighbouring_panes() {
        let mut panes = one_pane(3);
        panes.split(2); // [0 1] [2]
        assert!(!panes.move_to_neighbor(2, 1)); // nothing to the right
        assert!(panes.move_to_neighbor(0, 1));
        assert_eq!(layout(&panes), [(vec![1], 1), (vec![2, 0], 0)]);
        // Moving a pane's last tab away removes the pane.
        assert!(panes.move_to_neighbor(1, 1));
        assert_eq!(layout(&panes), [(vec![2, 0, 1], 1)]);
        assert!(!panes.move_to_neighbor(1, -1));
    }
}
