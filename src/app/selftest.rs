//! The self-test: `lighted --self-test`, in a build with the feature
//! `self-test`. Started by hand on a platform, it runs the scenarios (see
//! `scenarios`) in a real window, with the real event loop, graphics
//! driver and file watcher, and then asks the person who started it for
//! what only a person can do or judge (`guided`). How it went is printed,
//! and written to a file.
//!
//! The scenarios run on a thread of their own, the script's, and may wait
//! for things. What they do to the app they send to the main thread as a
//! `Job`, which `Stage`, the event loop's handler, does there. Each
//! scenario has a new app in a new window, so none depends on what another
//! left behind, and one that panics, in a job or while a frame is drawn,
//! ends its own app only.
//!
//! What the person types and clicks meanwhile does not reach the app, but
//! in the steps that ask for it. The keys of scenarios are made after
//! winit's: whether the system's arrive is for `guided` to find out.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::Key;
use winit::window::WindowId;

use crate::app::drive::{Drive, Project};
use crate::app::{Application, Wakeup, scenarios};
use crate::command::Command;
use crate::editor::Editor;
use crate::theme::Theme;

/// How long to wait for a frame to be drawn. A window that is covered or
/// on another desktop may never be asked for one: then the scenario goes
/// on without, and the report says so.
const FRAME_PATIENCE: Duration = Duration::from_secs(1);

/// How long to wait for the person before a guided step is skipped.
const PERSON_PATIENCE: Duration = Duration::from_secs(90);

/// The commands that ran (see `note_command`).
static COMMANDS: Mutex<Vec<Command>> = Mutex::new(Vec::new());

/// Remember that `command` ran, for the report to say which did not.
pub(crate) fn note_command(command: Command) {
    let mut commands = COMMANDS.lock().unwrap_or_else(PoisonError::into_inner);
    if !commands.contains(&command) {
        commands.push(command);
    }
}

// --- failures -------------------------------------------------------------

/// Why a scenario ended early.
#[derive(Clone, Debug, PartialEq)]
enum Trouble {
    Failed(String),
    Skipped(String),
}

impl Trouble {
    /// End the scenario with this (see `caught`).
    fn raise(self) -> ! {
        resume_unwind(Box::new(self))
    }
}

thread_local! {
    /// Whether this thread is in `caught`, and the message of the panic
    /// that ended it, with its place (see `hear_panics`).
    static CATCHING: Cell<bool> = const { Cell::new(false) };
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Have panics that are caught kept for the report rather than printed.
fn hear_panics() {
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !CATCHING.get() {
            return print(info);
        }
        let what = info.payload_as_str().unwrap_or("a panic");
        let place = info
            .location()
            .map(|at| format!(" ({}:{})", at.file(), at.line()))
            .unwrap_or_default();
        PANIC.set(Some(format!("{what}{place}")));
    }));
}

/// Do `f`; what a panic in it said, if there was one.
fn caught<R>(f: impl FnOnce() -> R) -> Result<R, Trouble> {
    let outer = CATCHING.replace(true);
    let result = catch_unwind(AssertUnwindSafe(f));
    CATCHING.set(outer);
    result.map_err(|payload| match payload.downcast::<Trouble>() {
        Ok(trouble) => *trouble,
        Err(_) => Trouble::Failed(PANIC.take().unwrap_or_else(|| "a panic".to_string())),
    })
}

// --- the main thread ------------------------------------------------------

/// What the script asks of the main thread. One that cannot be done is
/// dropped, and its sender with it, which the script notices.
enum Job {
    /// Start lighted on this folder, in a new window.
    Open(PathBuf, Sender<Result<(), Trouble>>),
    Run(Box<dyn FnOnce(&mut Application) + Send>),
    /// Draw a frame, and say whether it was drawn.
    Settle(Sender<bool>),
    /// Let the person's keys and clicks reach the app, or no longer.
    ByHand(bool),
    /// Ask the person a question, answered with a key.
    Ask(String, Sender<Answer>),
    Close(Sender<()>),
    Finish,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    Yes,
    No,
    Skip,
}

/// What the two threads both look at.
#[derive(Default)]
struct Shared {
    /// What ended the app outside of a job (while drawing, say).
    crash: Mutex<Option<Trouble>>,
    /// The person closed the window: no more scenarios.
    stopped: AtomicBool,
    /// Frames that were asked for and not drawn.
    undrawn: AtomicUsize,
}

impl Shared {
    fn crash(&self) -> std::sync::MutexGuard<'_, Option<Trouble>> {
        self.crash.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The event loop's handler: has the app of the scenario that is running.
struct Stage {
    jobs: Receiver<Job>,
    wakeup: Wakeup,
    shared: Arc<Shared>,
    app: Option<Application>,
    /// Who waits for a frame, whether it was drawn, and until when.
    settling: Option<(Sender<bool>, bool, Instant)>,
    question: Option<Sender<Answer>>,
    by_hand: bool,
    /// The script, until the loop runs and it is started.
    script: Option<Box<dyn FnOnce() + Send>>,
}

impl Stage {
    /// Do `f` with the app, if there is one. A panic ends the app.
    fn guarded<R>(&mut self, f: impl FnOnce(&mut Application) -> R) -> Option<R> {
        let app = self.app.as_mut()?;
        match caught(|| f(app)) {
            Ok(result) => Some(result),
            Err(trouble) => {
                *self.shared.crash() = Some(trouble);
                self.end_app();
                None
            }
        }
    }

    /// Close the window. Who waits for something of it hears that there
    /// will be no answer.
    fn end_app(&mut self) {
        self.settling = None;
        self.question = None;
        self.by_hand = false;
        let app = self.app.take();
        if let Err(trouble) = caught(|| drop(app)) {
            self.shared.crash().get_or_insert(trouble);
        }
    }

    fn stop(&mut self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.end_app();
    }

    fn open(&mut self, event_loop: &ActiveEventLoop, folder: PathBuf) -> Result<(), Trouble> {
        self.end_app();
        *self.shared.crash() = None;
        let wakeup = self.wakeup.clone();
        let app = caught(|| {
            let mut app = Application::new(
                Editor::new_empty(),
                Theme::default(),
                wakeup,
                Some(folder),
                false,
                false,
            );
            app.dialog_answers = Some(Default::default());
            app.opened_urls = Some(Vec::new());
            // (The servers the machine has would have their own say.)
            app.start_server = None;
            app.resumed(event_loop);
            app
        })?;
        if app.failed() {
            let why = "the window could not be made (see above)";
            return Err(Trouble::Failed(why.to_string()));
        }
        self.app = Some(app);
        Ok(())
    }

    fn do_job(&mut self, event_loop: &ActiveEventLoop, job: Job) {
        match job {
            Job::Open(folder, reply) => {
                let opened = self.open(event_loop, folder);
                let _ = reply.send(opened);
            }
            // (It catches its own panics: see `LiveApp::with`.)
            Job::Run(f) => {
                if let Some(app) = self.app.as_mut() {
                    f(app);
                }
            }
            Job::Settle(reply) => {
                // What threads have for the app by now is drained first, so
                // that the frame shows it.
                let visible = self.guarded(|app| {
                    app.woken();
                    app.after_events();
                    let state = app.window_state.as_ref()?;
                    state.window.request_redraw();
                    (!state.occluded).then_some(())
                });
                match visible {
                    Some(Some(())) => {
                        self.settling = Some((reply, false, Instant::now() + FRAME_PATIENCE));
                    }
                    Some(None) => {
                        let _ = reply.send(false);
                    }
                    None => {}
                }
            }
            Job::ByHand(by_hand) => {
                self.by_hand = by_hand;
                if by_hand {
                    self.guarded(call_the_person);
                }
            }
            Job::Ask(question, reply) => {
                let asked = self.guarded(|app| {
                    call_the_person(app);
                    app.notify(format!("{question} —  Y: yes   N: no   S: skip"));
                });
                self.question = asked.map(|()| reply);
            }
            Job::Close(reply) => {
                self.end_app();
                let _ = reply.send(());
            }
            Job::Finish => {
                self.end_app();
                event_loop.exit();
            }
        }
    }

    /// Is `window_id` the window of the app there is now? (The system may
    /// still have something to say of the one before.)
    fn is_current(&self, window_id: WindowId) -> bool {
        self.app
            .as_ref()
            .and_then(|app| app.window_state.as_ref()?.window.winit())
            .is_some_and(|window| window.id() == window_id)
    }
}

/// Bring the window to the front, as far as the desktop allows.
fn call_the_person(app: &mut Application) {
    if let Some(state) = app.window_state.as_ref() {
        state.window.focus_window();
        let attention = winit::window::UserAttentionType::Informational;
        state.window.request_user_attention(Some(attention));
    }
}

/// Does `event` come from the person (and not from the system)?
fn by_the_person(event: &WindowEvent) -> bool {
    !matches!(
        event,
        WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. }
            | WindowEvent::Occluded(_)
            | WindowEvent::Focused(_)
            | WindowEvent::RedrawRequested
    )
}

impl ApplicationHandler for Stage {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(script) = self.script.take() {
            std::thread::spawn(script);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, _event: ()) {
        while let Ok(job) = self.jobs.try_recv() {
            self.do_job(event_loop, job);
        }
        self.guarded(|app| app.woken());
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if !self.is_current(id) {
            return;
        }
        if matches!(event, WindowEvent::CloseRequested) {
            return self.stop();
        }
        if self.question.is_some() {
            if let WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } = &event
                && event.state == ElementState::Pressed
                && let Some(answer) = answer(&event.logical_key)
                && let Some(reply) = self.question.take()
            {
                let _ = reply.send(answer);
            }
            if by_the_person(&event) {
                return;
            }
        }
        if by_the_person(&event) && !self.by_hand {
            return;
        }
        let drawn = matches!(event, WindowEvent::RedrawRequested);
        self.guarded(|app| app.window_event(event_loop, id, event));
        if drawn && let Some((_, was_drawn, _)) = self.settling.as_mut() {
            *was_drawn = true;
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // (Quit, from the Mac's menu bar: the person's.)
        if self.app.as_ref().is_some_and(|app| app.should_quit) {
            self.stop();
        }
        let mut wake = self.guarded(|app| app.after_events());
        if let Some((reply, drawn, until)) = self.settling.take() {
            if drawn || Instant::now() >= until {
                let _ = reply.send(drawn);
            } else {
                wake = Some(wake.map_or(until, |wake| wake.min(until)));
                self.settling = Some((reply, drawn, until));
            }
        }
        event_loop.set_control_flow(wake.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

fn answer(key: &Key) -> Option<Answer> {
    let Key::Character(c) = key else {
        return None;
    };
    match c.to_lowercase().as_str() {
        "y" => Some(Answer::Yes),
        "n" => Some(Answer::No),
        "s" => Some(Answer::Skip),
        _ => None,
    }
}

// --- the script's thread --------------------------------------------------

/// The script's end of the line to the main thread.
#[derive(Clone)]
struct Line {
    jobs: Sender<Job>,
    wakeup: Wakeup,
    shared: Arc<Shared>,
}

thread_local! {
    /// The script's line (`Drive::open` is given none).
    static LINE: RefCell<Option<Line>> = const { RefCell::new(None) };
}

impl Line {
    fn send(&self, job: Job) {
        // (The loop gone, the reply is not coming, which is noticed.)
        let _ = self.jobs.send(job);
        let _ = self.wakeup.send_event(());
    }

    /// Send the job `job` makes, and wait for its reply. Without one, the
    /// app has ended, and so does the scenario.
    fn ask<T>(&self, job: impl FnOnce(Sender<T>) -> Job) -> T {
        let (reply, answer) = channel();
        self.send(job(reply));
        answer.recv().unwrap_or_else(|_| self.ended())
    }

    fn ended(&self) -> ! {
        let crash = self.shared.crash().clone();
        crash
            .unwrap_or_else(|| Trouble::Skipped("the window was closed".to_string()))
            .raise()
    }
}

/// lighted in a window, for a scenario (see `drive`).
struct LiveApp {
    line: Line,
    project: Project,
}

impl Drive for LiveApp {
    fn open(files: &[(&str, &str)]) -> Self {
        let line = LINE
            .with_borrow(|line| line.clone())
            .expect("a scenario runs on the script's thread");
        let project = Project::new(files);
        let folder = project.folder.clone();
        let mut live = Self { line, project };
        if let Err(trouble) = live.line.ask(|reply| Job::Open(folder, reply)) {
            trouble.raise();
        }
        live.settle();
        // The desktop may give the window another size once it shows.
        std::thread::sleep(Duration::from_millis(200));
        live.settle();
        live
    }

    fn with<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut Application) -> R + Send + 'static,
    ) -> R {
        let result = self.line.ask(|reply| {
            Job::Run(Box::new(move |app| {
                let _ = reply.send(caught(|| f(app)));
            }))
        });
        result.unwrap_or_else(|trouble| trouble.raise())
    }

    fn settle(&mut self) {
        if !self.line.ask(Job::Settle) {
            self.line.shared.undrawn.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn folder(&self) -> &Path {
        &self.project.folder
    }
}

impl LiveApp {
    /// Ask the person a question that is answered with yes or no; with no,
    /// the scenario fails.
    fn person_confirms(&mut self, question: &str) {
        let (reply, answer) = channel();
        self.line.send(Job::Ask(question.to_string(), reply));
        match answer.recv_timeout(PERSON_PATIENCE) {
            Ok(Answer::Yes) => {}
            Ok(Answer::No) => Trouble::Failed(format!("\"{question}\" No.")).raise(),
            Ok(Answer::Skip) => Trouble::Skipped("by the person".to_string()).raise(),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                Trouble::Skipped("nobody answered".to_string()).raise()
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => self.line.ended(),
        }
    }
}

impl Drop for LiveApp {
    /// The app ends before its files go (`project`, dropped after this).
    fn drop(&mut self) {
        let (reply, closed) = channel();
        self.line.send(Job::Close(reply));
        let _ = closed.recv();
    }
}

/// What takes a person: the keys of a real keyboard, as the system and
/// winit hand them on, and how it looks.
fn your_keyboard_and_your_eyes() {
    let text = "# Your turn\n\n\
                Type the word `lighted` and press Enter, on your keyboard.\n\n";
    let mut t = LiveApp::open(&[("your-turn.md", text)]);
    t.open_file("your-turn.md");
    t.focus_document();
    t.press("primary-end");
    let before = t.text();
    t.line.send(Job::ByHand(true));
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let now = t.text();
        if now.lines().any(|line| line.trim() == "lighted") && now.ends_with('\n') {
            break;
        }
        if start.elapsed() > PERSON_PATIENCE {
            if now == before {
                Trouble::Skipped("nobody typed".to_string()).raise();
            }
            panic!("`lighted` and Enter did not arrive; the document is now {now:?}");
        }
    }
    t.line.send(Job::ByHand(false));
    t.person_confirms("Is the text sharp, and does the window look right?");
}

// --- the report -----------------------------------------------------------

/// What is printed, and written to a file as it comes: should lighted
/// crash altogether, the file says in what.
struct Report {
    path: PathBuf,
    file: Option<std::fs::File>,
}

impl Report {
    fn new() -> Self {
        let path = std::env::temp_dir().join("lighted-self-test.txt");
        let file = std::fs::File::create(&path)
            .inspect_err(|err| eprintln!("cannot write {}: {err}", path.display()))
            .ok();
        Self { path, file }
    }

    fn say(&mut self, text: &str) {
        print!("{text}");
        let _ = std::io::stdout().flush();
        if let Some(file) = self.file.as_mut() {
            let _ = file.write_all(text.as_bytes());
        }
    }
}

/// The system, the graphics adapter and the window, in a few lines.
fn surroundings() -> String {
    let mut t = LiveApp::open(&[]);
    let window = t.state(|state| {
        let adapter = state.device.adapter_info();
        let size = state.window.inner_size();
        format!(
            "Graphics: {} ({:?}, {:?}) {} {}\nWindow:   {} x {} pixels, scale {}\n",
            adapter.name,
            adapter.backend,
            adapter.device_type,
            adapter.driver,
            adapter.driver_info,
            size.width,
            size.height,
            state.window.scale_factor(),
        )
    });
    let desktop = if cfg!(not(target_os = "linux")) {
        ""
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty()) {
        ", Wayland"
    } else {
        ", X11"
    };
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    format!("System:   {os} {arch}{desktop}\n{window}")
}

/// Run every scenario, then the guided step. `true`: none failed.
fn script(line: Line) -> bool {
    let shared = line.shared.clone();
    LINE.set(Some(line));
    let mut report = Report::new();
    report.say(&format!("{}, self-test\n", crate::cli::VERSION));
    match caught(surroundings) {
        Ok(text) => report.say(&text),
        Err(trouble) => report.say(&format!("No window to test in: {trouble:?}\n")),
    }
    println!(
        "\nWindows open and close by themselves now. Leave them in view; your keys and\n\
         clicks are not used until the last step, which is yours. Closing a window\n\
         ends the test."
    );
    report.say("\n");

    let mut steps = scenarios::all::<LiveApp>();
    steps.push(("your_keyboard_and_your_eyes", your_keyboard_and_your_eyes));
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    for (name, run) in steps {
        let name = name.replace('_', " ");
        if shared.stopped.load(Ordering::SeqCst) {
            skipped += 1;
            report.say(&format!("{name} … not run\n"));
            continue;
        }
        report.say(&format!("{name} … "));
        let undrawn = shared.undrawn.load(Ordering::SeqCst);
        let start = Instant::now();
        let result = caught(run);
        let took = start.elapsed().as_secs_f32();
        match result {
            Ok(()) => {
                passed += 1;
                report.say(&format!("ok ({took:.1} s)\n"));
            }
            Err(Trouble::Failed(why)) => {
                failed += 1;
                let why = why.replace('\n', "\n    ");
                report.say(&format!("FAILED ({took:.1} s)\n    {why}\n"));
            }
            Err(Trouble::Skipped(why)) => {
                skipped += 1;
                report.say(&format!("skipped: {why}\n"));
            }
        }
        let undrawn = shared.undrawn.load(Ordering::SeqCst) - undrawn;
        if undrawn > 0 {
            report.say(&format!(
                "    (The window was not drawn {undrawn} times: was it covered?)\n"
            ));
        }
    }

    report.say(&format!(
        "\n{passed} passed, {failed} failed, {skipped} skipped\n"
    ));
    let ran = COMMANDS.lock().unwrap_or_else(PoisonError::into_inner);
    let missing: Vec<String> = Command::ALL
        .iter()
        .filter(|command| !ran.contains(command))
        .map(|command| command.name())
        .collect();
    drop(ran);
    report.say(&format!(
        "\nCommands that did not run ({} of {}): {}\n",
        missing.len(),
        Command::ALL.len(),
        missing.join(", ")
    ));
    println!("\nThis report: {}", report.path.display());
    failed == 0
}

/// Run the self-test in `event_loop`. Returns the exit code: 0 if nothing
/// failed.
pub(crate) fn run(event_loop: EventLoop<()>) -> i32 {
    hear_panics();
    let proxy = event_loop.create_proxy();
    let wakeup = Wakeup::new(move || {
        // (Not when the loop is gone: the test is over.)
        let _ = proxy.send_event(());
    });
    let (jobs, inbox) = channel();
    let shared = Arc::new(Shared::default());
    let line = Line {
        jobs,
        wakeup: wakeup.clone(),
        shared: shared.clone(),
    };
    let (tell, outcome) = channel();
    let mut stage = Stage {
        jobs: inbox,
        wakeup,
        shared,
        app: None,
        settling: None,
        question: None,
        by_hand: false,
        script: Some(Box::new(move || {
            let end = line.clone();
            let good = caught(|| script(line));
            if let Err(trouble) = &good {
                eprintln!("lighted: the self-test itself failed: {trouble:?}");
            }
            let _ = tell.send(good == Ok(true));
            end.send(Job::Finish);
        })),
    };
    if let Err(err) = event_loop.run_app(&mut stage) {
        eprintln!("lighted: {err}");
        return 1;
    }
    drop(stage);
    // (No word from the script: the loop ended before it did.)
    if outcome.try_recv() == Ok(true) { 0 } else { 1 }
}
