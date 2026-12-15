//! Tests of the whole app, through its keys and clicks (see `testkit`).
//! Each of the bugs fixed here has one that failed before the fix.

use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, NamedKey, PhysicalKey};

use crate::app::testkit::TestApp;
use crate::key::KeyPress;
use crate::view::layout::{MENU_BAR_HEIGHT, TAB_BAR_HEIGHT};

#[test]
fn typing_into_a_file_and_saving_it() {
    let mut t = TestApp::open(&[("src/main.rs", "fn main() {}\n")]);
    t.click_tree("src");
    t.click_tree("main.rs");
    assert_eq!(t.active_file().as_deref(), Some("src/main.rs"));
    t.type_text("// Hi\n");
    assert!(t.active().dirty);
    t.press("primary-s");
    assert!(!t.active().dirty);
    assert_eq!(t.disk("src/main.rs"), "// Hi\nfn main() {}\n");
}

/// 0.13.0: Escape with nothing to close typed an invisible U+001B into
/// the document, and the numpad's Enter a bare carriage return.
#[test]
fn escape_and_the_numpads_enter_type_no_control_characters() {
    let mut t = TestApp::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    // (The first gives the keyboard back from the file tree, which has it
    // after a file is opened; the second has nothing to close.)
    t.press("escape");
    t.press("escape");
    assert!(!t.active().dirty, "Escape changed the document");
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
#[test]
fn a_shortcut_does_not_answer_the_unsaved_changes_question() {
    let mut t = TestApp::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    t.type_text("zero ");
    t.press("primary-w");
    assert!(t.asking(), "closing a changed document asks first");

    t.press("primary-n");
    t.press("primary-d");
    assert!(t.asking(), "a shortcut answered the question");
    assert_eq!(t.active_file().as_deref(), Some("notes.txt"));
    assert!(t.active().dirty);

    // S alone answers: save, then close.
    t.press("s");
    assert!(!t.asking());
    assert_eq!(t.disk("notes.txt"), "zero one\n");
}

/// 0.13.0: a click on a file in the tree left the keyboard with the tree,
/// and what was typed went to the document all the same; the next
/// Backspace asked whether to delete the file.
#[test]
fn backspace_after_typing_into_a_file_from_the_tree_is_the_documents() {
    let mut t = TestApp::open(&[("notes.txt", "one\n")]);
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
#[test]
fn a_click_on_a_tab_cut_off_shows_it() {
    let files: Vec<(String, &str)> = (0..16)
        .map(|n| (format!("a_file_with_a_long_name_{n:02}.txt"), "text\n"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let mut t = TestApp::open(&files);
    for (path, _) in &files {
        t.open_file(path);
    }
    let documents = t.app.editors.len();
    let cut = t
        .state()
        .tab_hit_rects
        .iter()
        .find(|hit| hit.cut && hit.w > 10.0)
        .map(|hit| (hit.index, hit.x + hit.w - 4.0))
        .expect("a tab cut off at the edge");
    let (index, x) = cut;
    t.click(x, MENU_BAR_HEIGHT + TAB_BAR_HEIGHT / 2.0);
    assert_eq!(t.app.editors.len(), documents, "the click closed a tab");
    assert_eq!(t.state().active, index, "the click did not show the tab");
}

/// 0.13.0: the command palette's input, wrapped onto a second row, with
/// the caret on the first, was a panic when it was drawn: a long line
/// selected and Find in Files (which starts with it), then Home.
#[test]
fn find_in_files_with_a_long_selection_is_drawn() {
    let line = "the quick brown fox jumps over the lazy dog ".repeat(5);
    let mut t = TestApp::open(&[("notes.txt", &format!("{line}\n"))]);
    t.open_file("notes.txt");
    t.focus_document();
    t.press("shift-end");
    t.press("primary-shift-f");
    assert!(t.state().palette.is_some(), "Find in Files opened");
    t.press("home");
    // (Drawing it was where it failed.)
    t.state().window.request_redraw();
    t.settle();
}

#[test]
fn a_file_changed_by_another_program_is_read_again() {
    let mut t = TestApp::open(&[("notes.txt", "one\n")]);
    t.open_file("notes.txt");
    t.write("notes.txt", "two\n");
    t.wait_until("the file to be read again", |t| t.text() == "two");
    assert!(!t.active().dirty);
}

#[test]
fn a_new_document_is_saved_where_the_dialog_says() {
    let mut t = TestApp::open(&[]);
    t.press("primary-n");
    t.type_text("new");
    t.answer_dialog(Some("new.txt"));
    t.press("primary-s");
    assert_eq!(t.disk("new.txt"), "new\n");
    assert_eq!(t.active_file().as_deref(), Some("new.txt"));
    assert_eq!(t.notice(), None);
}
