//! The app in `cargo test`, without a window (see `drive` for what is done
//! with it, and `scenarios` for the tests).
//!
//! A `TestApp` is lighted started on a folder of its own (`lighted
//! FOLDER`), with everything the window has but the window: its state is
//! made without one, and drawn into a picture (`WindowState::without_window`).
//! The event loop is the test: what it does to the app, and then `settle`,
//! as the loop would.
//!
//! The user's own files are not touched: the home, config and runtime
//! folders are a sandbox of the test's (`platform::sandbox`), the
//! clipboard is the test's own (`Clipboard`), and a file dialog answers
//! what the test said it would (`Drive::answer_dialog`). Apps of tests run
//! one at a time, since the sandbox is the process's.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use winit::dpi::PhysicalSize;

use crate::app::drive::{Drive, Project};
use crate::app::{Application, Wakeup, settings};
use crate::editor::Editor;
use crate::theme::Theme;
use crate::view::WindowState;

/// The window's size, in pixels (at a scale of 1).
const WINDOW: PhysicalSize<u32> = PhysicalSize::new(1200, 800);

pub(crate) struct TestApp {
    app: Application,
    /// Set when a thread wakes the app (see `Wakeup`).
    woken: Arc<AtomicBool>,
    // (Dropped after the app.)
    project: Project,
}

impl Drive for TestApp {
    fn open(files: &[(&str, &str)]) -> Self {
        let project = Project::new(files);
        let woken = Arc::new(AtomicBool::new(true));
        let wakeup = {
            let woken = woken.clone();
            Wakeup::new(move || woken.store(true, Ordering::SeqCst))
        };
        let mut app = Application::new(
            Editor::new_empty(),
            Theme::default(),
            wakeup,
            Some(project.folder.clone()),
            false,
            false,
        );
        app.dialog_answers = Some(Default::default());
        app.opened_urls = Some(Vec::new());
        // (The servers the machine has would have their own say.)
        app.start_server = None;
        // What `resumed` does, with a window state without a window.
        let migrated = settings::migrate_json_settings();
        let title = format!("lighted — {}", app.editors[0].title());
        let wake = app.lsp_wakeup.as_ref().map(|wakeup| wakeup.0.clone());
        let state = WindowState::without_window(
            WINDOW,
            &app.editors[0],
            &app.theme,
            app.initial_root.as_deref(),
            wake,
        )
        .unwrap_or_else(|why| {
            panic!(
                "{why}\n(The app's tests draw with a graphics adapter, a software one will \
                 do: on Linux Mesa's lavapipe, in the package mesa-vulkan-drivers.)"
            )
        });
        app.start(state, &title, false, migrated);
        let mut test = Self {
            app,
            woken,
            project,
        };
        test.settle();
        test
    }

    fn with<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut Application) -> R + Send + 'static,
    ) -> R {
        f(&mut self.app)
    }

    /// Do what the event loop would until there is nothing more to do
    /// for now: what other threads woke the app for, what follows a batch
    /// of events, and drawing a frame when one was asked for.
    fn settle(&mut self) {
        for _ in 0..50 {
            let woken = self.woken.swap(false, Ordering::SeqCst);
            if woken {
                self.app.woken();
            }
            self.app.after_events();
            let redraw = self.state(|state| state.window.take_redraw());
            if redraw {
                self.app.draw();
            }
            if !woken && !redraw {
                return;
            }
        }
    }

    fn folder(&self) -> &Path {
        &self.project.folder
    }
}

/// The clipboard of a test's app, in place of the system's (see
/// `edit::Clipboard`): the methods lighted calls of arboard's.
#[derive(Default)]
pub(crate) struct Clipboard {
    pub(crate) text: Option<String>,
    pub(crate) files: Vec<std::path::PathBuf>,
}

impl Clipboard {
    pub(crate) fn new() -> Result<Self, arboard::Error> {
        Ok(Self::default())
    }

    pub(crate) fn get_text(&mut self) -> Result<String, arboard::Error> {
        self.text.clone().ok_or(arboard::Error::ContentNotAvailable)
    }

    pub(crate) fn set_text<'a>(
        &mut self,
        text: impl Into<std::borrow::Cow<'a, str>>,
    ) -> Result<(), arboard::Error> {
        self.text = Some(text.into().into_owned());
        Ok(())
    }

    /// (arboard's way to the files: `get().file_list()`.)
    pub(crate) fn get(&mut self) -> &mut Self {
        self
    }

    pub(crate) fn file_list(&mut self) -> Result<Vec<std::path::PathBuf>, arboard::Error> {
        Ok(self.files.clone())
    }

    pub(crate) fn get_image(&mut self) -> Result<arboard::ImageData<'static>, arboard::Error> {
        Err(arboard::Error::ContentNotAvailable)
    }
}
