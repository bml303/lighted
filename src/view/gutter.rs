//! The change marks in the gutter: which lines of a document's file
//! differ from git's HEAD.
//!
//! Git is asked on a thread, and its answer wakes the event loop. It was
//! asked on the event loop, two programs started each time (a tenth of a
//! second each on Windows, more in a large repository or on a network
//! drive): at every word motion, Home, End, paste and undo, though only
//! the file and the repository decide the answer, not the text being
//! edited; and for every open document at each change in `.git`.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::editor::Editor;
use crate::git;
use crate::view::WindowState;
use crate::view::picture::Wake;

/// What git said: the changed lines of the file at `path`, asked for the
/// document `id`.
pub(crate) struct Answer {
    id: u64,
    path: PathBuf,
    lines: Vec<usize>,
}

/// The thread that asks git, from the event loop's side.
pub(crate) struct Asker {
    ask: Sender<(u64, PathBuf)>,
    answers: Receiver<Answer>,
}

impl Asker {
    /// Start the thread. `None` if there is none to be had.
    fn start(wake: Option<Wake>) -> Option<Asker> {
        let (ask, asked) = channel::<(u64, PathBuf)>();
        let (tell, answers) = channel();
        std::thread::Builder::new()
            .name("gutter".into())
            .spawn(move || {
                while let Ok(first) = asked.recv() {
                    let mut waiting = vec![first];
                    waiting.extend(asked.try_iter());
                    for (id, path) in latest(waiting) {
                        let lines = changed_lines(&path);
                        if tell.send(Answer { id, path, lines }).is_err() {
                            return;
                        }
                    }
                    if let Some(wake) = &wake {
                        wake();
                    }
                }
            })
            .ok()?;
        Some(Asker { ask, answers })
    }
}

/// Which lines of the file at `path` differ from git's HEAD (none for a
/// file outside a repository).
fn changed_lines(path: &std::path::Path) -> Vec<usize> {
    match git::locate(path) {
        Some((root, rel)) => git::changed_lines(&root, &rel),
        None => Vec::new(),
    }
}

/// Of the questions `waiting`, those still worth asking: a document asked
/// about several times while git was busy is asked about once, where it
/// was asked about last.
fn latest(waiting: Vec<(u64, PathBuf)>) -> Vec<(u64, PathBuf)> {
    let mut kept: Vec<(u64, PathBuf)> = Vec::new();
    for (id, path) in waiting {
        kept.retain(|(other, _)| *other != id);
        kept.push((id, path));
    }
    kept
}

impl WindowState {
    /// Bring the change marks of `editor`'s views up to date: its file,
    /// or the repository, changed or may have. They follow when git has
    /// answered (`drain_gutter`); a document without a file has none.
    pub(crate) fn ask_gutter(&mut self, doc: usize, editor: &Editor) {
        let Some(source) = editor.source.as_deref() else {
            for view in self.views_of(doc) {
                self.views[view].gutter_lines.clear();
            }
            return;
        };
        let path = PathBuf::from(source);
        if self.gutter.is_none() {
            self.gutter = Asker::start(self.wake.clone());
        }
        match &self.gutter {
            Some(asker) if asker.ask.send((editor.id, path.clone())).is_ok() => {}
            // (No thread to be had: asked here, then.)
            _ => {
                let lines = changed_lines(&path);
                for view in self.views_of(doc) {
                    self.views[view].gutter_lines = lines.clone();
                }
            }
        }
    }

    /// The change marks of a view about to be made for `editor`: those of
    /// another view of the document, or none until git has answered.
    pub(crate) fn gutter_of_new_view(&mut self, doc: usize, editor: &Editor) -> Vec<usize> {
        if let Some(view) = self.views.iter().find(|view| view.doc == doc) {
            return view.gutter_lines.clone();
        }
        self.ask_gutter(doc, editor);
        Vec::new()
    }

    /// Git's answers, if any have come: the views take their marks. True
    /// if any changed. (A document closed meanwhile, or saved under
    /// another name, has no use for an answer.)
    pub(crate) fn drain_gutter(&mut self, editors: &[Editor]) -> bool {
        let Some(asker) = self.gutter.as_ref() else {
            return false;
        };
        let answers: Vec<Answer> = asker.answers.try_iter().collect();
        let mut changed = false;
        for answer in answers {
            let Some(doc) = editors.iter().position(|editor| {
                editor.id == answer.id
                    && editor.source.as_deref().map(std::path::Path::new) == Some(&*answer.path)
            }) else {
                continue;
            };
            for view in self.views_of(doc) {
                if self.views[view].gutter_lines != answer.lines {
                    self.views[view].gutter_lines = answer.lines.clone();
                    changed = true;
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_asked_about_again_is_asked_about_once() {
        let ask = |id: u64, path: &str| (id, PathBuf::from(path));
        // Held down, a key that saves or a rebase's many changes in
        // `.git` ask about the same documents over and over.
        let waiting = vec![
            ask(1, "a"),
            ask(2, "b"),
            ask(1, "a"),
            ask(3, "c"),
            ask(1, "a2"),
        ];
        assert_eq!(
            latest(waiting),
            vec![ask(2, "b"), ask(3, "c"), ask(1, "a2")]
        );
        assert_eq!(latest(Vec::new()), Vec::new());
    }

    #[test]
    fn git_is_asked_on_a_thread_and_its_answer_wakes_the_loop() {
        let dir = crate::git::tests::scratch_repo("gutter");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one\n2\nthree\nfour\n").unwrap();

        let (woken, wakes) = channel();
        let woken = std::sync::Mutex::new(woken);
        let wake: Wake = std::sync::Arc::new(move || {
            let _ = woken.lock().unwrap().send(());
        });
        let asker = Asker::start(Some(wake)).expect("a thread");
        // (Asking returns at once: git has not been started yet.)
        asker.ask.send((7, file.clone())).unwrap();
        asker.ask.send((8, dir.join("not-there.txt"))).unwrap();

        let mut answers: Vec<(u64, PathBuf, Vec<usize>)> = Vec::new();
        while answers.len() < 2 {
            wakes
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("woken");
            answers.extend(asker.answers.try_iter().map(|a| (a.id, a.path, a.lines)));
        }
        assert_eq!(answers[0], (7, file, vec![1, 3]));
        assert_eq!(answers[1], (8, dir.join("not-there.txt"), Vec::new()));
        let _ = std::fs::remove_dir_all(dir);
    }
}
