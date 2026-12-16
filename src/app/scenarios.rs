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

use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, NamedKey, PhysicalKey};

use crate::app::drive::Drive;
use crate::command::Command;
use crate::key::KeyPress;
use crate::view::layout::{MENU_BAR_HEIGHT, TAB_BAR_HEIGHT};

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
    several_cursors_type_delete_and_paste_together,
    the_occurrences_of_a_word_are_selected_and_replaced,
    words_and_lines_are_gone_through_and_deleted,
    lines_are_moved_and_commented_out,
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
