//! What is tested of the whole app, through its keys and clicks (see
//! `drive`). Each scenario is a test of `cargo test`, where the app has no
//! window, and a step of the self-test (`lighted --self-test`, see
//! `selftest`), where it has one. Each of the bugs fixed here has one that
//! failed before the fix.
//!
//! ```ignore
//! let mut t = D::open(&[("src/main.rs", "fn main() {}\n")]);
//! t.click_tree("src");
//! t.click_tree("main.rs");
//! t.type_text("x");
//! t.press("primary-s");
//! assert_eq!(t.disk("src/main.rs"), "xfn main() {}\n");
//! ```

use serde_json::{Value, json};
use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, NamedKey, PhysicalKey};

use crate::app::drive::Drive;
use crate::app::toy_server;
use crate::command::Command;
use crate::editor::PADDING;
use crate::key::KeyPress;
use crate::mcp::socket;
use crate::view::layout::{
    MENU_BAR_HEIGHT, SIDEBAR_LINE_HEIGHT, TAB_BAR_HEIGHT, TOP_BAR_HEIGHT, TabDrag, TabDropTarget,
};
use crate::view::palette::PaletteMode;
use crate::view::panes::MIN_PANE_WIDTH;

/// The scenarios: a list of them for the self-test (`all`), and a test of
/// each. (One that is not named here is dead code, which the compiler says.)
macro_rules! scenarios {
    ($($name:ident),* $(,)?) => {
        #[cfg(feature = "self-test")]
        pub(crate) fn all<D: Drive>() -> Vec<(&'static str, fn())> {
            vec![$((stringify!($name), $name::<D> as fn())),*]
        }

        #[cfg(test)]
        mod tests {
            $(
                #[test]
                fn $name() {
                    super::$name::<crate::app::testkit::TestApp>();
                }
            )*
        }
    };
}

scenarios! {
    typing_into_a_file_and_saving_it,
    escape_and_the_numpads_enter_type_no_control_characters,
    a_shortcut_does_not_answer_the_unsaved_changes_question,
    backspace_after_typing_into_a_file_from_the_tree_is_the_documents,
    a_click_on_a_tab_cut_off_shows_it,
    editor_tabs_can_be_reordered_by_dragging,
    editor_tabs_can_move_between_panes_by_dragging,
    numbered_tabs_follow_visible_order,
    pane_dividers_can_be_resized,
    pane_divider_resizing_preserves_other_dividers,
    find_in_files_with_a_long_selection_is_drawn,
    a_file_changed_by_another_program_is_read_again,
    a_new_document_is_saved_where_the_dialog_says,
    undo_and_redo_go_through_the_changes,
    cut_copy_and_paste_within_and_between_documents,
    a_document_in_two_panes_is_one_document,
    tabs_move_between_panes,
    find_steps_through_the_matches,
    replace_one_match_after_the_other_and_all_at_once,
    the_find_bar_stays_open_beside_the_documents,
    preedit_follows_the_focused_input,
    several_cursors_type_delete_and_paste_together,
    the_occurrences_of_a_word_are_selected_and_replaced,
    words_and_lines_are_gone_through_and_deleted,
    lines_are_moved_and_commented_out,
    the_file_tree_is_gone_through_with_the_keyboard,
    tabs_are_gone_through_opened_and_closed,
    files_are_made_renamed_and_deleted,
    files_can_be_dropped_into_the_file_tree,
    a_drop_over_a_taken_name_asks_before_replacing,
    files_are_opened_and_saved_under_other_names,
    a_file_is_found_by_its_name,
    a_folder_left_comes_back_with_its_tabs,
    a_shell_runs_in_the_terminal_beside_the_document,
    terminals_are_tabs_of_the_panel,
    terminal_tabs_can_be_reordered_by_dragging,
    links_in_the_terminal_are_opened_by_a_click_with_the_key,
    blocks_are_folded_and_open_where_they_are_needed,
    the_window_is_zoomed_and_clicks_still_hit,
    changes_are_gone_through_and_taken_back,
    the_changes_of_a_file_are_shown_in_a_tab,
    changes_are_staged_and_committed,
    a_branch_is_made_and_left_again,
    names_are_completed_as_they_are_typed,
    the_signature_shows_while_arguments_are_typed,
    a_name_is_explained_and_its_definition_gone_to,
    functions_are_found_by_their_names,
    a_name_is_found_and_changed_wherever_it_is_used,
    problems_are_gone_through_and_fixed,
    a_document_and_a_part_of_it_are_formatted,
    settings_are_applied_when_their_file_is_saved,
    the_settings_file_is_not_written_behind_its_tab,
    the_language_server_is_the_one_the_settings_name,
    a_language_pack_is_downloaded_and_used_at_once,
    what_is_set_from_within_is_written_to_the_settings,
    keys_are_bound_in_the_keymap_file,
    a_word_expands_into_a_snippet,
    the_selection_grows_by_the_syntax_and_shrinks_again,
    brackets_are_gone_between,
    a_markdown_file_is_previewed,
    an_agents_changes_are_accepted_and_rejected,
    an_agents_question_is_answered,
    a_selection_is_sent_to_the_agent,
    a_new_window_is_another_lighted,
    quitting_keeps_or_asks_about_unsaved_changes,
}

fn typing_into_a_file_and_saving_it<D: Drive>() {
    let mut t = D::open(&[("src/main.rs", "fn main() {}\n")]);
    t.click_tree("src");
    t.click_tree("main.rs");
    assert_eq!(t.active_file().as_deref(), Some("src/main.rs"));
    t.type_text("// Hi\n");
    assert!(t.dirty());
    t.press("primary-s");
    assert!(!t.dirty());
    assert_eq!(t.disk("src/main.rs"), "// Hi\nfn main() {}\n");
}

/// 0.13.0: Escape with nothing to close typed an invisible U+001B into
/// the document, and the numpad's Enter a bare carriage return.
fn escape_and_the_numpads_enter_type_no_control_characters<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    // (The first gives the keyboard back from the file tree, which has it
    // after a file is opened; the second has nothing to close.)
    t.press("escape");
    t.press("escape");
    assert!(!t.dirty(), "Escape changed the document");
    assert_eq!(t.text(), "one");

    t.press("end");
    let numpad_enter = KeyPress {
        physical_key: PhysicalKey::Code(KeyCode::NumpadEnter),
        logical_key: Key::Named(NamedKey::Enter),
        plain_key: Key::Named(NamedKey::Enter),
        text: Some("\r".into()),
        location: KeyLocation::Numpad,
        state: winit::event::ElementState::Pressed,
        repeat: false,
    };
    t.key(numpad_enter, ModifiersState::empty());
    t.type_text("two");
    assert_eq!(t.text(), "one\ntwo");
}

/// 0.13.0: with the question whether to discard unsaved changes asked
/// (a mistaken Ctrl+W), the next Ctrl+N or Ctrl+D answered it, as N or
/// D alone do, and the changes were gone.
fn a_shortcut_does_not_answer_the_unsaved_changes_question<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    t.type_text("zero ");
    t.press("primary-w");
    assert!(t.asking(), "closing a changed document asks first");

    t.press("primary-n");
    t.press("primary-d");
    assert!(t.asking(), "a shortcut answered the question");
    assert_eq!(t.active_file().as_deref(), Some("notes.txt"));
    assert!(t.dirty());

    // S alone answers: save, then close.
    t.press("s");
    assert!(!t.asking());
    assert_eq!(t.disk("notes.txt"), "zero one\n");
}

/// 0.13.0: a click on a file in the tree left the keyboard with the tree,
/// and what was typed went to the document all the same; the next
/// Backspace asked whether to delete the file.
fn backspace_after_typing_into_a_file_from_the_tree_is_the_documents<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.click_tree("notes.txt");
    t.type_text("ab");
    t.press("backspace");
    assert!(!t.asking(), "Backspace asked to delete the file");
    assert_eq!(t.text(), "aone");
    t.press("enter");
    assert!(!t.asking(), "Enter asked about the file");
    assert!(t.folder().join("notes.txt").exists());
}

/// 0.13.0: of a tab cut off at the edge of the tab bar, a click on what
/// showed of its end closed it (the × of a whole tab is there). Now it
/// shows the tab.
fn a_click_on_a_tab_cut_off_shows_it<D: Drive>() {
    let files: Vec<(String, &str)> = (0..16)
        .map(|n| (format!("a_file_with_a_long_name_{n:02}.txt"), "text\n"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let mut t = D::open(&files);
    for (path, _) in &files {
        t.open_file(path);
    }
    let documents = t.with(|app| app.editors.len());
    let (index, x) = t
        .state(|state| {
            let mut tabs = state.tab_hit_rects.iter();
            tabs.find(|hit| hit.cut && hit.w > 10.0)
                .map(|hit| (hit.index, hit.x + hit.w - 4.0))
        })
        .expect("a tab cut off at the edge");
    t.click(x, MENU_BAR_HEIGHT + TAB_BAR_HEIGHT / 2.0);
    assert_eq!(
        t.with(|app| app.editors.len()),
        documents,
        "the click closed a tab"
    );
    assert_eq!(
        t.state(|state| state.active),
        index,
        "the click did not show the tab"
    );
}

/// Dragging an editor tab changes its pane's order without changing which
/// document has the keyboard.
fn editor_tabs_can_be_reordered_by_dragging<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    for path in ["a.txt", "b.txt", "c.txt"] {
        t.open_file(path);
    }
    close_the_empty_document(&mut t);
    t.focus_document();
    assert_eq!(panes(&mut t), [["a.txt", "b.txt", "c.txt"]]);

    let y = MENU_BAR_HEIGHT + TAB_BAR_HEIGHT / 2.0;
    let (from, to) = t.state(move |state| {
        let tabs = &state.panes.list[0].tabs;
        let first = tabs[0];
        let last = *tabs.last().unwrap();
        let rect = |index| {
            state
                .tab_hit_rects
                .iter()
                .find(|hit| hit.index == index)
                .unwrap()
        };
        let first = rect(first);
        let last = rect(last);
        ((first.x + 8.0, y), (last.x + last.w - 2.0, y))
    });
    t.mouse_press(from.0, from.1);
    t.mouse_move(from.0 + 2.0, from.1);
    assert!(t.state(|state| state.tab_drag_preview.is_none()));
    t.mouse_move(to.0, to.1);
    let preview = t.state(|state| state.tab_drag_preview);
    let Some(preview) = preview else {
        panic!("the active tab drag did not show a preview");
    };
    assert!(matches!(preview.drag, TabDrag::Editor { .. }));
    assert!(matches!(
        preview.target,
        Some(TabDropTarget::Editor { pane: 0, .. })
    ));
    assert_eq!(panes(&mut t), [["a.txt", "b.txt", "c.txt"]]);
    t.mouse_release(to.0, to.1);
    assert!(t.state(|state| state.tab_drag_preview.is_none()));
    assert_eq!(panes(&mut t), [["b.txt", "c.txt", "a.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));

    // Dragging back to the left puts it first again.
    let (from, to) = t.state(move |state| {
        let tabs = &state.panes.list[0].tabs;
        let first = tabs[0];
        let last = *tabs.last().unwrap();
        let rect = |index| {
            state
                .tab_hit_rects
                .iter()
                .find(|hit| hit.index == index)
                .unwrap()
        };
        let first = rect(first);
        let last = rect(last);
        ((last.x + 8.0, y), (first.x + 1.0, y))
    });
    t.drag(from, to);
    assert_eq!(panes(&mut t), [["a.txt", "b.txt", "c.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));

    // Dropping outside the tab bar leaves the order alone and clears the
    // preview, even though the source tab was highlighted during the drag.
    let from = t.state(move |state| {
        let view = state.panes.list[0].tabs[0];
        let hit = state
            .tab_hit_rects
            .iter()
            .find(|hit| hit.index == view)
            .unwrap();
        (hit.x + 8.0, y)
    });
    t.mouse_press(from.0, from.1);
    t.mouse_move(from.0, TOP_BAR_HEIGHT + 20.0);
    let preview = t.state(|state| state.tab_drag_preview);
    assert!(matches!(
        preview.map(|preview| preview.drag),
        Some(TabDrag::Editor { .. })
    ));
    assert!(preview.and_then(|preview| preview.target).is_none());
    t.mouse_release(from.0, TOP_BAR_HEIGHT + 20.0);
    assert!(t.state(|state| state.tab_drag_preview.is_none()));
    assert_eq!(panes(&mut t), [["a.txt", "b.txt", "c.txt"]]);
}

/// Dragging a tab onto another pane's tab strip moves that view, and an
/// emptied source pane goes away with it.
fn editor_tabs_can_move_between_panes_by_dragging<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    for path in ["a.txt", "b.txt", "c.txt"] {
        t.open_file(path);
    }
    close_the_empty_document(&mut t);
    t.focus_document();
    t.press_key_of(Command::MoveTabRight);
    assert_eq!(panes(&mut t), vec![vec!["a.txt", "b.txt"], vec!["c.txt"]]);

    let y = MENU_BAR_HEIGHT + TAB_BAR_HEIGHT / 2.0;
    let (from, to) = t.state(move |state| {
        let source = state.panes.list[0].tabs[0];
        let target = state.panes.list[1].tabs[0];
        let rect = |index| {
            state
                .tab_hit_rects
                .iter()
                .find(|hit| hit.index == index)
                .unwrap()
        };
        let from = rect(source);
        let to = rect(target);
        ((from.x + 8.0, y), (to.x + 1.0, y))
    });
    t.mouse_press(from.0, from.1);
    t.mouse_move(to.0, to.1);
    let preview = t.state(|state| state.tab_drag_preview);
    assert!(matches!(
        preview.and_then(|preview| preview.target),
        Some(TabDropTarget::Editor { pane: 1, .. })
    ));
    assert_eq!(panes(&mut t), vec![vec!["a.txt", "b.txt"], vec!["c.txt"]]);
    t.mouse_release(to.0, to.1);
    assert!(t.state(|state| state.tab_drag_preview.is_none()));
    assert_eq!(panes(&mut t), vec![vec!["b.txt"], vec!["a.txt", "c.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));

    // The source is now its only tab. Dropping it at the destination's end
    // removes the source pane and keeps the dragged view active.
    let (from, to) = t.state(move |state| {
        let source = state.panes.list[0].tabs[0];
        let target = *state.panes.list[1].tabs.last().unwrap();
        let rect = |index| {
            state
                .tab_hit_rects
                .iter()
                .find(|hit| hit.index == index)
                .unwrap()
        };
        let from = rect(source);
        let to = rect(target);
        ((from.x + 8.0, y), (to.x + to.w - 2.0, y))
    });
    t.drag(from, to);
    assert_eq!(panes(&mut t), [["a.txt", "c.txt", "b.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));

    // The reverse direction works too, including removing the right-hand
    // source pane after its last tab has been dropped on the left.
    t.press_key_of(Command::MoveTabRight);
    assert_eq!(panes(&mut t), vec![vec!["a.txt", "c.txt"], vec!["b.txt"]]);
    let (from, to) = t.state(move |state| {
        let source = state.panes.list[1].tabs[0];
        let target = state.panes.list[0].tabs[0];
        let rect = |index| {
            state
                .tab_hit_rects
                .iter()
                .find(|hit| hit.index == index)
                .unwrap()
        };
        let from = rect(source);
        let to = rect(target);
        ((from.x + 8.0, y), (to.x + 1.0, y))
    });
    t.drag(from, to);
    assert_eq!(panes(&mut t), [["b.txt", "a.txt", "c.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));
}

/// Alt-number uses the tabs' visible order, including pane order and tab
/// order after moves, rather than the views' internal indices.
fn numbered_tabs_follow_visible_order<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    for path in ["a.txt", "b.txt", "c.txt"] {
        t.open_file(path);
    }
    close_the_empty_document(&mut t);
    t.focus_document();

    // The visible order is now [a] [c, b], while the views are still [a, b, c].
    t.press_key_of(Command::MoveTabRight);
    t.press_key_of(Command::FocusPrevPane);
    t.press_key_of(Command::MoveTabRight);
    assert_eq!(panes(&mut t), vec![vec!["a.txt"], vec!["c.txt", "b.txt"]]);

    t.press("alt-1");
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));
    assert_eq!(t.state(|state| state.focused_pane()), 0);
    t.press("alt-2");
    assert_eq!(t.active_file().as_deref(), Some("c.txt"));
    assert_eq!(t.state(|state| state.focused_pane()), 1);
    t.press("alt-3");
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));

    // A number beyond the last visible tab leaves the current tab alone.
    t.press("alt-4");
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));
}

/// A vertical divider resizes its two neighbours, without moving any other
/// divider, and never makes either pane narrower than the minimum.
fn pane_dividers_can_be_resized<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    for path in ["a.txt", "b.txt"] {
        t.open_file(path);
    }
    close_the_empty_document(&mut t);
    t.focus_document();
    t.press_key_of(Command::MoveTabRight);
    assert_eq!(panes(&mut t), [["a.txt"], ["b.txt"]]);

    let y = t.state(|state| state.doc_bottom() / 2.0);
    let (left, pair) = t.state(|state| {
        let (x, width) = state.pane_rect(0);
        let (_, right_width) = state.pane_rect(1);
        (x, width + right_width)
    });
    let divider = t.state(|state| state.pane_rect(1).0);
    t.drag((divider, y), (left + pair * 0.65, y));
    let (left_width, right_width) = t.state(|state| (state.pane_rect(0).1, state.pane_rect(1).1));
    assert!(
        (left_width - pair * 0.65).abs() < 2.0,
        "left pane: {left_width}"
    );
    assert!(
        (right_width - pair * 0.35).abs() < 2.0,
        "right pane: {right_width}"
    );

    // Dragging beyond either end clamps at the minimum, rather than
    // collapsing a pane or making the layout negative.
    let divider = t.state(|state| state.pane_rect(1).0);
    t.drag((divider, y), (0.0, y));
    let (left_width, right_width) = t.state(|state| (state.pane_rect(0).1, state.pane_rect(1).1));
    let minimum = MIN_PANE_WIDTH.min(pair / 2.0);
    assert!(
        (left_width - minimum).abs() < 2.0,
        "minimum left: {left_width}"
    );
    assert!((right_width - (pair - minimum)).abs() < 2.0);

    let divider = t.state(|state| state.pane_rect(1).0);
    let right = t.state(|state| state.width());
    t.drag((divider, y), (right, y));
    let (left_width, right_width) = t.state(|state| (state.pane_rect(0).1, state.pane_rect(1).1));
    assert!((left_width - (pair - minimum)).abs() < 2.0);
    assert!(
        (right_width - minimum).abs() < 2.0,
        "minimum right: {right_width}"
    );
    assert!(!t.state(|state| state.pane_resizing.is_some()));
}

/// Resizing one pair of panes does not move the divider on the other side
/// of either pane.
fn pane_divider_resizing_preserves_other_dividers<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    for path in ["a.txt", "b.txt", "c.txt"] {
        t.open_file(path);
    }
    close_the_empty_document(&mut t);
    t.focus_document();
    t.press_key_of(Command::SplitRight);
    t.press_key_of(Command::FocusPrevPane);
    t.press_key_of(Command::SplitRight);
    assert_eq!(t.state(|state| state.panes.list.len()), 3);

    let y = t.state(|state| state.doc_bottom() / 2.0);
    let (first, second) = t.state(|state| (state.pane_rect(1).0, state.pane_rect(2).0));
    t.drag((first, y), (first + 40.0, y));
    let (resized, other) = t.state(|state| (state.pane_rect(1).0, state.pane_rect(2).0));
    assert!(resized > first, "the dragged divider moved: {resized}");
    assert!(
        (other - second).abs() < 0.01,
        "the other divider moved from {second} to {other}"
    );
}

/// 0.13.0: the command palette's input, wrapped onto a second row, with
/// the caret on the first, was a panic when it was drawn: a long line
/// selected and Find in Files (which starts with it), then Home.
fn find_in_files_with_a_long_selection_is_drawn<D: Drive>() {
    let line = "the quick brown fox jumps over the lazy dog ".repeat(5);
    let mut t = D::open(&[("notes.txt", &format!("{line}\n"))]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press("shift-end");
    t.press("primary-shift-f");
    assert!(
        t.state(|state| state.palette.is_some()),
        "Find in Files opened"
    );
    t.press("home");
    // (Drawing it was where it failed.)
    t.state(|state| state.window.request_redraw());
    t.settle();
}

fn a_file_changed_by_another_program_is_read_again<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    t.write("notes.txt", "two\n");
    t.wait_until("the file to be read again", |t| t.text() == "two");
    assert!(!t.dirty());
}

fn a_new_document_is_saved_where_the_dialog_says<D: Drive>() {
    let mut t = D::open(&[]);
    t.press("primary-n");
    t.type_text("new");
    t.answer_dialog(Some("new.txt"));
    t.press("primary-s");
    assert_eq!(t.disk("new.txt"), "new\n");
    assert_eq!(t.active_file().as_deref(), Some("new.txt"));
    assert_eq!(t.notice(), None);
}

fn undo_and_redo_go_through_the_changes<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    // Two changes: what is typed in one go is one, Backspace another.
    t.type_text("ab");
    t.press("backspace");
    assert_eq!(t.text(), "aone");

    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "abone");
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "one");
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "one", "there was nothing more to undo");

    t.press_key_of(Command::Redo);
    assert_eq!(t.text(), "abone");
    t.press_key_of(Command::Redo);
    assert_eq!(t.text(), "aone");

    // A new change takes the place of what was undone.
    t.press_key_of(Command::Undo);
    t.type_text("c");
    assert_eq!(t.text(), "abcone", "the cursor came back with the text");
    t.press_key_of(Command::Redo);
    assert_eq!(t.text(), "abcone", "there was nothing to redo");
    assert_eq!(shown(&mut t), [["abcone"]]);

    t.press("primary-s");
    assert_eq!(t.disk("notes.txt"), "abcone\n");
}

fn cut_copy_and_paste_within_and_between_documents<D: Drive>() {
    let mut t = D::open(&[("from.txt", "one\ntwo\n"), ("to.txt", "three\n")]);
    t.open_file("from.txt");
    t.focus_document();
    t.press("shift-end");
    t.press_key_of(Command::Copy);
    assert!(!t.dirty(), "copying changed the document");

    // Pasted twice: the clipboard keeps it. With nothing selected, Copy
    // and Cut leave it alone.
    t.press("down");
    t.press("end");
    t.press_key_of(Command::Copy);
    t.press_key_of(Command::Cut);
    t.press_key_of(Command::Paste);
    t.press_key_of(Command::Paste);
    assert_eq!(t.text(), "one\ntwooneone");

    // Several lines, with characters of several bytes, to another file,
    // in place of what is selected there.
    t.type_text(" é→");
    t.press_key_of(Command::SelectAll);
    t.press_key_of(Command::Cut);
    assert_eq!(t.text(), "");
    t.open_file("to.txt");
    t.focus_document();
    t.press_key_of(Command::SelectAll);
    t.press_key_of(Command::Paste);
    assert_eq!(t.text(), "one\ntwooneone é→");
    assert_eq!(shown(&mut t), [["one", "twooneone é→"]]);

    // A paste is one change, and so is a cut.
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "three");
    t.open_file("from.txt");
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "one\ntwooneone é→");
}

fn a_document_in_two_panes_is_one_document<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    close_the_empty_document(&mut t);
    t.focus_document();
    let documents = t.with(|app| app.editors.len());
    t.press_key_of(Command::SplitRight);
    assert_eq!(panes(&mut t), [["notes.txt"], ["notes.txt"]]);
    assert_eq!(t.state(|state| state.focused_pane()), 1);
    assert_eq!(t.with(|app| app.editors.len()), documents);

    // What is typed in one is shown in both, and undone from the other.
    t.type_text("zero ");
    assert_eq!(shown(&mut t), [["zero one"], ["zero one"]]);
    t.press_key_of(Command::FocusPrevPane);
    assert_eq!(t.state(|state| state.focused_pane()), 0);
    t.press_key_of(Command::Undo);
    assert_eq!(shown(&mut t), [["one"], ["one"]]);
    t.press_key_of(Command::Redo);

    // Closing one of the two loses nothing, so it does not ask; closing
    // the other would.
    t.press("primary-w");
    assert!(!t.asking(), "asked, with the document open in another pane");
    assert_eq!(panes(&mut t), [["notes.txt"]]);
    assert_eq!(t.text(), "zero one");
    assert!(t.dirty());
    t.press("primary-w");
    assert!(t.asking(), "closing a changed document asks first");
}

fn tabs_move_between_panes<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    t.open_file("a.txt");
    t.open_file("b.txt");
    close_the_empty_document(&mut t);
    t.focus_document();
    assert_eq!(panes(&mut t), [["a.txt", "b.txt"]]);

    // Right of the last pane is a new one, if the tab leaves another.
    t.press_key_of(Command::MoveTabRight);
    assert_eq!(panes(&mut t), [["a.txt"], ["b.txt"]]);
    t.press_key_of(Command::MoveTabRight);
    assert_eq!(panes(&mut t), [["a.txt"], ["b.txt"]]);

    // The keyboard goes with the focus, around the end too.
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));
    t.press_key_of(Command::FocusNextPane);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));
    t.type_text("1");
    t.press_key_of(Command::FocusPrevPane);
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));
    t.type_text("2");
    assert_eq!(shown(&mut t), [["1a"], ["2b"]]);

    // So does a click.
    let (x, y) = t.state(|state| {
        let (x, w) = state.pane_rect(0);
        (x + w / 2.0, state.doc_bottom() / 2.0)
    });
    t.click(x, y);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));
    t.press_key_of(Command::FocusNextPane);

    // A pane whose last tab leaves is gone.
    t.press_key_of(Command::MoveTabLeft);
    assert_eq!(panes(&mut t), [["a.txt", "b.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));
}

fn find_steps_through_the_matches<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "a cat\nThe Cat\né concat cat\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press_key_of(Command::Find);
    t.type_text("cat");
    assert_eq!(t.text(), "a cat\nThe Cat\né concat cat", "typed into it");
    assert_eq!(matches(&mut t), 4);
    assert_eq!(selection(&mut t), (0, 2, 5), "found while it is typed");

    // Enter and Find Next go on, with Shift and Find Previous back, and
    // around both ends. (Columns are bytes: é is two.)
    t.press("enter");
    assert_eq!(selection(&mut t), (1, 4, 7));
    t.press_key_of(Command::FindNext);
    assert_eq!(selection(&mut t), (2, 6, 9));
    t.press("enter");
    assert_eq!(selection(&mut t), (2, 10, 13));
    t.press_key_of(Command::FindNext);
    assert_eq!(selection(&mut t), (0, 2, 5));
    t.press_key_of(Command::FindPrev);
    assert_eq!(selection(&mut t), (2, 10, 13));
    t.press("shift-enter");
    assert_eq!(selection(&mut t), (2, 6, 9));

    // With a capital in it, only what is written the same is found.
    for _ in 0..3 {
        t.press("backspace");
    }
    assert_eq!(matches(&mut t), 0);
    t.type_text("Cat");
    assert_eq!(matches(&mut t), 1);
    assert_eq!(selection(&mut t), (1, 4, 7));

    // Escape closes the bar, and what was found is selected still.
    t.press("escape");
    assert!(t.state(|state| state.find.is_none()));
    assert!(!t.dirty(), "finding changed the document");
    t.type_text("dog");
    assert_eq!(t.text(), "a cat\nThe dog\né concat cat");
}

fn replace_one_match_after_the_other_and_all_at_once<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "cat cat\ncat é cat\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press_key_of(Command::Replace);
    t.type_text("cat");
    t.press("tab");
    t.type_text("cats"); // (has what is looked for in it)

    // Enter replaces the match selected and goes on to the next; Find
    // Next leaves one as it is.
    assert_eq!(selection(&mut t), (0, 0, 3));
    t.press("enter");
    assert_eq!(t.text(), "cats cat\ncat é cat");
    assert_eq!(selection(&mut t), (0, 5, 8));
    t.press_key_of(Command::FindNext);
    t.press("enter");
    assert_eq!(t.text(), "cats cat\ncats é cat");
    assert_eq!(selection(&mut t), (1, 8, 11));
    t.press_key_of(Command::Undo);
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "cat cat\ncat é cat");

    // All at once are one change.
    t.press_key_of(Command::ReplaceAll);
    assert_eq!(t.text(), "cats cats\ncats é cats");
    assert_eq!(shown(&mut t), [["cats cats", "cats é cats"]]);
    assert_eq!(t.notice().as_deref(), Some("Replaced 4 occurrences"));
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "cat cat\ncat é cat");
    t.press_key_of(Command::Redo);

    // With nothing in the replace field, what is found is deleted.
    for _ in 0.."cats".len() {
        t.press("backspace");
    }
    t.press_key_of(Command::ReplaceAll);
    assert_eq!(t.text(), "s s\ns é s");
    assert_eq!(matches(&mut t), 0);
    t.press("primary-s");
    assert_eq!(t.disk("notes.txt"), "s s\ns é s\n");
}

fn the_find_bar_stays_open_beside_the_documents<D: Drive>() {
    let mut t = D::open(&[("a.txt", "cat\ndog\n"), ("b.txt", "a cat, a cat\n")]);
    t.open_file("b.txt");
    t.open_file("a.txt");
    t.focus_document();
    // What is selected is looked for.
    t.press("shift-end");
    t.press_key_of(Command::Copy);
    t.press_key_of(Command::Replace);
    assert_eq!(query(&mut t), "cat");
    assert_eq!(matches(&mut t), 1);

    // A click gives the keyboard to the document (here to its end), and
    // the matches follow what is typed there. Replace All is the bar's.
    let (x, y) = t.state(|state| {
        let (x, w) = state.pane_rect(0);
        (x + w / 2.0, state.doc_bottom() - 40.0)
    });
    t.click(x, y);
    t.type_text(" cat");
    assert_eq!(t.text(), "cat\ndog cat");
    assert_eq!(query(&mut t), "cat");
    assert_eq!(matches(&mut t), 2);
    t.press_key_of(Command::ReplaceAll);
    assert_eq!(t.text(), "cat\ndog cat");

    // In another document they are that one's.
    t.open_file("b.txt");
    assert_eq!(matches(&mut t), 2);
    t.press_key_of(Command::FindNext);
    assert_eq!(selection(&mut t), (0, 2, 5));

    // Back in the bar, Paste is into its field.
    t.press_key_of(Command::Replace);
    t.press("tab");
    t.press_key_of(Command::Paste);
    t.type_text("fish");
    t.press_key_of(Command::ReplaceAll);
    assert_eq!(t.text(), "a catfish, a catfish");
    t.open_file("a.txt");
    assert_eq!(t.text(), "cat\ndog cat", "replaced in the other document");
}

fn preedit_follows_the_focused_input<D: Drive>() {
    let mut t = D::open(&[]);
    t.with(|app| {
        let state = app.window_state.as_mut().expect("the window state");
        state.set_terminal_percent(80.0);
        let terminal_metrics = state.terminal.buffer.metrics();
        let document_metrics = state.views[state.active].text_buffer.metrics();
        assert_ne!(terminal_metrics, document_metrics);

        state.terminal.focused = true;
        state.set_preedit("terminal".into());
        assert_eq!(state.preedit_buffer.metrics(), terminal_metrics);

        // The palette has the keyboard's input even while the terminal keeps
        // its focus: its preedit must not use the terminal's font metrics.
        state.open_palette(PaletteMode::Commands, String::new());
        assert!(state.terminal.focused);
        state.set_preedit("palette".into());
        assert_eq!(state.preedit_buffer.metrics(), document_metrics);
    });
    t.with(|app| {
        app.window_state.as_mut().expect("the window state").palette = None;
        app.open_find(false);
        let state = app.window_state.as_mut().expect("the window state");
        assert!(state.terminal.focused);
        let document_metrics = state.views[state.active].text_buffer.metrics();
        state.set_preedit("find".into());
        assert_eq!(state.preedit_buffer.metrics(), document_metrics);
    });
}

fn several_cursors_type_delete_and_paste_together<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\ntwo\nthree\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press_key_of(Command::AddCursorBelow);
    t.press_key_of(Command::AddCursorBelow);
    assert_eq!(cursors(&mut t), [(0, 0), (1, 0), (2, 0)]);
    t.type_text("- ");
    assert_eq!(t.text(), "- one\n- two\n- three");
    assert_eq!(shown(&mut t), [["- one", "- two", "- three"]]);
    t.press("backspace");
    assert_eq!(t.text(), "-one\n-two\n-three");

    // What all of them did is undone together, and they are there still.
    t.press_key_of(Command::Undo);
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "one\ntwo\nthree");
    assert_eq!(cursors(&mut t), [(0, 0), (1, 0), (2, 0)]);

    // Each copies what it has selected, and gets its own back.
    t.press("shift-end");
    t.press_key_of(Command::Copy);
    t.press("end");
    t.type_text(" ");
    t.press_key_of(Command::Paste);
    assert_eq!(t.text(), "one one\ntwo two\nthree three");

    // Line breaks move the cursors below them.
    t.press("enter");
    t.type_text("é");
    assert_eq!(t.text(), "one one\né\ntwo two\né\nthree three\né");
    assert_eq!(cursors(&mut t), [(1, 2), (3, 2), (5, 2)]);

    // Escape leaves the last one added.
    t.press("escape");
    assert_eq!(cursors(&mut t), [(5, 2)]);
    t.type_text("!");
    assert_eq!(t.text(), "one one\né\ntwo two\né\nthree three\né!");

    // Upwards, and no further than the first line.
    t.press_key_of(Command::DocumentStart);
    t.press("down");
    for _ in 0..3 {
        t.press_key_of(Command::AddCursorAbove);
    }
    assert_eq!(cursors(&mut t), [(0, 0), (1, 0)]);
}

fn the_occurrences_of_a_word_are_selected_and_replaced<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "dog cat\ncat\nconcat é cat\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press("down");
    // The word first, then on from it and around the end.
    t.press_key_of(Command::SelectNextOccurrence);
    assert_eq!(selection(&mut t), (1, 0, 3));
    assert_eq!(cursors(&mut t).len(), 1);
    t.press_key_of(Command::SelectNextOccurrence);
    assert_eq!(selection(&mut t), (2, 3, 6));
    t.press_key_of(Command::SelectNextOccurrence);
    assert_eq!(selection(&mut t), (2, 10, 13));
    t.press_key_of(Command::SelectNextOccurrence);
    assert_eq!(selection(&mut t), (0, 4, 7));
    assert_eq!(t.notice(), None);
    t.press_key_of(Command::SelectNextOccurrence);
    assert_eq!(cursors(&mut t).len(), 4);
    assert_eq!(t.notice().as_deref(), Some("No further occurrence"));

    // Two of them are in one line.
    t.type_text("bird");
    assert_eq!(t.text(), "dog bird\nbird\nconbird é bird");
    assert_eq!(cursors(&mut t), [(0, 8), (1, 4), (2, 7), (2, 15)]);
    assert_eq!(shown(&mut t), [["dog bird", "bird", "conbird é bird"]]);
    t.press("primary-s");
    assert_eq!(t.disk("notes.txt"), "dog bird\nbird\nconbird é bird\n");
}

fn words_and_lines_are_gone_through_and_deleted<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one two three\nfour five six\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press_key_of(Command::DocumentEnd);
    assert_eq!(cursors(&mut t), [(1, 13)]);
    t.press_key_of(Command::WordLeft);
    assert_eq!(cursors(&mut t), [(1, 10)]);
    t.press_key_of(Command::DeleteWordLeft);
    assert_eq!(t.text(), "one two three\nfour six");
    t.press_key_of(Command::DocumentStart);
    assert_eq!(cursors(&mut t), [(0, 0)]);
    t.press_key_of(Command::WordRight);
    assert_eq!(cursors(&mut t), [(0, 3)]);

    // (These have a key on a Mac only; elsewhere they are in the palette.)
    run(&mut t, Command::LineEnd);
    assert_eq!(cursors(&mut t), [(0, 13)]);
    run(&mut t, Command::LineStart);
    assert_eq!(cursors(&mut t), [(0, 0)]);

    // With several cursors each deletes its own.
    t.press("end");
    t.press_key_of(Command::AddCursorBelow);
    t.press("end");
    t.press_key_of(Command::DeleteWordLeft);
    assert_eq!(t.text(), "one two \nfour ");
    run(&mut t, Command::DeleteToLineStart);
    assert_eq!(t.text(), "\n");
    assert_eq!(cursors(&mut t), [(0, 0), (1, 0)]);
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "one two \nfour ");
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "one two three\nfour six");
}

fn lines_are_moved_and_commented_out<D: Drive>() {
    let code = "a = 1\n\n[b]\n  c = 2\n";
    let mut t = D::open(&[("a.toml", code), ("notes.txt", "one\n")]);
    t.open_file("a.toml");
    t.focus_document();
    // The cursor goes with its line, and neither goes past the ends.
    t.press("right");
    t.press_key_of(Command::MoveLineUp);
    assert!(!t.dirty(), "the first line cannot go up");
    for _ in 0..5 {
        t.press_key_of(Command::MoveLineDown);
    }
    assert_eq!(t.text(), "\n[b]\n  c = 2\na = 1");
    assert_eq!(cursors(&mut t), [(3, 1)]);
    assert_eq!(shown(&mut t), [["", "[b]", "  c = 2", "a = 1"]]);
    t.press_key_of(Command::MoveLineUp);
    assert_eq!(t.text(), "\n[b]\na = 1\n  c = 2");
    // Moved several times on end is one change.
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), code.trim_end());

    // The lines selected are commented out, the empty one left alone,
    // and back in.
    t.press_key_of(Command::SelectAll);
    t.press_key_of(Command::ToggleComment);
    assert_eq!(t.text(), "# a = 1\n\n# [b]\n#   c = 2");
    t.press_key_of(Command::ToggleComment);
    assert_eq!(t.text(), code.trim_end());
    t.press_key_of(Command::DocumentEnd);
    t.press_key_of(Command::ToggleComment);
    assert_eq!(t.text(), "a = 1\n\n[b]\n  # c = 2");
    t.press("primary-s");
    assert_eq!(t.disk("a.toml"), "a = 1\n\n[b]\n  # c = 2\n");

    // Text has no comments, which is said.
    t.open_file("notes.txt");
    t.press_key_of(Command::ToggleComment);
    assert_eq!(t.text(), "one");
    let notice = t.notice();
    assert_eq!(
        notice.as_deref(),
        Some("No comments known for this kind of file")
    );
}

fn the_file_tree_is_gone_through_with_the_keyboard<D: Drive>() {
    let mut t = D::open(&[
        ("src/deep/x.txt", "x\n"),
        ("src/y.txt", "y\n"),
        ("z.txt", "z\n"),
    ]);
    // (Enter renames on a Mac, as in the Finder; Right opens there too.)
    let open = if cfg!(target_os = "macos") {
        "right"
    } else {
        "enter"
    };
    // The folder lighted is started on is shown, and has the keyboard.
    assert_eq!(tree(&mut t), ["src", "z.txt"]);
    assert_eq!(selected(&mut t), "src");
    t.press("right");
    assert_eq!(tree(&mut t), ["src", "deep", "y.txt", "z.txt"]);
    t.press("down");
    t.press(open);
    assert_eq!(tree(&mut t), ["src", "deep", "x.txt", "y.txt", "z.txt"]);
    // Left goes to the folder a file is in, then closes it.
    t.press("down");
    assert_eq!(selected(&mut t), "x.txt");
    t.press("left");
    assert_eq!(selected(&mut t), "deep");
    t.press("left");
    assert_eq!(tree(&mut t), ["src", "deep", "y.txt", "z.txt"]);
    t.press("end");
    t.press("down");
    assert_eq!(selected(&mut t), "z.txt", "the last stays the last");

    // A file opened has the keyboard.
    t.press(open);
    assert_eq!(t.active_file().as_deref(), Some("z.txt"));
    assert!(!t.state(|state| state.sidebar_focused));
    t.press("end");
    t.type_text("!");
    assert_eq!(t.text(), "z!");

    // Hidden, the text has its room; shown again, it has the keyboard.
    let left = t.state(|state| state.pane_rect(0).0);
    assert!(left > 0.0);
    t.press_key_of(Command::ToggleSidebar);
    assert_eq!(t.state(|state| state.pane_rect(0).0), 0.0);
    t.press("enter");
    assert_eq!(t.text(), "z!\n");
    t.press_key_of(Command::ToggleSidebar);
    assert_eq!(t.state(|state| state.pane_rect(0).0), left);
    assert_eq!(selected(&mut t), "src");
    assert!(t.state(|state| state.sidebar_focused));
}

fn tabs_are_gone_through_opened_and_closed<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
    for file in ["a.txt", "b.txt", "c.txt"] {
        t.open_file(file);
    }
    close_the_empty_document(&mut t);
    assert_eq!(panes(&mut t), [["a.txt", "b.txt", "c.txt"]]);
    // Around both ends.
    t.press_key_of(Command::NextTab);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));
    t.press_key_of(Command::PrevTab);
    t.press_key_of(Command::PrevTab);
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));

    // Closed, the next one is shown in its place; the last one's is the
    // one before it. A file that is open is shown, not opened again.
    t.press_key_of(Command::CloseTab);
    assert_eq!(panes(&mut t), [["a.txt", "c.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("c.txt"));
    t.press_key_of(Command::CloseTab);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));
    t.open_file("b.txt");
    t.open_file("a.txt");
    assert_eq!(panes(&mut t), [["a.txt", "b.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));

    // A new one is at the end. Without any, there is an empty one.
    t.press_key_of(Command::NewTab);
    assert_eq!(panes(&mut t), [["a.txt", "b.txt", "untitled"]]);
    assert_eq!(t.text(), "");
    for _ in 0..4 {
        t.press_key_of(Command::CloseTab);
    }
    assert_eq!(panes(&mut t), [["untitled"]]);
}

fn files_are_made_renamed_and_deleted<D: Drive>() {
    let mut t = D::open(&[("dir/a.txt", "a\n"), ("z.txt", "z\n")]);
    t.open_file("z.txt");
    close_the_empty_document(&mut t);
    t.focus_document();
    // Beside the active document's file, with the folders on the way.
    run(&mut t, Command::NewFile);
    t.type_text("new/b.txt");
    t.press("enter");
    assert_eq!(t.disk("new/b.txt"), "");
    assert_eq!(t.active_file().as_deref(), Some("new/b.txt"));
    assert_eq!(tree(&mut t), ["dir", "new", "b.txt", "z.txt"]);
    assert_eq!(selected(&mut t), "b.txt");

    // Not over one that is there.
    t.focus_document();
    t.open_file("z.txt");
    run(&mut t, Command::NewFile);
    t.type_text("z.txt");
    t.press("enter");
    let notice = t.notice().expect("a notice");
    assert!(notice.contains("is there already"), "{notice}");
    assert_eq!(t.disk("z.txt"), "z\n");

    // Renamed, the extension stays, and so does what is unsaved.
    t.press("end");
    t.type_text("!");
    run(&mut t, Command::RenameFile);
    t.type_text("y");
    t.press("enter");
    assert_eq!(t.active_file().as_deref(), Some("y.txt"));
    assert!(!t.folder().join("z.txt").exists());
    assert_eq!(t.text(), "z!");
    t.press("primary-s");
    assert_eq!(t.disk("y.txt"), "z!\n");
    assert!(
        !t.folder().join("z.txt").exists(),
        "saved under the old name"
    );

    // A folder takes the documents in it along. (After 0.13.0: it was
    // opened too, as a file, which made an empty tab.)
    t.click_tree("new");
    run(&mut t, Command::RenameFile);
    t.type_text("old");
    t.press("enter");
    let notice = t.notice();
    assert!(
        t.folder().join("old/b.txt").is_file() && !t.folder().join("new").exists(),
        "the folder was not renamed: {notice:?}"
    );
    t.focus_document();
    t.open_file("old/b.txt");
    assert_eq!(panes(&mut t), [["y.txt", "b.txt"]]);
    run(&mut t, Command::NewFolder);
    t.type_text("inner");
    t.press("enter");
    assert!(t.folder().join("old/inner").is_dir());

    // Deleting asks first, and closes the tab. (It goes to a trash of the
    // scenario's: see `platform::sandbox`.)
    t.focus_document();
    run(&mut t, Command::DeleteFile);
    t.press("escape");
    assert!(t.folder().join("old/b.txt").exists());
    run(&mut t, Command::DeleteFile);
    t.press("enter");
    assert!(!t.folder().join("old/b.txt").exists());
    assert_eq!(panes(&mut t), [["y.txt"]]);
    assert!(!tree(&mut t).contains(&"b.txt".to_string()));
}

fn files_can_be_dropped_into_the_file_tree<D: Drive>() {
    let mut t = D::open(&[
        ("dir/existing.txt", "old\n"),
        ("source/a.txt", "a\n"),
        ("source/folder/b.txt", "b\n"),
        ("source/from-file.txt", "file\n"),
        ("source/root.txt", "root\n"),
    ]);

    // A file goes into the folder whose row it is dropped on, and stays
    // where it came from.
    drop_on_tree(&mut t, Some("dir"), "source/a.txt");
    assert_eq!(t.disk("dir/a.txt"), "a\n");
    assert_eq!(t.disk("source/a.txt"), "a\n");

    // A folder goes with everything in it.
    drop_on_tree(&mut t, Some("dir"), "source/folder");
    assert_eq!(t.disk("dir/folder/b.txt"), "b\n");
    assert_eq!(t.disk("source/folder/b.txt"), "b\n");

    // A file's row means the folder that file is in.
    drop_on_tree(&mut t, Some("existing.txt"), "source/from-file.txt");
    assert_eq!(t.disk("dir/from-file.txt"), "file\n");
    assert_eq!(t.disk("source/from-file.txt"), "file\n");

    // The empty part of the tree is the project's root.
    drop_on_tree(&mut t, None, "source/root.txt");
    assert_eq!(t.disk("root.txt"), "root\n");
    assert_eq!(t.disk("source/root.txt"), "root\n");

    // Hidden, the tree is not a drop target: the old behavior opens the
    // file rather than copying it into the project's root.
    t.press_key_of(Command::ToggleSidebar);
    let source = t.folder().join("source/a.txt");
    t.with(move |app| app.file_dropped_at(source, Some((20.0, TOP_BAR_HEIGHT + PADDING + 10.0))));
    t.settle();
    assert_eq!(t.active_file().as_deref(), Some("source/a.txt"));
    assert!(!t.folder().join("a.txt").exists());
}

fn a_drop_over_a_taken_name_asks_before_replacing<D: Drive>() {
    let mut t = D::open(&[("dir/a.txt", "old\n"), ("source/a.txt", "new\n")]);
    t.write("dir/a.txt", "keep\n");
    drop_on_tree(&mut t, Some("dir"), "source/a.txt");
    assert!(
        t.state(|state| state.palette.is_some()),
        "replacing a name was not asked about"
    );
    t.press("escape");
    assert_eq!(t.disk("dir/a.txt"), "keep\n");

    drop_on_tree(&mut t, Some("dir"), "source/a.txt");
    t.press("enter");
    assert_eq!(t.disk("dir/a.txt"), "new\n");
    assert_eq!(t.disk("source/a.txt"), "new\n");
}

/// A drop on the tree is copied even while the terminal has the keyboard;
/// only a drop elsewhere belongs to the shell.
#[cfg(test)]
#[test]
fn a_tree_drop_takes_precedence_over_terminal_paste() {
    use crate::app::testkit::TestApp;

    let mut t = TestApp::open(&[("dir/existing.txt", "old\n"), ("source/a.txt", "new\n")]);
    let source = t.folder().join("source/a.txt");
    let at = t.state(|state| {
        let row = state
            .sidebar_entries
            .iter()
            .position(|entry| entry.name == "dir")
            .unwrap();
        (
            20.0,
            TOP_BAR_HEIGHT + PADDING + (row as f32 + 0.5) * SIDEBAR_LINE_HEIGHT,
        )
    });
    t.with(move |app| {
        let state = app.window_state.as_mut().expect("the window state");
        state.terminal.open = true;
        state.terminal.focused = true;
        state.sidebar_focused = false;
        app.file_dropped_at(source, Some(at));
        app.flush_dropped();
    });
    assert_eq!(t.disk("dir/a.txt"), "new\n");
    assert_eq!(t.disk("source/a.txt"), "new\n");
}

/// The file clipboard is test-kit only: the live self-test uses the real
/// clipboard, so this scenario stays in `cargo test`.
#[cfg(test)]
#[test]
fn files_can_be_pasted_into_the_file_tree() {
    use crate::app::testkit::TestApp;

    let mut t = TestApp::open(&[
        ("dir/existing.txt", "old\n"),
        ("root.txt", "root\n"),
        ("source/a.txt", "new\n"),
        ("source/from-file.txt", "file\n"),
        ("source/root-source.txt", "root source\n"),
        ("source/hidden.txt", "hidden\n"),
    ]);
    let source = t.folder().join("source/a.txt");
    t.with(move |app| {
        let clipboard = app.clipboard().expect("the test's clipboard");
        clipboard.files = vec![source];
    });
    t.click_tree("dir");
    t.press("primary-v");
    assert_eq!(t.disk("dir/a.txt"), "new\n");
    assert_eq!(t.disk("source/a.txt"), "new\n");

    // A selected file means the folder that file is in. Clicking a file
    // gives the keyboard to its document, so focus the empty tree again
    // without changing the selection.
    let from_file = t.folder().join("source/from-file.txt");
    t.with(move |app| {
        app.clipboard().expect("the test's clipboard").files = vec![from_file];
    });
    t.click_tree("existing.txt");
    focus_tree_on_empty_space(&mut t);
    t.press("primary-v");
    assert_eq!(t.disk("dir/from-file.txt"), "file\n");
    assert_eq!(t.disk("source/from-file.txt"), "file\n");

    // A root-level file's parent is the project root.
    let root_source = t.folder().join("source/root-source.txt");
    t.with(move |app| {
        app.clipboard().expect("the test's clipboard").files = vec![root_source];
    });
    t.click_tree("root.txt");
    focus_tree_on_empty_space(&mut t);
    // The shared command path is what the Mac's Paste menu uses too.
    run(&mut t, Command::Paste);
    assert_eq!(t.disk("root-source.txt"), "root source\n");
    assert_eq!(t.disk("source/root-source.txt"), "root source\n");

    // Hidden, Ctrl+V is the document's paste, not a file paste into the
    // tree, even when the clipboard has both text and files.
    let hidden = t.folder().join("source/hidden.txt");
    t.with(move |app| {
        let clipboard = app.clipboard().expect("the test's clipboard");
        clipboard.text = Some("text".to_string());
        clipboard.files = vec![hidden];
    });
    t.open_file("root.txt");
    t.focus_document();
    t.press("end");
    t.press_key_of(Command::ToggleSidebar);
    assert!(!t.state(|state| state.sidebar_open));
    t.press("primary-v");
    assert_eq!(t.text(), "roottext");
    assert!(!t.folder().join("hidden.txt").exists());
    assert!(!t.folder().join("dir/hidden.txt").exists());
}

/// A text-only clipboard is still the document's paste while the tree has
/// the keyboard: the file-tree paste takes the key only when files are there.
#[cfg(test)]
#[test]
fn text_paste_with_the_file_tree_focused_is_unchanged() {
    use crate::app::testkit::TestApp;

    let mut t = TestApp::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press("end");
    focus_tree_on_empty_space(&mut t);
    t.with(|app| {
        let clipboard = app.clipboard().expect("the test's clipboard");
        clipboard.text = Some("two".to_string());
        clipboard.files.clear();
    });
    t.press("primary-v");
    assert_eq!(t.text(), "onetwo");
}

/// Two drops in one event batch ask one question at a time, rather than
/// replacing the first question's palette with the second's.
#[cfg(test)]
#[test]
fn drop_questions_are_serialized() {
    use crate::app::testkit::TestApp;

    let mut t = TestApp::open(&[
        ("dir/a.txt", "old dir\n"),
        ("other/a.txt", "old other\n"),
        ("one/a.txt", "new one\n"),
        ("two/a.txt", "new two\n"),
    ]);
    let (dir_at, other_at) = (
        tree_drop_position(&mut t, Some("dir")),
        tree_drop_position(&mut t, Some("other")),
    );
    let first = t.folder().join("one/a.txt");
    let second = t.folder().join("two/a.txt");
    t.with(move |app| {
        app.file_dropped_at(first, Some(dir_at));
        app.file_dropped_at(second, Some(other_at));
    });
    t.settle();
    assert!(t.state(|state| state.palette.is_some()));
    assert_eq!(t.disk("dir/a.txt"), "old dir\n");
    assert_eq!(t.disk("other/a.txt"), "old other\n");

    t.press("enter");
    assert_eq!(t.disk("dir/a.txt"), "new one\n");
    assert_eq!(t.disk("other/a.txt"), "old other\n");
    assert!(t.state(|state| state.palette.is_some()));
    t.press("enter");
    assert_eq!(t.disk("other/a.txt"), "new two\n");
    assert!(t.state(|state| state.palette.is_none()));
}

/// Two sources with the same name are rejected before either is copied.
#[cfg(test)]
#[test]
fn duplicate_drop_names_do_not_overwrite_each_other() {
    use crate::app::testkit::TestApp;

    let mut t = TestApp::open(&[
        ("dir/existing.txt", "old\n"),
        ("one/same.txt", "one\n"),
        ("two/same.txt", "two\n"),
    ]);
    let at = tree_drop_position(&mut t, Some("dir"));
    let first = t.folder().join("one/same.txt");
    let second = t.folder().join("two/same.txt");
    t.with(move |app| {
        app.file_dropped_at(first, Some(at));
        app.file_dropped_at(second, Some(at));
    });
    t.settle();
    assert!(!t.folder().join("dir/same.txt").exists());
    assert!(
        t.notice()
            .is_some_and(|notice| notice.contains("both are named"))
    );
}

/// Focusing Files from the status bar takes the keyboard from the terminal,
/// so file Paste goes to the tree rather than to the shell.
#[cfg(test)]
#[test]
fn files_button_takes_paste_from_the_terminal() {
    use crate::app::testkit::TestApp;
    use crate::view::bars::BarButton;

    let mut t = TestApp::open(&[("dir/existing.txt", "old\n"), ("source/a.txt", "new\n")]);
    t.click_tree("dir");
    let source = t.folder().join("source/a.txt");
    t.with(move |app| {
        let state = app.window_state.as_mut().expect("the window state");
        state.terminal.open = true;
        state.terminal.focused = true;
        state.sidebar_focused = false;
        state.sidebar_changes = true;
        app.clipboard().expect("the test's clipboard").files = vec![source];
        app.press_bar_button(BarButton::Files);
        let state = app.window_state.as_ref().expect("the window state");
        assert!(state.sidebar_focused);
        assert!(!state.terminal.focused);
    });
    t.press("primary-v");
    assert_eq!(t.disk("dir/a.txt"), "new\n");
}

/// Clicking a tab gives the keyboard back to the document, so a file
/// clipboard does not leave Paste routed to the tree.
#[cfg(test)]
#[test]
fn clicking_a_tab_takes_file_paste_back_to_the_document() {
    use crate::app::testkit::TestApp;

    let mut t = TestApp::open(&[
        ("dir/existing.txt", "old\n"),
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("source/a.txt", "new\n"),
    ]);
    t.open_file("a.txt");
    t.open_file("b.txt");
    t.click_tree("dir");
    let (x, y) = t.state(|state| {
        let hit = state.tab_hit_rects.first().expect("a tab");
        (hit.x + hit.w / 2.0, MENU_BAR_HEIGHT + TAB_BAR_HEIGHT / 2.0)
    });
    t.click(x, y);
    assert!(!t.state(|state| state.sidebar_focused));

    let source = t.folder().join("source/a.txt");
    t.with(move |app| {
        let clipboard = app.clipboard().expect("the test's clipboard");
        clipboard.text = Some("text".to_string());
        clipboard.files = vec![source];
    });
    t.press("end");
    t.press("primary-v");
    assert!(t.text().ends_with("text"));
    assert!(!t.folder().join("dir/a.txt").exists());
}

fn files_are_opened_and_saved_under_other_names<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    t.answer_dialog(None);
    t.press_key_of(Command::OpenFile);
    assert_eq!(t.active_file(), None);
    for file in ["b.txt", "a.txt"] {
        t.answer_dialog(Some(file));
        t.press_key_of(Command::OpenFile);
        assert_eq!(t.active_file().as_deref(), Some(file));
    }

    // Saved as another, the first stays as it was.
    t.focus_document();
    t.type_text("1");
    t.answer_dialog(None);
    t.press_key_of(Command::SaveAs);
    assert!(t.dirty(), "cancelled, and saved all the same");
    t.answer_dialog(Some("c.txt"));
    t.press_key_of(Command::SaveAs);
    assert_eq!(t.active_file().as_deref(), Some("c.txt"));
    assert!(!t.dirty());
    assert_eq!(t.disk("a.txt"), "a\n");
    assert_eq!(t.disk("c.txt"), "1a\n");
    assert!(tree(&mut t).contains(&"c.txt".to_string()));

    // All at once, but for the one without a name.
    t.type_text("2");
    t.open_file("b.txt");
    t.type_text("3");
    t.press_key_of(Command::NewTab);
    t.type_text("4");
    t.press_key_of(Command::SaveAll);
    assert_eq!(
        t.notice().as_deref(),
        Some("Saved 2 files; 1 untitled document not saved")
    );
    assert_eq!(t.disk("b.txt"), "3b\n");
    assert_eq!(t.disk("c.txt"), "12a\n");
    assert!(t.dirty());
}

fn a_file_is_found_by_its_name<D: Drive>() {
    let mut t = D::open(&[("src/main.txt", "m\n"), ("src/other.txt", "o\n")]);
    t.press_key_of(Command::FindFile);
    t.wait_until("the files to be listed", |t| found(t) == 2);
    t.type_text("oth");
    assert_eq!(found(&mut t), 1);
    t.press("enter");
    assert_eq!(t.active_file().as_deref(), Some("src/other.txt"));
    // Its key closes it, too.
    t.press_key_of(Command::FindFile);
    t.press_key_of(Command::FindFile);
    assert!(t.state(|state| state.palette.is_none()));
}

fn a_folder_left_comes_back_with_its_tabs<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("other/c.txt", "c\n")]);
    t.open_file("a.txt");
    t.open_file("b.txt");
    close_the_empty_document(&mut t);
    t.press_key_of(Command::PrevTab);
    t.answer_dialog(Some("other"));
    t.press_key_of(Command::OpenFolder);
    t.wait_until("the other folder", |t| tree(t) == ["c.txt"]);
    assert_eq!(panes(&mut t), [["untitled"]]);

    // The one folder opened before this one is the first in the list.
    t.press_key_of(Command::OpenRecentFolder);
    t.press("enter");
    t.wait_until("the first folder", |t| {
        tree(t) == ["other", "a.txt", "b.txt"]
    });
    assert_eq!(panes(&mut t), [["a.txt", "b.txt"]]);
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));
}

fn a_shell_runs_in_the_terminal_beside_the_document<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    let bottom = t.state(|state| state.doc_bottom());
    plain_shell(&mut t);
    t.press_key_of(Command::ToggleTerminal);
    assert!(t.state(|state| state.terminal.open && state.terminal.focused));
    assert!(t.state(|state| state.doc_bottom()) < bottom);

    // It is in the project's folder, and what it prints is shown.
    no_history(&mut t);
    t.type_text("echo here> made.txt\n");
    let made = t.folder().join("made.txt");
    t.wait_until("the shell to write a file", |_| {
        std::fs::read_to_string(&made).is_ok_and(|text| text.trim() == "here")
    });
    t.type_text("echo there\n");
    t.wait_until("the output to be shown", |t| printed(t, "there"));
    assert!(!t.dirty(), "typed into the document");

    // A click gives the keyboard to the document, and its key back to the
    // terminal, then hides it. The shell stays.
    let (x, y) = t.state(|state| {
        let (x, w) = state.pane_rect(0);
        (x + w / 2.0, state.doc_bottom() / 2.0)
    });
    t.click(x, y);
    t.type_text("!");
    assert_eq!(t.text(), "one!");
    t.press_key_of(Command::ToggleTerminal);
    assert!(t.state(|state| state.terminal.open && state.terminal.focused));
    t.press_key_of(Command::ToggleTerminal);
    assert!(!t.state(|state| state.terminal.open));
    assert_eq!(t.state(|state| state.doc_bottom()), bottom);
    t.type_text("?");
    assert_eq!(t.text(), "one!?");
    t.press_key_of(Command::ToggleTerminal);
    assert!(printed(&mut t, "there"));

    // Its screen is the size of the panel, zoomed too.
    let before = t.state(|state| state.terminal_grid());
    t.press_key_of(Command::ZoomIn);
    let (grid, size) = t.with(|app| {
        let state = app.window_state.as_ref().expect("the window state");
        (state.terminal_grid(), app.terminals[0].size())
    });
    assert_eq!(size, grid);
    assert_ne!(grid, before);

    // The panel closes with the last shell.
    t.type_text("exit\n");
    t.wait_until("the terminal to close", |t| {
        t.with(|app| app.terminals.is_empty())
    });
    assert!(!t.state(|state| state.terminal.open));
    t.type_text(".");
    assert_eq!(t.text(), "one!?.");
}

fn terminals_are_tabs_of_the_panel<D: Drive>() {
    let mut t = D::open(&[]);
    plain_shell(&mut t);
    for word in ["first", "second"] {
        t.press_key_of(Command::NewTerminal);
        no_history(&mut t);
        t.type_text(&format!("echo {word}\n"));
        t.wait_until("the output to be shown", |t| printed(t, word));
    }
    assert_eq!(t.with(|app| app.terminals.len()), 2);
    assert!(!printed(&mut t, "first"));
    // Around both ends.
    t.press_key_of(Command::NextTerminal);
    assert!(printed(&mut t, "first") && !printed(&mut t, "second"));
    t.press_key_of(Command::PrevTerminal);
    assert!(printed(&mut t, "second"));

    // One that ends leaves the other, with the keyboard.
    t.type_text("exit\n");
    t.wait_until("the second terminal to close", |t| {
        t.with(|app| app.terminals.len()) == 1
    });
    assert!(t.state(|state| state.terminal.open && state.terminal.focused));
    assert!(printed(&mut t, "first"));
    t.type_text("echo again\n");
    t.wait_until("the first one to go on", |t| printed(t, "again"));
}

/// Where `word` is in the terminal shown, in a line `echo` printed (not
/// the command as it was typed): the middle of its third character.
fn printed_at<D: Drive>(t: &mut D, word: &str) -> (f32, f32) {
    let word = word.to_string();
    t.state(move |state| {
        let rows = state.terminal.buffer.lines.iter().map(|row| row.text());
        let (row, col) = rows
            .enumerate()
            .find_map(|(row, text)| (!text.contains("echo")).then_some((row, text.find(&word)?)))
            .expect("the word is shown");
        let (x, y) = state.terminal_origin().expect("the terminal is open");
        (
            x + (col as f32 + 2.5) * state.terminal_char_width,
            y + (row as f32 + 0.5) * state.terminal_line_height,
        )
    })
}

/// Hold the key that follows links (Cmd on a Mac, Ctrl elsewhere), or
/// let it go.
fn hold_the_link_key<D: Drive>(t: &mut D, held: bool) {
    let mods = match (held, cfg!(target_os = "macos")) {
        (false, _) => ModifiersState::empty(),
        (true, true) => ModifiersState::SUPER,
        (true, false) => ModifiersState::CONTROL,
    };
    t.with(move |app| {
        app.on_window_event(winit::event::WindowEvent::ModifiersChanged(mods.into()));
    });
    t.settle();
}

fn links_in_the_terminal_are_opened_by_a_click_with_the_key<D: Drive>() {
    let mut t = D::open(&[
        ("src/main.rs", "fn main() {\n    run();\n}\n"),
        ("notes.txt", "one\n"),
    ]);
    t.open_file("notes.txt");
    plain_shell(&mut t);
    t.press_key_of(Command::ToggleTerminal);
    no_history(&mut t);
    t.type_text("echo at src/main.rs:2:5\n");
    t.wait_until("the place to be shown", |t| printed(t, "src/main.rs:2:5"));
    t.type_text("echo see https://example.com/docs.\n");
    t.wait_until("the address to be shown", |t| printed(t, "docs."));
    let opened = |t: &mut D| t.with(|app| app.opened_urls.clone().unwrap_or_default());

    // A click alone opens nothing, and nothing is underlined.
    // (Elsewhere on it than the click to come, which is to be a first
    // click, not the second of two.)
    let (x, y) = printed_at(&mut t, "src/main.rs");
    let char_width = t.state(|state| state.terminal_char_width);
    t.click(x + 4.0 * char_width, y);
    t.mouse_move(x, y);
    assert_eq!(t.active_file().as_deref(), Some("notes.txt"));
    assert!(t.state(|state| state.terminal.link.is_none() && state.terminal.focused));

    // With the key held, the file under the mouse is underlined, with its
    // place; not so the word before it.
    hold_the_link_key(&mut t, true);
    let seen = t.with(move |app| {
        let state = app.window_state.as_ref().expect("the window state");
        let cell = state.terminal_cell_at(x, y);
        let line: String = app.terminals[app.active_terminal]
            .line_through(cell.0)
            .iter()
            .map(|(c, _)| *c)
            .collect();
        let rows: Vec<String> = state
            .terminal
            .buffer
            .lines
            .iter()
            .map(|row| row.text().trim_end().to_string())
            .collect();
        format!(
            "cell {cell:?}, its line {:?}, the shell in {:?}, the project {:?}, modifiers {:?}, the rows {rows:#?}",
            line.trim_end(),
            app.terminals[app.active_terminal].dir(),
            state.sidebar_root,
            state.modifiers,
        )
    });
    let cells = t
        .state(|state| state.terminal.link.clone())
        .unwrap_or_else(|| panic!("no link: {seen}"));
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].2 as usize, "src/main.rs:2:5".len());
    t.mouse_move(x - 5.0 * char_width, y);
    assert!(t.state(|state| state.terminal.link.is_none()));
    hold_the_link_key(&mut t, false);
    t.mouse_move(x, y);
    assert!(t.state(|state| state.terminal.link.is_none()));

    // A click with the key opens the file in a tab, at the place, and
    // typing goes there.
    hold_the_link_key(&mut t, true);
    t.click(x, y);
    assert_eq!(t.active_file().as_deref(), Some("src/main.rs"));
    assert_eq!(
        t.active(|editor| (editor.cursor.line, editor.cursor.index)),
        (1, 4)
    );
    assert!(!t.state(|state| state.terminal.focused));
    assert!(opened(&mut t).is_empty());

    // An address goes to the browser, without the sentence's full stop;
    // the terminal keeps the keyboard.
    let (x, y) = printed_at(&mut t, "https://");
    t.click(x, y);
    assert_eq!(opened(&mut t), ["https://example.com/docs"]);
    assert!(t.state(|state| state.terminal.focused));
    assert_eq!(t.active_file().as_deref(), Some("src/main.rs"));
    hold_the_link_key(&mut t, false);
    assert!(t.state(|state| state.terminal.link.is_none()));
}

fn terminal_tabs_can_be_reordered_by_dragging<D: Drive>() {
    let mut t = D::open(&[]);
    plain_shell(&mut t);
    t.press_key_of(Command::ToggleTerminal);
    for _ in 0..2 {
        t.press_key_of(Command::NewTerminal);
    }
    assert_eq!(t.with(|app| app.terminals.len()), 3);
    // `typed` is not changed by showing a terminal, so it gives each tab a
    // identity to check after the vector is reordered.
    t.with(|app| app.terminals[0].typed = true);

    let (from, to) = t.state(|state| {
        let first = state.terminal_tab_rect(0).unwrap();
        let last = state.terminal_tab_rect(2).unwrap();
        let y = first.1 + first.3 / 2.0;
        ((first.0 + 10.0, y), (last.0 + last.2 - 2.0, y))
    });
    t.mouse_press(from.0, from.1);
    t.mouse_move(to.0, to.1);
    let preview = t.state(|state| state.tab_drag_preview);
    assert!(matches!(
        preview.and_then(|preview| preview.target),
        Some(TabDropTarget::Terminal { .. })
    ));
    assert_eq!(
        t.with(|app| app
            .terminals
            .iter()
            .map(|terminal| terminal.typed)
            .collect::<Vec<_>>()),
        [true, false, false]
    );
    t.mouse_release(to.0, to.1);
    assert!(t.state(|state| state.tab_drag_preview.is_none()));
    assert_eq!(
        t.with(|app| app
            .terminals
            .iter()
            .map(|terminal| terminal.typed)
            .collect::<Vec<_>>()),
        [false, false, true]
    );
    assert_eq!(t.with(|app| app.active_terminal), 2);

    let (from, to) = t.state(|state| {
        let first = state.terminal_tab_rect(0).unwrap();
        let last = state.terminal_tab_rect(2).unwrap();
        let y = first.1 + first.3 / 2.0;
        ((last.0 + 10.0, y), (first.0 + 1.0, y))
    });
    t.drag(from, to);
    assert_eq!(
        t.with(|app| app
            .terminals
            .iter()
            .map(|terminal| terminal.typed)
            .collect::<Vec<_>>()),
        [true, false, false]
    );
    assert_eq!(t.with(|app| app.active_terminal), 0);

    // Ctrl-number follows the reordered tab row, and is taken by lighted
    // rather than sent to the shell that has the keyboard.
    t.press("ctrl-2");
    assert_eq!(t.with(|app| app.active_terminal), 1);
    t.press("ctrl-3");
    assert_eq!(t.with(|app| app.active_terminal), 2);
    t.press("ctrl-1");
    assert_eq!(t.with(|app| app.active_terminal), 0);
    assert!(t.with(|app| app.terminals[app.active_terminal].typed));

    // Alt-number is an editor action too: it returns the keyboard from the
    // shell to the first visible editor tab.
    t.press("alt-1");
    assert!(!t.state(|state| state.terminal.focused));
}

fn blocks_are_folded_and_open_where_they_are_needed<D: Drive>() {
    let text = "a {\n  b {\n    c\n  }\n}\nd {\n  e\n}";
    let mut t = D::open(&[("notes.txt", &format!("{text}\n"))]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press("down");
    t.press("down");
    // The block the cursor is in, then the one around it; the cursor
    // stays in sight, and steps over what is hidden.
    t.press_key_of(Command::Fold);
    assert_eq!(hidden(&mut t), [2]);
    assert_eq!(cursors(&mut t), [(1, 5)]);
    t.press_key_of(Command::Fold);
    assert_eq!(hidden(&mut t), [1, 2, 3]);
    assert_eq!(cursors(&mut t), [(0, 3)]);
    t.press("down");
    assert_eq!(cursors(&mut t)[0].0, 4);
    t.press_key_of(Command::Unfold);
    assert_eq!(t.notice().as_deref(), Some("No fold on this line"));
    t.press("up");
    assert_eq!(cursors(&mut t)[0].0, 0);
    t.press_key_of(Command::Unfold);
    assert_eq!(hidden(&mut t), [2], "the one inside is folded still");
    t.press_key_of(Command::UnfoldAll);
    assert!(hidden(&mut t).is_empty());
    t.press_key_of(Command::UnfoldAll);
    assert_eq!(t.notice().as_deref(), Some("Nothing is folded"));

    // Folds go with their lines, and what is found in one opens it.
    t.press_key_of(Command::FoldAll);
    assert_eq!(hidden(&mut t), [1, 2, 3, 6]);
    t.press_key_of(Command::DocumentStart);
    t.press("enter");
    assert_eq!(hidden(&mut t), [2, 3, 4, 7]);
    t.press_key_of(Command::Undo);
    assert_eq!(hidden(&mut t), [1, 2, 3, 6]);
    t.press_key_of(Command::Find);
    t.type_text("e");
    assert_eq!(selection(&mut t), (6, 2, 3));
    assert_eq!(hidden(&mut t), [1, 2, 3]);
    t.press("escape");

    // What is hidden is in the document all the same.
    assert_eq!(t.text(), text);
    t.type_text("f");
    t.press("primary-s");
    assert_eq!(t.disk("notes.txt"), format!("{}\n", text.replace('e', "f")));
}

fn the_window_is_zoomed_and_clicks_still_hit<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    let width = t.state(|state| state.width());
    for _ in 0..5 {
        t.press_key_of(Command::ZoomIn);
    }
    assert_eq!(t.notice().as_deref(), Some("Zoom 150%"));
    // Everything is larger, so that less has room.
    let zoomed = t.state(|state| state.width());
    assert!((zoomed * 1.5 - width).abs() < 2.0, "{zoomed} of {width}");
    t.click_tree("b.txt");
    assert_eq!(t.active_file().as_deref(), Some("b.txt"));

    t.press_key_of(Command::ZoomReset);
    assert_eq!(t.notice().as_deref(), Some("Zoom 100%"));
    assert_eq!(t.state(|state| state.width()), width);
    t.press_key_of(Command::ZoomOut);
    assert_eq!(t.notice().as_deref(), Some("Zoom 90%"));
    t.click_tree("a.txt");
    assert_eq!(t.active_file().as_deref(), Some("a.txt"));

    // No further than these.
    for _ in 0..10 {
        t.press_key_of(Command::ZoomOut);
    }
    assert_eq!(t.notice().as_deref(), Some("Zoom 50%"));
    for _ in 0..30 {
        t.press_key_of(Command::ZoomIn);
    }
    assert_eq!(t.notice().as_deref(), Some("Zoom 300%"));
    t.press_key_of(Command::ZoomReset);
    assert_eq!(t.state(|state| state.width()), width);
    assert!(!t.dirty());
}

fn changes_are_gone_through_and_taken_back<D: Drive>() {
    let text = "one\ntwo\nthree\nfour\n";
    let mut t = D::open(&[("notes.txt", text)]);
    make_repository(&mut t);
    t.open_file("notes.txt");
    t.focus_document();
    t.press_key_of(Command::NextChange);
    let notice = t.notice().expect("a notice");
    assert!(notice.starts_with("No changes since"), "{notice}");

    // A line changed and one added are marked once they are saved.
    t.type_text("1");
    t.press_key_of(Command::DocumentEnd);
    t.type_text("\nfive");
    t.press("primary-s");
    t.wait_until("the changes to be marked", |t| marked(t) == [0, 4]);
    t.press_key_of(Command::DocumentStart);
    t.press_key_of(Command::NextChange);
    assert_eq!(cursors(&mut t)[0].0, 4);
    t.press_key_of(Command::NextChange);
    assert_eq!(cursors(&mut t)[0].0, 0, "around the end");
    t.press_key_of(Command::PrevChange);
    assert_eq!(cursors(&mut t)[0].0, 4);

    // Who wrote a line, if it is committed.
    run(&mut t, Command::BlameLine);
    assert_eq!(
        t.notice().as_deref(),
        Some("This line is not committed yet")
    );
    t.press_key_of(Command::DocumentStart);
    t.press("down");
    run(&mut t, Command::BlameLine);
    let notice = t.notice().expect("a notice");
    assert!(
        notice.contains("Some One") && notice.ends_with(": first"),
        "{notice}"
    );

    // Only the change the cursor is in is taken back, as an edit.
    run(&mut t, Command::RevertChange);
    assert_eq!(
        t.notice().as_deref(),
        Some("No change here since the last commit")
    );
    t.press("up");
    run(&mut t, Command::RevertChange);
    assert_eq!(t.text(), "one\ntwo\nthree\nfour\nfive");
    assert!(t.dirty());
    run(&mut t, Command::RevertChange);
    let notice = t.notice().expect("a notice");
    assert!(notice.starts_with("Save the file first"), "{notice}");
    t.press("primary-s");
    t.wait_until("one change to be left", |t| marked(t) == [4]);
    t.press_key_of(Command::NextChange);
    run(&mut t, Command::RevertChange);
    t.press("primary-s");
    assert_eq!(t.disk("notes.txt"), text);
    t.wait_until("no change to be left", |t| marked(t).is_empty());
}

fn the_changes_of_a_file_are_shown_in_a_tab<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\ntwo\nthree\n")]);
    make_repository(&mut t);
    t.open_file("notes.txt");
    close_the_empty_document(&mut t);
    t.focus_document();
    t.press_key_of(Command::ShowDiff);
    assert_eq!(
        t.notice().as_deref(),
        Some("notes.txt has no changes since the last commit")
    );

    t.press("down");
    t.type_text("2");
    t.press("primary-s");
    t.press_key_of(Command::ShowDiff);
    // What was there and what is now, to be read only.
    assert_eq!(t.text(), "one\ntwo\n2two\nthree");
    assert_eq!(cursors(&mut t), [(1, 0)]);
    t.type_text("x");
    assert_eq!(t.text(), "one\ntwo\n2two\nthree");

    // Enter goes to the line in the file. Saved again, the tab follows,
    // and is the one shown again.
    t.press("down");
    t.press("enter");
    assert_eq!(t.active_file().as_deref(), Some("notes.txt"));
    assert_eq!(cursors(&mut t), [(1, 0)]);
    t.type_text("2");
    t.press("primary-s");
    t.press_key_of(Command::ShowDiff);
    assert_eq!(t.text(), "one\ntwo\n22two\nthree");
    assert_eq!(panes(&mut t)[0].len(), 2);
}

fn changes_are_staged_and_committed<D: Drive>() {
    let mut t = D::open(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
    make_repository(&mut t);
    t.write("a.txt", "changed\n");
    t.write("c.txt", "new\n");
    // The list of changes takes the file tree's place, and gives it back.
    t.press_key_of(Command::ShowChanges);
    let changes = ["⎇ main", "✓ Commit…", "Changes (2)", "a.txt", "c.txt"];
    t.wait_until("the changes to be listed", |t| tree(t) == changes);
    t.press_key_of(Command::ShowChanges);
    t.wait_until("the file tree", |t| tree(t) == ["a.txt", "b.txt", "c.txt"]);
    t.press_key_of(Command::ShowChanges);
    t.wait_until("the changes to be listed", |t| tree(t) == changes);

    // Space stages the file selected, and takes it back.
    for _ in 0..3 {
        t.press("down");
    }
    assert_eq!(selected(&mut t), "a.txt");
    let one_staged = [
        "⎇ main",
        "✓ Commit…",
        "Staged (1)",
        "a.txt",
        "Changes (1)",
        "c.txt",
    ];
    t.press("space");
    t.wait_until("a.txt to be staged", |t| tree(t) == one_staged);
    assert_eq!(git(&t, &["status", "--porcelain"]), "M  a.txt\n?? c.txt\n");
    t.press("space");
    t.wait_until("a.txt to be taken back", |t| tree(t) == changes);
    t.press("space");
    t.wait_until("a.txt to be staged", |t| tree(t) == one_staged);

    // What is staged is committed, and nothing else.
    t.press("home");
    t.press("down");
    t.press("enter");
    t.type_text("second");
    t.press("enter");
    t.wait_until("the commit", |t| {
        t.notice().as_deref() == Some("Committed: second")
    });
    assert_eq!(git(&t, &["log", "--format=%s"]), "second\nfirst\n");
    assert_eq!(git(&t, &["status", "--porcelain"]), "?? c.txt\n");
    t.wait_until("the list to follow", |t| {
        tree(t) == ["⎇ main", "✓ Commit…", "Changes (1)", "c.txt"]
    });

    // The file being edited is staged and taken back by one command. It
    // is committed as it was saved, which is said.
    t.open_file("c.txt");
    t.focus_document();
    run(&mut t, Command::StageFile);
    assert_eq!(t.notice().as_deref(), Some("Staged c.txt"));
    assert_eq!(git(&t, &["status", "--porcelain"]), "A  c.txt\n");
    run(&mut t, Command::StageFile);
    assert_eq!(t.notice().as_deref(), Some("Unstaged c.txt"));
    run(&mut t, Command::StageAll);
    assert_eq!(git(&t, &["status", "--porcelain"]), "A  c.txt\n");
    t.type_text("not saved ");
    run(&mut t, Command::Commit);
    t.type_text("third");
    t.press("enter");
    t.wait_until("the commit", |t| {
        t.notice().as_deref()
            == Some("Committed: third (1 unsaved file was committed as saved last)")
    });
    assert_eq!(git(&t, &["show", "HEAD:c.txt"]), "new\n");
    assert!(t.dirty());
    t.wait_until("the list to be empty", |t| {
        tree(t) == ["⎇ main", "No changes"]
    });
    run(&mut t, Command::Commit);
    assert_eq!(t.notice().as_deref(), Some("Nothing to commit"));
}

fn a_branch_is_made_and_left_again<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    make_repository(&mut t);
    t.open_file("notes.txt");
    t.focus_document();
    // A name that no branch has makes one.
    run(&mut t, Command::SwitchBranch);
    t.type_text("other");
    t.press("enter");
    t.wait_until("the new branch", |t| {
        t.notice().as_deref() == Some("Created and switched to other")
    });
    t.wait_until("its name to be shown", |t| branch(t) == "other");

    // With nothing staged, every change is committed.
    t.type_text("zero ");
    t.press("primary-s");
    run(&mut t, Command::Commit);
    t.type_text("on the other");
    t.press("enter");
    t.wait_until("the commit", |t| {
        t.notice().as_deref() == Some("Committed: on the other")
    });

    // Back on the first, the document is that branch's again.
    run(&mut t, Command::SwitchBranch);
    t.type_text("main");
    t.press("enter");
    t.wait_until("the first branch", |t| branch(t) == "main");
    assert_eq!(git(&t, &["branch", "--show-current"]), "main\n");
    t.wait_until("the file to be read again", |t| t.text() == "one");
    assert!(!t.dirty());
    assert_eq!(git(&t, &["log", "--format=%s"]), "first\n");
}

fn names_are_completed_as_they_are_typed<D: Drive>() {
    let mut t = with_server::<D>();
    open_in_server(&mut t, "src/main.rs");
    put_cursor(&mut t, "let six");
    t.type_text("do");
    wait_for_completions(&mut t);
    assert_eq!(completion(&mut t).as_deref(), Some("double"));
    // Its parameters are there to be typed over, and Tab leaves them.
    t.press("enter");
    let line = |t: &mut D| t.active(|editor| editor.lines()[editor.cursor.line].clone());
    assert_eq!(
        line(&mut t),
        "    double(n: i32)let six = add(double(1), four);"
    );
    assert_eq!(selection(&mut t), (2, 11, 17));
    t.type_text("3");
    t.press("tab");
    t.type_text("; ");
    assert_eq!(
        line(&mut t),
        "    double(3); let six = add(double(1), four);"
    );

    // Asked for with nothing typed, all there is. Escape closes the list
    // and leaves the text alone.
    t.press_key_of(Command::Complete);
    wait_for_completions(&mut t);
    let mut all = Vec::new();
    for _ in 0..3 {
        all.extend(completion(&mut t));
        t.press("down");
    }
    assert_eq!(all, ["add", "double", "main"]);
    assert_eq!(
        completion(&mut t).as_deref(),
        Some("add"),
        "not around again"
    );
    t.press("escape");
    assert_eq!(completion(&mut t), None);
    assert_eq!(
        line(&mut t),
        "    double(3); let six = add(double(1), four);"
    );

    // What is typed narrows it down, what fits nothing closes it.
    t.press_key_of(Command::Complete);
    wait_for_completions(&mut t);
    t.type_text("m");
    wait_for_completions(&mut t);
    assert_eq!(completion(&mut t).as_deref(), Some("main"));
    t.press("tab");
    assert_eq!(
        line(&mut t),
        "    double(3); main()let six = add(double(1), four);"
    );
    t.type_text("zz");
    t.wait_until("the server's answer", |t| {
        t.with(|app| app.completion_pending.is_none())
    });
    assert_eq!(completion(&mut t), None);
}

fn the_signature_shows_while_arguments_are_typed<D: Drive>() {
    let mut t = with_server::<D>();
    open_in_server(&mut t, "src/main.rs");
    put_cursor(&mut t, "let six");
    let add = "fn add(a: i32, b: i32) -> i32";
    t.type_text("add(");
    t.wait_until("the signature", |t| popup(t).contains(add));
    assert!(t.state(|state| state.signature_open()));
    // The parameter being typed stands out.
    t.wait_until("the first parameter", |t| bold(t) == "a: i32");
    t.type_text("1, ");
    t.wait_until("the second parameter", |t| bold(t) == "b: i32");
    t.type_text("2)");
    t.wait_until("the signature to go", |t| popup(t).is_empty());

    // Asked for, within the arguments of another call.
    put_cursor(&mut t, "2);");
    run(&mut t, Command::SignatureHelp);
    t.wait_until("the signature", |t| {
        popup(t).contains("fn double(n: i32) -> i32")
    });
    t.press("escape");
    assert_eq!(popup(&mut t), "");
}

fn a_name_is_explained_and_its_definition_gone_to<D: Drive>() {
    let mut t = with_server::<D>();
    open_in_server(&mut t, "src/main.rs");
    // (At its end, after characters of several bytes: a column counted in
    // those would be past it.)
    put_cursor(&mut t, "(2)");
    let place = cursors(&mut t);
    t.press_key_of(Command::ShowHover);
    t.wait_until("what it is", |t| {
        popup(t).contains("fn double(n: i32) -> i32")
    });
    t.press("escape");
    assert_eq!(popup(&mut t), "");

    t.press_key_of(Command::GotoDefinition);
    t.wait_until("the definition", |t| {
        t.active_file().as_deref() == Some("src/math.rs")
    });
    assert_eq!(cursors(&mut t), [(0, 3)]);
    t.press_key_of(Command::GoBack);
    assert_eq!(t.active_file().as_deref(), Some("src/main.rs"));
    assert_eq!(cursors(&mut t), place);
    t.press_key_of(Command::GoBack);
    assert_eq!(t.notice().as_deref(), Some("Nowhere to go back to"));

    // Where there is none, nothing moves.
    put_cursor(&mut t, "let six");
    let place = cursors(&mut t);
    t.press_key_of(Command::GotoDefinition);
    t.wait_until("the answer", |t| {
        t.notice().as_deref() == Some("No definition found")
    });
    assert_eq!(cursors(&mut t), place);

    // A file that no server knows.
    t.open_file("notes.txt");
    t.press_key_of(Command::GotoDefinition);
    assert_eq!(
        t.notice().as_deref(),
        Some("No language server for this file")
    );
}

fn functions_are_found_by_their_names<D: Drive>() {
    let mut t = with_server::<D>();
    open_in_server(&mut t, "src/math.rs");
    // Those of the file, as it is now: one was just typed.
    t.type_text("fn new() {}\n");
    t.press_key_of(Command::GotoSymbol);
    t.wait_until("the file's functions", palette_open);
    assert_eq!(found(&mut t), 3);
    t.type_text("add");
    assert_eq!(found(&mut t), 1);
    t.press("enter");
    assert_eq!(selection(&mut t), (5, 3, 6));

    // Those of the project are looked for by the server.
    t.press_key_of(Command::GotoProjectSymbol);
    assert_eq!(found(&mut t), 0);
    t.type_text("mai");
    t.wait_until("the project's functions", |t| found(t) == 1);
    t.press("enter");
    assert_eq!(t.active_file().as_deref(), Some("src/main.rs"));
    assert_eq!(selection(&mut t), (0, 3, 7));
    t.press_key_of(Command::GoBack);
    assert_eq!(t.active_file().as_deref(), Some("src/math.rs"));
    assert_eq!(cursors(&mut t), [(5, 6)]);
}

fn a_name_is_found_and_changed_wherever_it_is_used<D: Drive>() {
    let mut t = with_server::<D>();
    open_in_server(&mut t, "src/main.rs");
    let (main, math) = (t.disk("src/main.rs"), t.disk("src/math.rs"));
    // In a file that is open, saved with it, and in one that is not.
    put_cursor(&mut t, "(2)");
    t.press_key_of(Command::RenameSymbol);
    t.type_text("twice");
    t.press("enter");
    t.wait_until("the new name", |t| {
        t.notice().as_deref() == Some("Renamed 3 places in 2 files")
    });
    assert!(!t.dirty());
    assert_eq!(t.disk("src/main.rs"), main.replace("double", "twice"));
    assert_eq!(t.disk("src/math.rs"), math.replace("double", "twice"));

    // What the server refuses is said, and changes nothing.
    t.press_key_of(Command::RenameSymbol);
    t.type_text("2x");
    t.press("enter");
    t.wait_until("the server to refuse", |t| {
        t.notice().as_deref() == Some("Cannot rename: 2x is not a name")
    });
    assert_eq!(t.disk("src/main.rs"), main.replace("double", "twice"));

    // Everywhere it is used is listed, and gone to.
    t.press_key_of(Command::FindReferences);
    t.wait_until("the places it is used", palette_open);
    assert_eq!(found(&mut t), 3);
    t.type_text("math");
    assert_eq!(found(&mut t), 1);
    t.press("enter");
    assert_eq!(t.active_file().as_deref(), Some("src/math.rs"));
    assert_eq!(selection(&mut t), (0, 3, 8));

    // With both open, each is changed in its tab, and one change there.
    t.wait_until("the server to have the file", in_server);
    t.press_key_of(Command::RenameSymbol);
    t.type_text("double");
    t.press("enter");
    t.wait_until("the old name", |t| {
        t.notice().as_deref() == Some("Renamed 3 places in 2 files")
    });
    assert_eq!(t.disk("src/main.rs"), main);
    assert_eq!(t.disk("src/math.rs"), math);
    t.open_file("src/main.rs");
    t.press_key_of(Command::Undo);
    assert_eq!(format!("{}\n", t.text()), main.replace("double", "twice"));
}

fn problems_are_gone_through_and_fixed<D: Drive>() {
    let mut t = with_server::<D>();
    run(&mut t, Command::ShowProblems);
    assert_eq!(
        t.notice().as_deref(),
        Some("No problems (no language server is running)")
    );
    t.write("src/math.rs", "// wrong\n");
    open_in_server(&mut t, "src/main.rs");
    t.type_text("// é𝄞 maybe\n// wrong\n");
    let problems = |t: &mut D| t.active(|editor| editor.diagnostics.len());
    t.wait_until("the problems typed", |t| problems(t) == 2);

    // One after the other, and around.
    let (vague, wrong) = ((0, 10, 15), (1, 3, 8));
    t.press_key_of(Command::NextProblem);
    assert_eq!(selection(&mut t), vague);
    t.press_key_of(Command::NextProblem);
    assert_eq!(selection(&mut t), wrong);
    t.press_key_of(Command::NextProblem);
    assert_eq!(selection(&mut t), vague);
    t.press_key_of(Command::PrevProblem);
    assert_eq!(selection(&mut t), wrong);

    // The project's are listed, those of files that are not open too:
    // errors first.
    run(&mut t, Command::ShowProblems);
    assert_eq!(found(&mut t), 3);
    t.press("down");
    t.press("enter");
    assert_eq!(t.active_file().as_deref(), Some("src/math.rs"));
    assert_eq!(selection(&mut t), (0, 3, 8));
    t.press_key_of(Command::GoBack);
    assert_eq!(t.active_file().as_deref(), Some("src/main.rs"));

    // The server offers to fix one. The change is not saved.
    t.press_key_of(Command::NextProblem);
    assert_eq!(selection(&mut t), vague);
    t.press_key_of(Command::CodeActions);
    t.wait_until("what can be done", palette_open);
    assert_eq!(found(&mut t), 2);
    t.press("enter");
    assert_eq!(
        t.active(|editor| editor.lines()[0].clone()),
        "// é𝄞 certainly"
    );
    assert!(t.dirty());
    t.wait_until("the problem to be gone", |t| problems(t) == 1);

    // A command of the server's has the editor change the text.
    t.press_key_of(Command::NextProblem);
    assert_eq!(selection(&mut t), wrong);
    t.press_key_of(Command::CodeActions);
    t.wait_until("what can be done", palette_open);
    t.type_text("shout");
    assert_eq!(found(&mut t), 1);
    t.press("enter");
    t.wait_until("the server's change", |t| {
        t.active(|editor| editor.lines()[1] == "// WRONG")
    });
    t.wait_until("no problem to be left", |t| problems(t) == 0);
    t.press_key_of(Command::NextProblem);
    assert_eq!(t.notice().as_deref(), Some("No problems in this file"));
}

fn a_document_and_a_part_of_it_are_formatted<D: Drive>() {
    let mut t = with_server::<D>();
    t.write("src/main.rs", "// one  \n// é𝄞  \n// three  \n");
    open_in_server(&mut t, "src/main.rs");
    run(&mut t, Command::FormatSelection);
    assert_eq!(t.notice().as_deref(), Some("Select the text to format"));
    t.press("down");
    t.press("shift-end");
    run(&mut t, Command::FormatSelection);
    assert_eq!(t.text(), "// one  \n// é𝄞\n// three  ");

    t.press_key_of(Command::FormatDocument);
    assert_eq!(t.text(), "// one\n// é𝄞\n// three");
    t.press_key_of(Command::FormatDocument);
    assert_eq!(t.notice().as_deref(), Some("Nothing to format"));
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "// one  \n// é𝄞\n// three  ");

    // The server is given what was typed last, and refuses it.
    t.type_text("fn (");
    let text = t.text();
    t.press_key_of(Command::FormatDocument);
    assert_eq!(
        t.notice().as_deref(),
        Some("Not formatted: a function has no name")
    );
    assert_eq!(t.text(), text);
}

/// Asked for again while it is open, the file got the settings it did not
/// have yet, on the disk: the tab's unsaved changes were then in conflict
/// with it, and saving was refused.
fn the_settings_file_is_not_written_behind_its_tab<D: Drive>() {
    let mut t = D::open(&[]);
    t.press_key_of(Command::OpenSettings);
    t.focus_document();
    let path = t.active(|editor| editor.source.clone()).expect("a file");
    t.press("primary-a");
    t.type_text("zoom = 100\n");
    t.press("primary-s");
    t.type_text("minimap = false");
    t.press_key_of(Command::OpenSettings);
    let disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(disk.trim_end(), "zoom = 100");
    assert!(t.dirty());
    t.focus_document();
    t.press("primary-s");
    let notice = t.notice().expect("a word");
    assert!(notice.starts_with("Settings applied"), "{notice}");
}

/// A server set for a language takes the place of the one that runs, and
/// what that one said goes with it.
fn the_language_server_is_the_one_the_settings_name<D: Drive>() {
    let mut t = with_server::<D>();
    open_in_server(&mut t, "src/math.rs");
    let running = |t: &mut D| t.with(|app| app.lsp_server.clone().unwrap_or_default());
    assert!(running(&mut t).starts_with("rust-analyzer "));
    t.press("primary-end");
    t.type_text("\nwrong");
    t.wait_until("the error to be marked", |t| {
        t.active(|editor| !editor.diagnostics.is_empty())
    });

    let set = |t: &mut D, servers: &str| {
        t.press_key_of(Command::OpenSettings);
        t.focus_document();
        t.press("primary-a");
        let servers = servers.to_string();
        t.with(move |app| {
            let doc = app.window_state.as_ref().unwrap().active_doc();
            app.editors[doc].paste(&servers);
            app.sync_active_after_edit();
        });
        t.press("primary-s");
        let notice = t.notice().expect("a word");
        assert!(notice.starts_with("Settings applied"), "{notice}");
        t.open_file("src/math.rs");
        t.focus_document();
    };
    // None: the document is in no server, and nothing is marked in it.
    set(&mut t, "servers.rust = []\n");
    assert!(!in_server(&mut t));
    assert!(t.active(|editor| editor.diagnostics.is_empty()));
    assert!(t.with(|app| app.lsp_clients.is_empty() && app.problems.is_empty()));
    // Another: it is told of the document as it is, and marks it.
    set(&mut t, "[servers]\nrust = [\"other\", \"--stdio\"]\n");
    t.wait_until("the other server to have the file", in_server);
    assert!(running(&mut t).starts_with("other --stdio "));
    t.wait_until("the error to be marked again", |t| {
        t.active(|editor| !editor.diagnostics.is_empty())
    });
    // The usual one again.
    set(&mut t, "# servers.rust = []\n");
    t.wait_until("the usual server to have the file", in_server);
    assert!(running(&mut t).starts_with("rust-analyzer "));
    assert_eq!(t.with(|app| app.lsp_clients.len()), 1);
}

fn a_language_pack_is_downloaded_and_used_at_once<D: Drive>() {
    use crate::pack_source::toy;
    let mut t = D::open(&[("a.sveltetoy", "<p class=\"x\">hi</p>\n")]);
    t.open_file("a.sveltetoy");
    let colored =
        |t: &mut D| t.state(|state| !state.views[state.active].highlighter.line(0).is_empty());
    assert!(!colored(&mut t));

    // The tests' pack under another name, for other files: what is
    // installed is the process's, and other tests have Svelte files.
    let archive = toy::archive(&[
        ("extension.toml", b"version = \"1.0\""),
        (
            "grammars/svelte.wasm",
            include_bytes!("../../tests/packs/svelte/grammars/svelte.wasm"),
        ),
        (
            "languages/sveltetoy/config.toml",
            b"grammar = \"svelte\"\npath_suffixes = [\"sveltetoy\"]",
        ),
        (
            "languages/sveltetoy/highlights.scm",
            include_bytes!("../../tests/packs/svelte/languages/svelte/highlights.scm"),
        ),
    ]);
    let offer = toy::offer("sveltetoy", "1.0", &archive);
    let address = toy::serve(&offer, archive);
    t.with(move |app| app.pack_source = address);
    let listed = |t: &mut D| {
        t.state(|state| match &state.palette.as_ref()?.mode {
            PaletteMode::Packs { shown, .. } => shown.first().cloned(),
            _ => None,
        })
    };
    run(&mut t, Command::GetLanguagePack);
    t.wait_until("the packs to be listed", |t| listed(t).is_some());
    assert_eq!(listed(&mut t).as_deref(), Some("SVELTETOY"));
    t.press("enter");
    t.wait_until("the pack", |t| {
        t.notice().as_deref() == Some("SVELTETOY is installed")
    });
    // The file that was open all along has its colors.
    assert!(colored(&mut t));

    run(&mut t, Command::GetLanguagePack);
    t.wait_until("the packs to be listed", |t| listed(t).is_some());
    assert_eq!(listed(&mut t).as_deref(), Some("SVELTETOY  (installed)"));
    t.press("escape");

    // Nobody there: said, and the palette does not wait for ever.
    t.with(|app| app.pack_source = "http://127.0.0.1:1".to_string());
    run(&mut t, Command::GetLanguagePack);
    t.wait_until("the failure", |t| {
        t.notice()
            .is_some_and(|n| n.starts_with("Could not look for language packs"))
    });
    assert!(t.state(|state| state.palette.is_none()));
}

// (The indentation, the fonts and the ligatures are the process's, not the
// window's: set here, other tests that run meanwhile would have them.)
fn settings_are_applied_when_their_file_is_saved<D: Drive>() {
    let mut t = D::open(&[]);
    let in_force = |t: &mut D| t.state(|state| (state.minimap, state.font_size));
    let (minimap, size) = in_force(&mut t);
    assert!(minimap);
    // The file is made with everything there is to set in it.
    t.press_key_of(Command::OpenSettings);
    assert!(t.active_file().expect("a file").ends_with("settings.toml"));
    assert!(t.text().contains("\nword_wrap = true\n"));
    assert!(t.text().contains("\n# theme = "));
    t.focus_document();

    set_in_file(&mut t, "minimap", "false");
    set_in_file(&mut t, "font_size", "20");
    assert_eq!(
        in_force(&mut t),
        (true, size),
        "applied before it was saved"
    );
    t.press("primary-s");
    assert!(t.notice().expect("a word").starts_with("Settings applied"));
    assert_eq!(in_force(&mut t), (false, 20.0));

    // What cannot be is marked as it is typed. Saved, the setting has its
    // default, and the others are as they say.
    set_in_file(&mut t, "font_size", "99");
    t.press_key_of(Command::NextProblem);
    let marked = t.active(|editor| editor.selected_text());
    assert_eq!(marked.as_deref(), Some("99"));
    t.press("primary-s");
    let notice = t.notice().expect("what is wrong");
    assert!(
        notice.starts_with("Settings: font_size must be a number from 8 to 40, not 99 (line "),
        "{notice}"
    );
    assert_eq!(in_force(&mut t), (false, size));

    // A file that cannot be read at all changes nothing.
    set_in_file(&mut t, "font_size", "20");
    t.press("primary-s");
    // (The quote that is added for the one typed is deleted.)
    set_in_file(&mut t, "font_size", "\"30");
    t.press("delete");
    t.press("primary-s");
    let notice = t.notice().expect("what is wrong");
    assert!(notice.ends_with("nothing changed"), "{notice}");
    assert_eq!(in_force(&mut t), (false, 20.0));
    set_in_file(&mut t, "font_size", "30");
    t.press("primary-s");
    assert_eq!(in_force(&mut t), (false, 30.0));
    t.press_key_of(Command::NextProblem);
    assert_eq!(t.notice().as_deref(), Some("No problems in this file"));
}

fn what_is_set_from_within_is_written_to_the_settings<D: Drive>() {
    let long = "word ".repeat(200);
    let mut t = D::open(&[("long.txt", &long)]);
    t.press_key_of(Command::OpenSettings);
    t.focus_document();
    t.type_text("# Mine.\n");
    t.press("primary-s");

    // How many rows the first line takes.
    let rows = |t: &mut D| {
        t.state(|state| {
            let runs = state.views[state.active].text_buffer.layout_runs();
            runs.filter(|run| run.line_i == 0).count()
        })
    };
    t.open_file("long.txt");
    assert!(rows(&mut t) > 1);
    t.press_key_of(Command::ToggleWordWrap);
    assert_eq!(rows(&mut t), 1);
    t.press_key_of(Command::ZoomIn);

    // The file says so, where it is open too, and keeps what else is in
    // it.
    t.press_key_of(Command::OpenSettings);
    t.wait_until("the file to be read again", |t| {
        let text = t.text();
        text.contains("\nword_wrap = false\n") && text.contains("\nzoom = 110\n")
    });
    assert!(t.text().starts_with("# Mine.\n"));
    assert!(!t.dirty());

    // Saved as it is, it changes nothing.
    t.press("primary-s");
    assert!(!t.state(|state| state.word_wrap));
    t.press_key_of(Command::ToggleWordWrap);
    t.open_file("long.txt");
    assert!(rows(&mut t) > 1);
}

fn keys_are_bound_in_the_keymap_file<D: Drive>() {
    let mut t = D::open(&[]);
    run(&mut t, Command::OpenKeymap);
    assert!(t.active_file().expect("a file").ends_with("keymap.json"));
    assert_eq!(t.text(), "{\n}");
    t.focus_document();
    let wraps = |t: &mut D| t.state(|state| state.word_wrap);
    t.press("f7");
    assert!(wraps(&mut t), "F7 does something already");

    // A key bound, one taken away, and one to a command there is not,
    // which is said; the others are bound all the same.
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    t.press_key_of(Command::SelectAll);
    t.type_text(&format!(
        r#"{{ "f7": "toggle-word-wrap", "{primary}-n": null, "f6": "no-such" }}"#
    ));
    t.press("primary-s");
    let notice = t.notice().expect("what is wrong");
    assert!(notice.ends_with("unknown command 'no-such'"), "{notice}");
    t.press("f7");
    assert!(!wraps(&mut t));
    let documents = t.with(|app| app.editors.len());
    t.press("primary-n");
    assert_eq!(t.with(|app| app.editors.len()), documents);

    // The palette shows the new key, and runs the command as well.
    t.press_key_of(Command::ShowPalette);
    t.type_text("toggle word wrap");
    let row = t.state(|state| {
        let palette = state.palette.as_ref().expect("the palette");
        state.palette_labels[palette.matches[palette.selected]]
            .1
            .clone()
    });
    assert!(row.ends_with(" F7"), "{row}");
    t.press("enter");
    assert!(!palette_open(&mut t));
    assert!(wraps(&mut t));

    // 0.13.0: saved with a bracket missing, in the middle of editing it,
    // it took every key of the user's away.
    t.press("end");
    t.press("backspace");
    t.press("primary-s");
    let notice = t.notice().expect("what is wrong");
    assert!(notice.contains("not valid JSON"), "{notice}");
    assert!(notice.ends_with("nothing changed"), "{notice}");
    t.press("f7");
    assert!(!wraps(&mut t));
    t.press("f7");

    // Emptied, all is as it was.
    t.press_key_of(Command::SelectAll);
    t.press("backspace");
    t.press("primary-s");
    assert_eq!(t.notice().as_deref(), Some("Keymap applied"));
    t.press("f7");
    assert!(wraps(&mut t));
    t.press("primary-n");
    assert_eq!(t.with(|app| app.editors.len()), documents + 1);
}

fn a_word_expands_into_a_snippet<D: Drive>() {
    let mut t = D::open(&[("a.rs", ""), ("notes.txt", "")]);
    run(&mut t, Command::OpenSnippets);
    assert!(t.active_file().expect("a file").ends_with("snippets.json"));
    assert!(t.text().contains("\"todo\""), "an example to start from");
    t.focus_document();
    t.press_key_of(Command::SelectAll);
    t.type_text(
        r#"{ "*": { "todo": "TODO(${1:me}): $0", "bad": 5 }, "rust": { "pfn": ["pub fn ${1:name}($2) {", "\t$0", "}"] } }"#,
    );
    t.press("primary-s");
    assert_eq!(
        t.notice().as_deref(),
        Some("Snippets: \"bad\" must be text or a list of lines")
    );

    // 0.13.0: saved with a bracket missing, it left no snippets at all.
    t.press("end");
    t.press("backspace");
    t.press("primary-s");
    let notice = t.notice().expect("what is wrong");
    assert!(notice.ends_with("nothing changed"), "{notice}");

    // Tab expands the word, and goes from one place to fill in to the
    // next; Shift+Tab goes back.
    t.open_file("a.rs");
    t.focus_document();
    t.type_text("pfn\t");
    assert_eq!(t.text(), "pub fn name() {\n    \n}");
    assert_eq!(selection(&mut t), (0, 7, 11));
    t.type_text("area\tside: f64");
    t.press("shift-tab");
    assert_eq!(selection(&mut t), (0, 7, 11));
    t.type_text("size\t\tside");
    assert_eq!(t.text(), "pub fn size(side: f64) {\n    side\n}");

    // A language's own are only its, the others are every file's.
    t.open_file("notes.txt");
    t.focus_document();
    t.type_text("pfn\t");
    assert_eq!(t.text().trim_end(), "pfn");
    t.type_text("todo\tyou\tall");
    assert!(t.text().ends_with("TODO(you): all"), "{}", t.text());
}

fn the_selection_grows_by_the_syntax_and_shrinks_again<D: Drive>() {
    let mut t = D::open(&[("main.rs", "fn main() {\n    call(one, [two]);\n}\n")]);
    t.open_file("main.rs");
    t.focus_document();
    put_cursor(&mut t, "wo]");
    let selected = |t: &mut D| t.active(|editor| editor.selected_text());
    let mut grown = Vec::new();
    for _ in 0..5 {
        t.press_key_of(Command::ExpandSelection);
        grown.push(selected(&mut t).expect("a selection"));
    }
    let larger = [
        "two",
        "[two]",
        "one, [two]",
        "(one, [two])",
        "call(one, [two])",
    ];
    assert_eq!(grown, larger);
    for larger in larger.iter().rev().skip(1) {
        t.press_key_of(Command::ShrinkSelection);
        assert_eq!(selected(&mut t).as_deref(), Some(*larger));
    }
    // To where the cursor was, and no further.
    for _ in 0..2 {
        t.press_key_of(Command::ShrinkSelection);
        assert_eq!(selected(&mut t), None);
        assert_eq!(cursors(&mut t), [(1, 16)]);
    }
}

fn brackets_are_gone_between<D: Drive>() {
    let mut t = D::open(&[("main.rs", "fn main() {\n    call(\")\", [two]);\n}\n")]);
    t.open_file("main.rs");
    t.focus_document();
    // There and back. (The one in the string is none.)
    put_cursor(&mut t, "(\")\"");
    t.press_key_of(Command::GotoBracket);
    assert_eq!(cursors(&mut t), [(1, 20)]);
    t.press_key_of(Command::GotoBracket);
    assert_eq!(cursors(&mut t), [(1, 8)]);
    // Away from any, to the pair around; from its start, over lines.
    put_cursor(&mut t, "call");
    t.press_key_of(Command::GotoBracket);
    assert_eq!(cursors(&mut t), [(0, 10)]);
    t.press_key_of(Command::GotoBracket);
    assert_eq!(cursors(&mut t), [(2, 1)]);
}

fn a_markdown_file_is_previewed<D: Drive>() {
    let mut t = D::open(&[
        ("a.md", "# Title\n\nSome **bold** words\n"),
        ("b.txt", "b\n"),
    ]);
    t.open_file("a.md");
    close_the_empty_document(&mut t);
    t.focus_document();
    t.press_key_of(Command::TogglePreview);
    let previews = |t: &mut D| t.active(|editor| editor.preview.is_some());
    assert!(previews(&mut t));
    assert!(t.text().contains("Title"), "{}", t.text());
    assert!(t.text().contains("Some bold words"), "{}", t.text());
    let text = t.text();
    t.type_text("x");
    assert_eq!(t.text(), text, "typed into a preview");

    // It follows what is typed in the file.
    t.press_key_of(Command::PrevTab);
    assert!(!previews(&mut t));
    t.type_text("New\n\n");
    t.press_key_of(Command::NextTab);
    assert!(previews(&mut t));
    assert!(t.text().starts_with("New"), "{}", t.text());

    // Closed from itself, or from the file.
    t.press_key_of(Command::TogglePreview);
    assert_eq!(t.active_file().as_deref(), Some("a.md"));
    assert_eq!(panes(&mut t)[0].len(), 1);
    t.press_key_of(Command::TogglePreview);
    t.press_key_of(Command::PrevTab);
    t.press_key_of(Command::TogglePreview);
    assert_eq!(t.active_file().as_deref(), Some("a.md"));
    assert_eq!(panes(&mut t), [["a.md"]]);

    t.open_file("b.txt");
    t.press_key_of(Command::TogglePreview);
    assert_eq!(
        t.notice().as_deref(),
        Some("Preview is for Markdown and SVG files")
    );
}

fn an_agents_changes_are_accepted_and_rejected<D: Drive>() {
    let mut t = D::open(&[("a.txt", "one\ntwo\n"), ("b.txt", "three\n")]);
    t.open_file("a.txt");
    close_the_empty_document(&mut t);
    t.focus_document();
    t.press_key_of(Command::AcceptChange);
    assert_eq!(
        t.notice().as_deref(),
        Some("No proposed change is waiting for this file")
    );

    // To a file that is open and one that is not, each shown in a tab.
    // Nothing is changed until the user accepts.
    let both = [("a.txt", "two", "TWO"), ("b.txt", "three", "THREE")];
    let id = propose(&mut t, &both);
    assert_eq!(panes(&mut t)[0].len(), 3);
    assert_eq!(t.text(), "three\nTHREE");
    assert_eq!(t.disk("a.txt"), "one\ntwo\n");
    t.press_key_of(Command::AcceptChange);
    assert_eq!(t.notice().as_deref(), Some("Accepted the proposed change"));
    assert_eq!(panes(&mut t), [["a.txt"]]);
    assert_eq!(t.disk("a.txt"), "one\nTWO\n");
    assert_eq!(t.disk("b.txt"), "THREE\n");
    assert_eq!(decision(&mut t, id)["status"], "accepted");

    // Among changes that are not saved, it is not saved either, and is
    // undone by itself.
    t.type_text("zero ");
    propose(&mut t, &[("a.txt", "TWO", "2")]);
    t.press_key_of(Command::AcceptChange);
    assert_eq!(t.text(), "zero one\n2");
    assert!(t.dirty());
    assert_eq!(t.disk("a.txt"), "one\nTWO\n");
    t.press_key_of(Command::Undo);
    assert_eq!(t.text(), "zero one\nTWO");

    // Rejected, also from the file's own tab.
    let id = propose(&mut t, &[("a.txt", "TWO", "2")]);
    t.open_file("a.txt");
    run(&mut t, Command::RejectChange);
    assert_eq!(panes(&mut t), [["a.txt"]]);
    assert_eq!(decision(&mut t, id)["status"], "rejected");

    // With a reason, told to the agent that waits for it.
    let id = propose(&mut t, &[("a.txt", "TWO", "2")]);
    let arguments = json!({ "id": id, "wait_seconds": 20 });
    let waiting = start_call(&mut t, "proposal_status", arguments);
    t.wait_until("the agent to wait", |t| {
        t.with(|app| !app.waiters.is_empty())
    });
    t.press_key_of(Command::RejectChangeWithReason);
    t.type_text("too short");
    assert!(!waiting.is_finished(), "told before it was decided");
    t.press("enter");
    let told = answer_to(&mut t, waiting);
    assert_eq!(told["reason"], "the user rejected it: too short");
    assert_eq!(t.text(), "zero one\nTWO");
}

fn an_agents_question_is_answered<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "")]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press_key_of(Command::AnswerAgent);
    assert_eq!(
        t.notice().as_deref(),
        Some("No agent is waiting for an answer")
    );

    // It does not take the keyboard from who is typing.
    let question = json!({ "question": "Which?", "choices": ["this", "that"] });
    let asking = start_call(&mut t, "ask_user", question.clone());
    let waits = |t: &mut D| t.with(|app| app.question_status_line().is_some());
    t.wait_until("the question", waits);
    t.type_text("that\n");
    assert_eq!(t.text(), "that\n");

    // Escape leaves it waiting.
    t.press_key_of(Command::AnswerAgent);
    assert_eq!(found(&mut t), 2);
    t.press("escape");
    assert!(waits(&mut t));
    t.press_key_of(Command::AnswerAgent);
    t.press("down");
    t.press("enter");
    assert_eq!(
        answer_to(&mut t, asking),
        json!({ "status": "answered", "answer": "that" })
    );
    assert!(!waits(&mut t));

    // An answer of the user's own.
    let asking = start_call(&mut t, "ask_user", question);
    t.wait_until("the question", waits);
    t.press_key_of(Command::AnswerAgent);
    t.type_text("neither one");
    t.press("enter");
    assert_eq!(answer_to(&mut t, asking)["answer"], "neither one");
    assert_eq!(t.text(), "that\n");
}

fn a_selection_is_sent_to_the_agent<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\ntwo\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    let listen = start_call(&mut t, "channel_listen", json!({}));
    let last = answer_to(&mut t, listen)["last"].clone();
    let listening = start_call(&mut t, "channel_listen", json!({ "after": last }));
    t.wait_until("the agent to listen", |t| {
        t.with(|app| !app.listeners.is_empty())
    });

    t.press("down");
    t.press("shift-end");
    t.press_key_of(Command::SendToAgent);
    t.type_text("Look at this");
    t.press("enter");
    assert_eq!(t.notice().as_deref(), Some("Sent to the agent"));
    let told = answer_to(&mut t, listening);
    assert_eq!(
        told["messages"][0]["content"],
        "Look at this\n\nThe user's selection, notes.txt, line 2:\n```\ntwo\n```"
    );

    // With none listening, that is said.
    t.press_key_of(Command::SendToAgent);
    t.type_text("Hello?");
    t.press("enter");
    let notice = t.notice().expect("a word");
    assert!(notice.starts_with("No agent is listening"), "{notice}");
    assert_eq!(t.text(), "one\ntwo");
}

/// (What would be started is looked at, and not started: it would be a
/// lighted with the user's own files.)
fn a_new_window_is_another_lighted<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    let before = panes(&mut t);
    t.press_key_of(Command::NewWindow);
    assert_eq!(t.with(|app| app.new_windows.clone()), [["--new-window"]]);
    assert_eq!(panes(&mut t), before);
    assert_eq!(t.notice(), None);
}

fn quitting_keeps_or_asks_about_unsaved_changes<D: Drive>() {
    let mut t = D::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    t.focus_document();
    // Whether the command quits. (Taken back at once: the self-test would
    // end with it.)
    let quits = |t: &mut D| {
        let quits = t.with(|app| {
            app.run_command(Command::Quit);
            std::mem::take(&mut app.should_quit)
        });
        t.settle();
        quits
    };
    t.with(|app| app.settings.hot_exit = false);
    t.type_text("unsaved words ");
    assert!(!quits(&mut t));
    assert!(t.asking(), "quitting would lose the changes");
    t.press("escape");
    assert!(!t.asking());
    assert!(t.dirty());

    // With hot exit they are kept among lighted's own files, and the
    // file is left alone.
    let user = crate::platform::sandbox::dir().expect("the sandbox");
    t.with(|app| app.settings.hot_exit = true);
    let quit = quits(&mut t);
    assert!(quit, "{:?}", t.notice());
    assert!(!t.asking());
    assert!(holds(&user, "unsaved words one"), "the changes are lost");
    assert_eq!(t.disk("notes.txt"), "one\n");

    t.with(|app| app.settings.hot_exit = false);
    t.press("primary-s");
    assert!(quits(&mut t), "with nothing to lose");
}

/// Whether a file in `folder`, or in those in it, has `text` in it.
fn holds(folder: &std::path::Path, text: &str) -> bool {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.path()).any(|path| {
        if path.is_dir() {
            return holds(&path, text);
        }
        std::fs::read_to_string(&path).is_ok_and(|held| held.contains(text))
    })
}

/// A call of an agent's that waits for its answer.
type Call = std::thread::JoinHandle<Result<Value, socket::CallError>>;

/// Have an agent working in the project's folder call a tool, over
/// lighted's socket as `lighted --mcp` does.
fn start_call<D: Drive>(t: &mut D, tool: &'static str, arguments: Value) -> Call {
    let folder = t.folder().to_path_buf();
    let socket = socket::sockets().pop().expect("the app's socket");
    std::thread::spawn(move || {
        let patience = std::time::Duration::from_secs(30);
        socket::call(&socket, tool, &arguments, &folder, patience)
    })
}

/// What it is answered.
fn answer_to<D: Drive>(t: &mut D, call: Call) -> Value {
    t.wait_until("the agent's answer", |_| call.is_finished());
    call.join().expect("the call").expect("an answer")
}

/// Have an agent propose changes: in which file, what text becomes what.
/// Returns the proposal's id.
fn propose<D: Drive>(t: &mut D, changes: &[(&str, &str, &str)]) -> u64 {
    let edits: Vec<Value> = changes
        .iter()
        .map(|(path, old, new)| json!({ "path": path, "old_text": old, "new_text": new }))
        .collect();
    let arguments = json!({ "summary": "Other words", "edits": edits });
    let call = start_call(t, "propose_change", arguments);
    let said = answer_to(t, call);
    let said = said.as_str().expect("words");
    let id = said
        .split_whitespace()
        .nth(1)
        .and_then(|id| id.parse().ok());
    id.unwrap_or_else(|| panic!("no id in: {said}"))
}

/// What the agent is told became of proposal `id`.
fn decision<D: Drive>(t: &mut D, id: u64) -> Value {
    let call = start_call(t, "proposal_status", json!({ "id": id }));
    answer_to(t, call)
}

/// Set `key` to `value` in the settings file, which has the keyboard, by
/// typing over its line.
fn set_in_file<D: Drive>(t: &mut D, key: &str, value: &str) {
    put_cursor(t, &format!("{key} = "));
    t.press("shift-end");
    t.type_text(&format!("{key} = {value}"));
}

/// lighted on a small Rust project, with a language server for it: the
/// scenarios' own (see `toy_server`), the same on every machine.
fn with_server<D: Drive>() -> D {
    let mut t = D::open(&[
        ("Cargo.toml", ""),
        ("notes.txt", "double\n"),
        (
            "src/main.rs",
            "fn main() {\n    \
             let four = /* é𝄞 */ double(2);\n    \
             let six = add(double(1), four);\n\
             }\n",
        ),
        (
            "src/math.rs",
            "fn double(n: i32) -> i32 {\n    \
             n * 2\n\
             }\n\
             \n\
             fn add(a: i32, b: i32) -> i32 {\n    \
             a + b\n\
             }\n",
        ),
    ]);
    t.with(|app| app.start_server = Some(toy_server::start));
    t
}

/// Open a file, with the keyboard, and wait for the server to have it.
fn open_in_server<D: Drive>(t: &mut D, path: &str) {
    t.open_file(path);
    t.focus_document();
    t.wait_until("the server to have the file", in_server);
}

/// Whether the document that has the keyboard is open in a server.
fn in_server<D: Drive>(t: &mut D) -> bool {
    t.with(|app| app.lsp_uri.is_some())
}

/// Put the cursor before the first `text` of the document.
fn put_cursor<D: Drive>(t: &mut D, text: &str) {
    let text = text.to_string();
    t.with(move |app| {
        let state = app.window_state.as_ref().expect("the window state");
        let lines = app.editors[state.active_doc()].lines().iter().enumerate();
        let (line, index) = lines
            .filter_map(|(line, shown)| Some((line, shown.find(&text)?)))
            .next()
            .unwrap_or_else(|| panic!("no {text} in the document"));
        app.select_in_active(line, index, index);
    });
    t.settle();
}

/// Wait for the list of completions, with nothing newer on its way.
fn wait_for_completions<D: Drive>(t: &mut D) {
    t.wait_until("the completions", |t| {
        t.with(|app| app.completion_pending.is_none()) && completion(t).is_some()
    });
}

/// The completion selected, if they are listed.
fn completion<D: Drive>(t: &mut D) -> Option<String> {
    t.state(|state| Some(state.selected_completion()?.label.clone()))
}

/// What the popup says (of a name, or the call being typed), if it shows.
fn popup<D: Drive>(t: &mut D) -> String {
    t.state(|state| {
        let lines = state.hover.iter().flat_map(|hover| &hover.buffer.lines);
        let lines: Vec<&str> = lines.map(|line| line.text()).collect();
        lines.join("\n")
    })
}

/// What of it is bold.
fn bold<D: Drive>(t: &mut D) -> String {
    t.state(|state| {
        let lines = state.hover.iter().flat_map(|hover| &hover.buffer.lines);
        lines
            .flat_map(|line| {
                let is_bold = |at| line.attrs_list().get_span(at).weight == glyphon::Weight::BOLD;
                let bold = line
                    .text()
                    .char_indices()
                    .filter(move |(at, _)| is_bold(*at));
                bold.map(|(_, c)| c)
            })
            .collect()
    })
}

fn palette_open<D: Drive>(t: &mut D) -> bool {
    t.state(|state| state.palette.is_some())
}

/// Make the project's folder a git repository with everything in it
/// committed. What the user set up for git (who they are, signing, hooks,
/// other line ends) is not for it.
fn make_repository<D: Drive>(t: &mut D) {
    git(t, &["init", "-q", "-b", "main", "--template="]);
    for (name, value) in [
        ("user.name", "Some One"),
        ("user.email", "someone@example.com"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/no-hooks"),
        ("core.excludesFile", ".git/no-excludes"),
        ("core.autocrlf", "false"),
        ("core.fsmonitor", "false"),
    ] {
        git(t, &["config", name, value]);
    }
    git(t, &["add", "--all"]);
    git(t, &["commit", "-q", "-m", "first"]);
    // (The app was started before it was one.)
    t.with(|app| app.refresh_git());
    t.wait_until("the branch to be shown", |t| branch(t) == "main");
}

/// What `git` prints, run in the project's folder as another program
/// would.
fn git<D: Drive>(t: &D, args: &[&str]) -> String {
    let out = crate::platform::command("git")
        .arg("-C")
        .arg(t.folder())
        .args(args)
        .output()
        .expect("run git");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The branch the status bar shows.
fn branch<D: Drive>(t: &mut D) -> String {
    t.state(|state| state.branch.clone())
}

/// The lines marked as changed in the document that has the keyboard.
fn marked<D: Drive>(t: &mut D) -> Vec<usize> {
    t.state(|state| state.views[state.active].gutter_lines.clone())
}

/// Have terminals start the system's plain shell, not the user's own
/// with what they set up for it.
fn plain_shell<D: Drive>(t: &mut D) {
    let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    t.with(move |app| app.settings.terminal_shell = Some(shell.to_string()));
}

/// Have the shell keep what is typed out of the user's history (which
/// `/bin/sh` has where it is bash).
fn no_history<D: Drive>(t: &mut D) {
    if !cfg!(windows) {
        t.type_text("unset HISTFILE\n");
    }
}

/// Whether the terminal shown has `word` printed by `echo`, at the end
/// of a line: not the command as it was typed. (After a prompt it may be:
/// what is typed before the shell is ready runs once it is.)
fn printed<D: Drive>(t: &mut D, word: &str) -> bool {
    let word = word.to_string();
    t.state(move |state| {
        let mut rows = state.terminal.buffer.lines.iter().map(|row| row.text());
        rows.any(|row| row.trim_end().ends_with(&word) && !row.contains("echo"))
    })
}

/// The lines that folds hide in the view that has the keyboard.
fn hidden<D: Drive>(t: &mut D) -> Vec<usize> {
    t.state(|state| {
        let view = &state.views[state.active];
        let lines = 0..view.text_buffer.lines.len();
        lines.filter(|line| view.folds.hidden(*line)).collect()
    })
}

/// Give the keyboard to the tree without changing its selected row: click
/// the empty part below its rows (a file row click opens the file instead).
#[cfg(test)]
fn focus_tree_on_empty_space<D: Drive>(t: &mut D) {
    let y = t.state(|state| {
        let row = state.sidebar_entries.len();
        assert!(
            row < state.sidebar_visible_rows(),
            "there is no empty row below the file tree"
        );
        TOP_BAR_HEIGHT + PADDING + (row as f32 + 0.5) * SIDEBAR_LINE_HEIGHT
    });
    t.click(20.0, y);
}

/// The pointer's place for a drop on a tree row (`Some(name)`), or on the
/// empty part below the rows (the root).
fn tree_drop_position<D: Drive>(t: &mut D, row: Option<&str>) -> (f32, f32) {
    let wanted = row.map(str::to_string);
    t.state(move |state| {
        let row = match wanted.as_deref() {
            Some(name) => {
                let row = state
                    .sidebar_entries
                    .iter()
                    .position(|entry| entry.name == name)
                    .unwrap_or_else(|| panic!("no {name} in the file tree"));
                row.checked_sub(state.sidebar_top)
                    .filter(|row| *row < state.sidebar_visible_rows())
                    .unwrap_or_else(|| panic!("{name} is not in view in the file tree"))
            }
            None => {
                let row = state.sidebar_entries.len();
                assert!(
                    row < state.sidebar_visible_rows(),
                    "there is no empty row below the file tree"
                );
                row
            }
        };
        (
            20.0,
            TOP_BAR_HEIGHT + PADDING + (row as f32 + 0.5) * SIDEBAR_LINE_HEIGHT,
        )
    })
}

/// Drop a project file or folder on a tree row (`Some(name)`), or on the
/// empty part below the rows (the root), at the pointer's place.
fn drop_on_tree<D: Drive>(t: &mut D, row: Option<&str>, source: &str) {
    let source = t.folder().join(source);
    let at = tree_drop_position(t, row);
    t.with(move |app| app.file_dropped_at(source, Some(at)));
    t.settle();
}

/// The names in the file tree, from the top down.
fn tree<D: Drive>(t: &mut D) -> Vec<String> {
    t.state(|state| {
        let entries = state.sidebar_entries.iter();
        entries.map(|entry| entry.name.clone()).collect()
    })
}

/// The name selected in the file tree.
fn selected<D: Drive>(t: &mut D) -> String {
    t.state(|state| state.sidebar_entries[state.sidebar_selected].name.clone())
}

/// How many entries the palette lists.
fn found<D: Drive>(t: &mut D) -> usize {
    t.state(|state| state.palette.as_ref().expect("the palette").matches.len())
}

/// Run `command` as the palette and the menus do, without a key.
fn run<D: Drive>(t: &mut D, command: Command) {
    t.with(move |app| app.run_command(command));
    t.settle();
}

/// The line and column (in bytes) of every cursor, from the top down.
fn cursors<D: Drive>(t: &mut D) -> Vec<(usize, usize)> {
    t.active(|editor| {
        let cursors = editor.cursors();
        let mut cursors: Vec<_> = cursors.map(|(c, _)| (c.line, c.index)).collect();
        cursors.sort();
        cursors
    })
}

/// The line, start and end (in bytes) of what is selected, in one line
/// (by the main cursor, with several).
fn selection<D: Drive>(t: &mut D) -> (usize, usize, usize) {
    t.active(|editor| {
        let (from, to) = (
            editor.anchor.min(editor.cursor),
            editor.anchor.max(editor.cursor),
        );
        assert_eq!(from.line, to.line, "more than a line is selected");
        (from.line, from.index, to.index)
    })
}

/// What the find bar looks for.
fn query<D: Drive>(t: &mut D) -> String {
    t.state(|state| state.find.as_ref().expect("the find bar").query.clone())
}

/// How many matches the find bar has, each of which is marked in the
/// document (all of which is in view).
fn matches<D: Drive>(t: &mut D) -> usize {
    let (matches, marked) = t.state(|state| {
        let find = state.find.as_ref().expect("the find bar");
        (find.matches.len(), state.find_rects().len())
    });
    assert_eq!(marked, matches, "the matches marked are not those found");
    matches
}

/// Close the tab lighted starts with, the first, once others are open.
fn close_the_empty_document<D: Drive>(t: &mut D) {
    t.with(|app| app.close_tab_at(0));
    t.settle();
}

/// The names of the documents that are tabs of each pane.
fn panes<D: Drive>(t: &mut D) -> Vec<Vec<String>> {
    t.with(|app| {
        let state = app.window_state.as_ref().expect("the window state");
        let title = |view: &usize| app.editors[state.views[*view].doc].title();
        let panes = state.panes.list.iter();
        panes
            .map(|pane| pane.tabs.iter().map(title).collect())
            .collect()
    })
}

/// The lines each pane has to draw, which are the view's own copy of the
/// document's.
fn shown<D: Drive>(t: &mut D) -> Vec<Vec<String>> {
    t.state(|state| {
        let views = state.panes.list.iter().map(|p| &state.views[p.current]);
        views
            .map(|view| {
                let lines = view.text_buffer.lines.iter();
                lines.map(|line| line.text().to_string()).collect()
            })
            .collect()
    })
}
