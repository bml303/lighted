//! Panes: the document area divided into columns, each with its own tabs.
//!
//! Every open document is a tab of exactly one pane. A pane shows one of
//! its tabs (`current`); the pane holding `WindowState::active` is the
//! focused one, the one that takes the keyboard. Documents are named by
//! their index into `Application::editors`, like everywhere else.

use crate::view::WindowState;
use crate::view::layout::MENU_BAR_HEIGHT;

/// The narrowest a pane is allowed to become by dragging its divider.
pub(crate) const MIN_PANE_WIDTH: f32 = 160.0;
/// How close to a divider the mouse must be to grab it.
const RESIZE_GRIP: f32 = 4.0;

pub(crate) struct Pane {
    /// The pane's documents, in tab order.
    pub(crate) tabs: Vec<usize>,
    /// The one of them it shows.
    pub(crate) current: usize,
    /// Its share of the document area, relative to the other panes.
    pub(crate) weight: f32,
}

impl Pane {
    fn new(tabs: Vec<usize>, current: usize) -> Self {
        Self {
            tabs,
            current,
            weight: 1.0,
        }
    }

    fn relative_weight(&self) -> f32 {
        if self.weight.is_finite() && self.weight > 0.0 {
            self.weight
        } else {
            1.0
        }
    }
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
            self.list.push(Pane::new(Vec::new(), doc));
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
        // Give the new pane the same share as its source. With the default
        // weights, every split therefore keeps all panes equal-sized.
        let mut new_pane = Pane::new(vec![doc], doc);
        new_pane.weight = pane.relative_weight();
        self.list.insert(p + 1, new_pane);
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

    /// Move the view `view` to `target`, inserting it at `at`. For a move
    /// within one pane, `at` is the position after removing `view`; for a
    /// move between panes, it is the position in the destination's current
    /// tab list. An emptied source pane disappears.
    pub(crate) fn move_view(&mut self, view: usize, target: usize, at: usize) -> bool {
        let Some(from) = self.list.iter().position(|pane| pane.tabs.contains(&view)) else {
            return false;
        };
        if target >= self.list.len() {
            return false;
        }
        if from == target {
            let from_at = self.list[from]
                .tabs
                .iter()
                .position(|at| *at == view)
                .unwrap();
            let tab = self.list[from].tabs.remove(from_at);
            let len = self.list[from].tabs.len();
            self.list[from].tabs.insert(at.min(len), tab);
            self.list[from].current = view;
            return true;
        }

        let at_source = self.list[from]
            .tabs
            .iter()
            .position(|at| *at == view)
            .unwrap();
        let tab = self.list[from].tabs.remove(at_source);
        if self.list[from].current == view
            && let Some(next) = self.list[from]
                .tabs
                .get(at_source.min(self.list[from].tabs.len().saturating_sub(1)))
        {
            self.list[from].current = *next;
        }
        // Insert before removing an empty source pane: `target` still has
        // its original index, and removing the source cannot affect the
        // destination's tab list.
        let len = self.list[target].tabs.len();
        self.list[target].tabs.insert(at.min(len), tab);
        self.list[target].current = view;
        if self.list[from].tabs.is_empty() && self.list.len() > 1 {
            self.list.remove(from);
        }
        true
    }

    /// Restore pane weights saved in a session. A list that does not match
    /// the panes is ignored rather than associating a width with the wrong
    /// tabs.
    pub(crate) fn set_weights(&mut self, weights: &[f32]) {
        if weights.len() != self.list.len() {
            return;
        }
        for (pane, weight) in self.list.iter_mut().zip(weights) {
            if weight.is_finite() && *weight > 0.0 {
                pane.weight = *weight;
            }
        }
    }
}

impl WindowState {
    /// Left edge of the document area: right of the sidebar, when open.
    pub(crate) fn doc_left(&self) -> f32 {
        if self.sidebar_open {
            self.sidebar_width
        } else {
            0.0
        }
    }

    /// The left edge and width of pane `p`. Pane weights share the document
    /// area; rounding the cumulative boundaries keeps neighbours exactly
    /// adjacent and makes the last pane reach the window's right edge.
    pub(crate) fn pane_rect(&self, p: usize) -> (f32, f32) {
        let left = self.doc_left();
        let n = self.panes.list.len().max(1);
        let p = p.min(n - 1);
        let available = (self.width() - left).max(1.0);
        let weight = |pane: usize| self.panes.list.get(pane).map_or(1.0, Pane::relative_weight);
        let total: f32 = (0..n).map(weight).sum();
        let total = if total > 0.0 { total } else { n as f32 };
        let before: f32 = (0..p).map(weight).sum();
        let boundary = |at: f32| (left + available * at / total).round();
        let start = if p == 0 { left } else { boundary(before) };
        let end = if p + 1 == n {
            left + available
        } else {
            boundary(before + weight(p))
        };
        (start, (end - start).max(1.0))
    }

    /// The pane under the point `(x, y)`, tab bar included.
    pub(crate) fn pane_at(&self, x: f32, y: f32) -> Option<usize> {
        if y < MENU_BAR_HEIGHT || y >= self.doc_bottom() || x < self.doc_left() || x >= self.width()
        {
            return None;
        }
        (0..self.panes.list.len()).rev().find(|p| {
            let (left, width) = self.pane_rect(*p);
            x >= left && x < left + width
        })
    }

    /// The divider between pane `p` and its right neighbour, if `(x, y)` is
    /// close enough to grab it. The returned index is the left pane.
    pub(crate) fn pane_resize_edge(&self, x: f32, y: f32) -> Option<usize> {
        if self.panes.list.len() < 2
            || y < MENU_BAR_HEIGHT
            || y >= self.doc_bottom()
            || x < self.doc_left()
            || x >= self.width()
        {
            return None;
        }
        (0..self.panes.list.len() - 1).find(|p| (self.pane_rect(p + 1).0 - x).abs() <= RESIZE_GRIP)
    }

    /// Move divider `p` to `x`, resizing only its two adjacent panes. Their
    /// combined weight stays fixed, so every other divider stays put.
    pub(crate) fn resize_pane(&mut self, p: usize, x: f32) {
        if p + 1 >= self.panes.list.len() || !x.is_finite() {
            return;
        }
        let (left, _) = self.pane_rect(p);
        let (right, right_width) = self.pane_rect(p + 1);
        let pair_width = right + right_width - left;
        if pair_width < 2.0 {
            return;
        }
        // If the window is too narrow for the usual minimum, split the
        // pair evenly rather than asking `clamp` for an empty range.
        let minimum = MIN_PANE_WIDTH.min(pair_width / 2.0);
        let width = (x - left).round().clamp(minimum, pair_width - minimum);
        let pair_weight =
            self.panes.list[p].relative_weight() + self.panes.list[p + 1].relative_weight();
        let left_weight = pair_weight * width / pair_width;
        let right_weight = pair_weight - left_weight;
        if left_weight == self.panes.list[p].weight && right_weight == self.panes.list[p + 1].weight
        {
            return;
        }
        self.panes.list[p].weight = left_weight;
        self.panes.list[p + 1].weight = right_weight;
        self.reflow_text();
        self.update_tab_hit_rects();
        self.window.request_redraw();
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

    #[test]
    fn views_move_to_a_chosen_pane_and_position() {
        let mut panes = one_pane(4);
        panes.split(3); // [0 1 2] [3]
        assert!(panes.move_view(0, 1, 0));
        assert_eq!(layout(&panes), [(vec![1, 2], 2), (vec![0, 3], 0)]);
        assert!(panes.move_view(1, 1, 2));
        assert_eq!(layout(&panes), [(vec![2], 2), (vec![0, 3, 1], 1)]);
        // Moving the source's last view removes its pane, including when
        // the destination was to its right.
        assert!(panes.move_view(2, 1, 0));
        assert_eq!(layout(&panes), [(vec![2, 0, 3, 1], 2)]);
        // The same operation reorders within the remaining pane.
        assert!(panes.move_view(0, 0, 2));
        assert_eq!(layout(&panes), [(vec![2, 3, 0, 1], 0)]);
        assert!(!panes.move_view(99, 0, 0));
    }
}
