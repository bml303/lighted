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
