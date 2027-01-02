//! The palette's view state: the query, the matching entries, the
//! selection, and the overlay's geometry. The same overlay lists commands
//! (the command palette), the project's files ("Go to File") or the lines
//! matching a search ("Find in Files"). Key and click handling is in
//! `app::palette`; the matching in `command::fuzzy_score` and `project`.

use glyphon::{Attrs, Buffer, Family, Metrics, Shaping};

use crate::command::{Command, Keymap, fuzzy_score};
use crate::line_input::LineInput;
use crate::pack_source::Offer;
use crate::project::{Hit, SearchFile, rank_files, search};
use crate::view::WindowState;
use crate::view::layout::{MENU_FONT, MENU_PADDING_X, MENU_ROW_HEIGHT, MenuRect, TOP_BAR_HEIGHT};

/// Widest the palette gets, in physical pixels (narrower in small windows).
/// File paths get more room than command titles.
const PALETTE_WIDTH: f32 = 520.0;
const FILE_PALETTE_WIDTH: f32 = 720.0;
/// The most files kept as matches (the list scrolls through them).
const FILE_MATCH_LIMIT: usize = 200;
/// The most matching lines a search lists.
const SEARCH_HIT_LIMIT: usize = 500;
/// How many commands are listed at once; the rest scroll.
const PALETTE_ROWS: usize = 12;
const TASK_REVIEW_LINES: usize = 16;
/// Space between the box's edge and its rows.
const PALETTE_PAD: f32 = 4.0;

impl PaletteMode {
    /// Take what a thread got ready (`loaded`), if this is what was
    /// waiting for it: the files of the same project, for the same list.
    /// True if it was. (The palette may have been closed meanwhile, or
    /// opened on something else.)
    pub(crate) fn take(&mut self, loaded: crate::project::Loaded) -> bool {
        use crate::project::Loaded;
        match (self, loaded) {
            (
                PaletteMode::Files {
                    root,
                    files,
                    loading: loading @ true,
                },
                Loaded::Files {
                    root: of,
                    files: listed,
                },
            ) if *root == of => {
                (*files, *loading) = (listed, false);
                true
            }
            (
                PaletteMode::Search {
                    root,
                    files,
                    loading: loading @ true,
                    ..
                },
                Loaded::Texts {
                    root: of,
                    files: read,
                },
            ) if *root == of => {
                (*files, *loading) = (read, false);
                true
            }
            _ => false,
        }
    }
}

/// What the palette lists.
pub(crate) enum PaletteMode {
    /// Every command (rows from `WindowState::palette_labels`).
    Commands,
    /// Tasks loaded from the current project's `.lighted/tasks.json`.
    Tasks { tasks: Vec<Task> },
    /// The command and working directory the user is about to run.
    TaskConfirm {
        task: Task,
        lines: Vec<String>,
        runnable: bool,
    },
    /// The files of the project at `root`, as paths relative to it.
    /// `loading`: they are being listed, on a thread.
    Files {
        root: std::path::PathBuf,
        files: Vec<String>,
        loading: bool,
    },
    /// The lines of the project at `root` that contain the query. `files`
    /// is the text being searched, `hits` the lines found for the current
    /// query. `loading`: the files are being read, on a thread.
    Search {
        root: std::path::PathBuf,
        files: Vec<SearchFile>,
        hits: Vec<Hit>,
        loading: bool,
    },
    /// The places a symbol is used (see `app::symbols`); the query
    /// narrows them down.
    References { places: Vec<Place> },
    /// Asking for the new name of the symbol called `from`: the query is
    /// that name, and there is nothing to list.
    Rename { from: String },
    /// What the language server offers to do at the cursor (see
    /// `app::symbols`), by title.
    Actions { titles: Vec<String> },
    /// What the file or — with `project` — the project defines (see
    /// `app::outline`). A file's symbols are all there and the query
    /// narrows them down; a project's are looked up by the server, anew
    /// for every query.
    Symbols {
        symbols: Vec<SymbolRow>,
        project: bool,
    },
    /// The project's problems (see `app::problems`); the query narrows
    /// them down. `summary` says how many there are.
    Problems {
        rows: Vec<SymbolRow>,
        summary: String,
    },
    /// Asking for a commit message: the query is the message, and `what`
    /// (a line of its own, indented) says what Enter will commit.
    Commit { what: String },
    /// Asking for a note to send to the agent with the selection (see
    /// `app::channel`): the query is the note, and `what` says what Enter
    /// will send.
    AgentNote { what: String },
    /// Asking why proposal `id` is rejected: the query is the reason.
    RejectReason { id: u64, what: String },
    /// Asking for a file's name (see `app::file_ops`): the query is a
    /// path relative to `dir`, and `what` says what Enter will do.
    FileName {
        op: FileOp,
        dir: std::path::PathBuf,
        what: String,
    },
    /// Asking whether to delete `path`: Enter moves it to the trash.
    DeleteFile {
        path: std::path::PathBuf,
        what: String,
    },
    /// Asking whether to replace what is already in the folder: the files
    /// copied into it (see `app::into_tree`), and `what` says what Enter
    /// does. (Like `DeleteFile`: nothing is listed, the input stays
    /// empty.)
    CopyFiles {
        sources: Vec<std::path::PathBuf>,
        dir: std::path::PathBuf,
        what: String,
    },
    /// The repository's branches, to switch to one. A name that matches
    /// none creates a branch.
    Branches { names: Vec<String>, current: String },
    /// A question an agent asks (see `app::ask`): its lines, wrapped to
    /// the palette's width and shown above the input, and the answers it
    /// offers. A typed answer that matches none of them is the answer.
    Question {
        id: u64,
        lines: Vec<String>,
        choices: Vec<String>,
        /// Typing does not narrow the choices down: they are listed only
        /// while nothing is typed, and anything typed is the answer. For a
        /// question whose choices grant something (running a command),
        /// so that a typed "run it later" is not taken for "Run it". The
        /// last choice of such a question is the one that grants nothing.
        strict: bool,
    },
    /// Folders opened before (see `app::recent`), most recent first, to
    /// open one again; `shown` is how each is listed.
    RecentFolders {
        folders: Vec<std::path::PathBuf>,
        shown: Vec<String>,
    },
    /// The language packs there are to download (see `app::packs`);
    /// `shown` is how each is listed. `loading`: the list is on its way.
    Packs {
        offers: Vec<Offer>,
        shown: Vec<String>,
        loading: bool,
    },
}

/// A validated, reviewable project task.
#[derive(Clone, Debug)]
pub(crate) struct Task {
    pub(crate) label: String,
    pub(crate) command: String,
    pub(crate) cwd: std::path::PathBuf,
}

/// A symbol to go to.
pub(crate) struct SymbolRow {
    pub(crate) name: String,
    /// The row as listed: what it is, its name, where it belongs.
    pub(crate) label: String,
    pub(crate) path: std::path::PathBuf,
    /// 0-based line, and where on it the name starts and ends, in UTF-16
    /// units (the line's text is not known until the file is open).
    pub(crate) line: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// A stretch of a line of a file.
pub(crate) struct Place {
    pub(crate) path: std::path::PathBuf,
    /// The path as the list shows it (relative to the project).
    pub(crate) shown: String,
    /// 0-based line number, the line's text, and the byte range in it.
    pub(crate) line: usize,
    pub(crate) text: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// The entry the user picked.
/// What a `PaletteMode::FileName` is for.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum FileOp {
    /// A new file (or, with a name ending in `/`, a directory).
    New,
    /// A new directory.
    NewFolder,
    /// Renaming (or moving) this file or directory.
    Rename(std::path::PathBuf),
}

pub(crate) enum PaletteChoice {
    Command(Command),
    Task(Task),
    RunTask(Task),
    File(std::path::PathBuf),
    /// A match in a file: 0-based line, and the byte range within it.
    Location {
        path: std::path::PathBuf,
        line: usize,
        start: usize,
        end: usize,
    },
    /// The new name typed for a symbol.
    Rename(String),
    /// The action at this index of the list offered.
    Action(usize),
    /// The message typed for a commit.
    Commit(String),
    /// The path typed for a new file, or a file's new name: relative to
    /// `dir`.
    FileName {
        op: FileOp,
        dir: std::path::PathBuf,
        name: String,
    },
    /// Delete this file or directory.
    DeleteFile(std::path::PathBuf),
    /// Copy these files or folders into `dir`, replacing what is there.
    CopyFiles(Vec<std::path::PathBuf>, std::path::PathBuf),
    /// The note typed to send to the agent.
    AgentNote(String),
    /// Reject proposal `id`, for the reason typed.
    Reject {
        id: u64,
        reason: String,
    },
    /// The answer to an agent's question.
    Answer {
        id: u64,
        text: String,
    },
    /// The branch to switch to — one to create first, with `create`.
    Branch {
        name: String,
        create: bool,
    },
    /// A symbol: its file and line, and the name's place on the line in
    /// UTF-16 units.
    Symbol {
        path: std::path::PathBuf,
        line: usize,
        start: usize,
        end: usize,
    },
    /// A folder to open in the file tree.
    Folder(std::path::PathBuf),
    /// A language pack to download.
    Pack(Offer),
}

/// The palette while it is open.
pub(crate) struct Palette {
    pub(crate) mode: PaletteMode,
    /// What the user typed, with its cursor and selection.
    pub(crate) input: LineInput,
    /// The entries matching the query, best match first: indices into
    /// `palette_labels`, or into the mode's `files` or `hits`.
    pub(crate) matches: Vec<usize>,
    /// Index into `matches` of the highlighted command.
    pub(crate) selected: usize,
    /// Index into `matches` of the first listed row (the list scrolls to
    /// keep the selection visible).
    pub(crate) top: usize,
    /// How many rows the input takes: a long one wraps.
    pub(crate) input_rows: usize,
    /// Where the input's selection is shown: for each input row it is on,
    /// the row and the columns it starts and ends at.
    pub(crate) selection_cells: Vec<(usize, usize, usize)>,
    /// The input row and column the caret is drawn at (none while
    /// something is selected).
    pub(crate) caret_cell: Option<(usize, usize)>,
}

impl WindowState {
    /// Build the palette's row text for every command: its title, with its
    /// key binding (if any) in an aligned second column. Called once, with
    /// the keymap.
    pub(crate) fn set_palette_labels(&mut self, keymap: &Keymap) {
        let title_w = Command::ALL
            .iter()
            .map(|c| c.title().chars().count())
            .max()
            .unwrap_or(0);
        self.palette_labels = Command::ALL
            .iter()
            .filter(|c| **c != Command::ShowPalette)
            .map(|command| {
                let label = match keymap.chord_for(*command) {
                    Some(chord) => format!("{:<title_w$}    {}", command.title(), chord.label()),
                    None => command.title().to_string(),
                };
                (*command, label)
            })
            .collect();
    }

    /// Open the palette on `mode`, with `query` already typed.
    pub(crate) fn open_palette(&mut self, mode: PaletteMode, query: String) {
        self.open_menu_at(None); // the palette and a dropdown never coexist
        self.close_completion(); // nor the palette and the completion popup
        self.palette = Some(Palette {
            mode,
            input: LineInput::new(query),
            matches: Vec::new(),
            selected: 0,
            top: 0,
            input_rows: 1,
            selection_cells: Vec::new(),
            caret_cell: None,
        });
        self.palette_refresh();
    }

    /// Open the palette on an agent's question: `question` wrapped to the
    /// palette's width (at most `QUESTION_LINES` lines), and the answers
    /// it offers. One whose answers grant something (`strict`) gets the
    /// lines there is room for; if that is not all of it, only its last
    /// answer is offered, which grants nothing: what is not shown whole
    /// cannot be allowed.
    pub(crate) fn open_question(
        &mut self,
        id: u64,
        question: &str,
        choices: Vec<String>,
        strict: bool,
    ) {
        let width = FILE_PALETTE_WIDTH.min(self.width() - 40.0).max(100.0);
        let char_width = self.char_width * MENU_FONT / self.font_size;
        let columns = (((width - 2.0 * MENU_PADDING_X) / char_width) as usize).max(10);
        let most = if strict {
            // (Below them: the input's row, and the answers.)
            let below = 1 + choices.len() + 1;
            let room = (self.height() - TOP_BAR_HEIGHT - 6.0 - PALETTE_PAD * 2.0) / MENU_ROW_HEIGHT;
            (room.max(0.0) as usize)
                .saturating_sub(below)
                .clamp(1, STRICT_QUESTION_LINES)
        } else {
            QUESTION_LINES
        };
        let (mut lines, whole) = question_lines(question, columns, most);
        let mut choices = choices;
        if strict && !whole {
            lines.push("(Not shown whole: in a larger window it can be allowed.)".to_string());
            choices = choices.split_off(choices.len().saturating_sub(1));
        }
        let mode = PaletteMode::Question {
            id,
            lines,
            choices,
            strict,
        };
        self.open_palette(mode, String::new());
    }

    /// Select `range` (bytes) of what is typed in the palette, as Rename…
    /// does with the old name.
    pub(crate) fn palette_select_input(&mut self, range: std::ops::Range<usize>) {
        if let Some(palette) = self.palette.as_mut() {
            palette.input.select(range);
            self.palette_rebuild();
        }
    }

    pub(crate) fn close_palette(&mut self) {
        self.palette = None;
        self.window.request_redraw();
    }

    /// The query changed: recompute the matches (best first; ties keep the
    /// command list's order) and select the first.
    pub(crate) fn palette_refresh(&mut self) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        palette.matches = match &mut palette.mode {
            PaletteMode::Commands => {
                let mut scored: Vec<(i32, usize)> = self
                    .palette_labels
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (command, _))| {
                        fuzzy_score(palette.input.text(), command.title()).map(|score| (score, i))
                    })
                    .collect();
                scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score)); // stable
                scored.into_iter().map(|(_, i)| i).collect()
            }
            PaletteMode::Tasks { tasks } => {
                let mut scored: Vec<(i32, usize)> = tasks
                    .iter()
                    .enumerate()
                    .filter_map(|(i, task)| {
                        fuzzy_score(palette.input.text(), &task.label).map(|score| (score, i))
                    })
                    .collect();
                scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
                scored.into_iter().map(|(_, i)| i).collect()
            }
            PaletteMode::TaskConfirm { .. } => Vec::new(),
            PaletteMode::Files { files, .. } => {
                rank_files(palette.input.text(), files, FILE_MATCH_LIMIT)
            }
            PaletteMode::Search { files, hits, .. } => {
                *hits = search(palette.input.text(), files, SEARCH_HIT_LIMIT);
                (0..hits.len()).collect()
            }
            PaletteMode::References { places } => {
                let query = palette.input.text().to_lowercase();
                (0..places.len())
                    .filter(|i| {
                        let place = &places[*i];
                        query.is_empty()
                            || place.shown.to_lowercase().contains(&query)
                            || place.text.to_lowercase().contains(&query)
                    })
                    .collect()
            }
            PaletteMode::Rename { .. }
            | PaletteMode::Commit { .. }
            | PaletteMode::AgentNote { .. }
            | PaletteMode::RejectReason { .. }
            | PaletteMode::FileName { .. }
            | PaletteMode::DeleteFile { .. }
            | PaletteMode::CopyFiles { .. } => Vec::new(),
            PaletteMode::Problems { rows, .. } => {
                let query = palette.input.text().to_lowercase();
                (0..rows.len())
                    .filter(|i| query.is_empty() || rows[*i].label.to_lowercase().contains(&query))
                    .collect()
            }
            PaletteMode::Question {
                choices,
                strict: true,
                ..
            } => {
                if palette.input.is_empty() {
                    (0..choices.len()).collect()
                } else {
                    Vec::new()
                }
            }
            PaletteMode::Question { choices, .. } => {
                let mut scored: Vec<(i32, usize)> = choices
                    .iter()
                    .enumerate()
                    .filter_map(|(i, choice)| {
                        fuzzy_score(palette.input.text(), choice).map(|score| (score, i))
                    })
                    .collect();
                scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score)); // stable
                scored.into_iter().map(|(_, i)| i).collect()
            }
            PaletteMode::RecentFolders { shown: names, .. }
            | PaletteMode::Packs { shown: names, .. }
            | PaletteMode::Branches { names, .. } => {
                let mut scored: Vec<(i32, usize)> = names
                    .iter()
                    .enumerate()
                    .filter_map(|(i, name)| {
                        fuzzy_score(palette.input.text(), name).map(|score| (score, i))
                    })
                    .collect();
                scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score)); // stable
                scored.into_iter().map(|(_, i)| i).collect()
            }
            PaletteMode::Symbols { symbols, project } => {
                if *project {
                    (0..symbols.len()).collect() // the server did the matching
                } else {
                    let mut scored: Vec<(i32, usize)> = symbols
                        .iter()
                        .enumerate()
                        .filter_map(|(i, symbol)| {
                            fuzzy_score(palette.input.text(), &symbol.name).map(|score| (score, i))
                        })
                        .collect();
                    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score)); // stable
                    scored.into_iter().map(|(_, i)| i).collect()
                }
            }
            PaletteMode::Actions { titles } => {
                // (Unlike commands, in the server's order.)
                (0..titles.len())
                    .filter(|i| fuzzy_score(palette.input.text(), &titles[*i]).is_some())
                    .collect()
            }
        };
        palette.selected = 0;
        palette.top = 0;
        self.palette_rebuild();
    }

    /// Move the selection by `delta` rows, wrapping around.
    pub(crate) fn palette_move(&mut self, delta: i32) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        let n = palette.matches.len() as i32;
        if n == 0 {
            return;
        }
        palette.selected = (palette.selected as i32 + delta).rem_euclid(n) as usize;
        self.palette_rebuild();
    }

    /// Select the listed row `row` (0 = first visible), e.g. on mouse hover.
    /// Returns true if the selection changed.
    pub(crate) fn palette_select_row(&mut self, row: usize) -> bool {
        let Some(palette) = self.palette.as_mut() else {
            return false;
        };
        let idx = palette.top + row;
        if idx >= palette.matches.len() || idx == palette.selected {
            return false;
        }
        palette.selected = idx;
        self.palette_rebuild();
        true
    }

    /// The highlighted entry, if the list isn't empty.
    pub(crate) fn palette_selected(&self) -> Option<PaletteChoice> {
        let palette = self.palette.as_ref()?;
        if let PaletteMode::Rename { from } = &palette.mode {
            let name = palette.input.text().trim();
            return (!name.is_empty() && name != from)
                .then(|| PaletteChoice::Rename(name.to_string()));
        }
        if let PaletteMode::FileName { op, dir, .. } = &palette.mode {
            let name = palette.input.text().trim();
            let unchanged = matches!(op, FileOp::Rename(from)
                if from.file_name().is_some_and(|f| f.to_string_lossy() == name));
            return (!name.is_empty() && !unchanged).then(|| PaletteChoice::FileName {
                op: op.clone(),
                dir: dir.clone(),
                name: name.to_string(),
            });
        }
        if let PaletteMode::DeleteFile { path, .. } = &palette.mode {
            return Some(PaletteChoice::DeleteFile(path.clone()));
        }
        if let PaletteMode::CopyFiles { sources, dir, .. } = &palette.mode {
            return Some(PaletteChoice::CopyFiles(sources.clone(), dir.clone()));
        }
        if let PaletteMode::RejectReason { id, .. } = &palette.mode {
            return Some(PaletteChoice::Reject {
                id: *id,
                reason: palette.input.text().trim().to_string(),
            });
        }
        if let PaletteMode::AgentNote { .. } = &palette.mode {
            // (An empty note sends the selection alone.)
            return Some(PaletteChoice::AgentNote(
                palette.input.text().trim().to_string(),
            ));
        }
        if let PaletteMode::Commit { .. } = &palette.mode {
            let message = palette.input.text().trim();
            return (!message.is_empty()).then(|| PaletteChoice::Commit(message.to_string()));
        }
        if let PaletteMode::TaskConfirm { task, runnable, .. } = &palette.mode {
            return (palette.input.is_empty() && *runnable)
                .then(|| PaletteChoice::RunTask(task.clone()));
        }
        // An answer that matches none of those offered is the answer.
        if let PaletteMode::Question { id, .. } = &palette.mode
            && palette.matches.is_empty()
        {
            let text = palette.input.text().trim();
            return (!text.is_empty()).then(|| PaletteChoice::Answer {
                id: *id,
                text: text.to_string(),
            });
        }
        // A branch name that matches none is one to create.
        if let PaletteMode::Branches { .. } = &palette.mode
            && palette.matches.is_empty()
        {
            let name = palette.input.text().trim();
            return (!name.is_empty()).then(|| PaletteChoice::Branch {
                name: name.to_string(),
                create: true,
            });
        }
        let index = *palette.matches.get(palette.selected)?;
        Some(match &palette.mode {
            PaletteMode::Commands => PaletteChoice::Command(self.palette_labels.get(index)?.0),
            PaletteMode::Tasks { tasks } => PaletteChoice::Task(tasks.get(index)?.clone()),
            PaletteMode::Files { root, files, .. } => {
                PaletteChoice::File(root.join(files.get(index)?))
            }
            PaletteMode::Search {
                root, files, hits, ..
            } => {
                let hit = hits.get(index)?;
                PaletteChoice::Location {
                    path: root.join(&files.get(hit.file)?.path),
                    line: hit.line,
                    start: hit.start,
                    end: hit.end,
                }
            }
            PaletteMode::References { places } => {
                let place = places.get(index)?;
                PaletteChoice::Location {
                    path: place.path.clone(),
                    line: place.line,
                    start: place.start,
                    end: place.end,
                }
            }
            PaletteMode::Rename { .. }
            | PaletteMode::Commit { .. }
            | PaletteMode::AgentNote { .. }
            | PaletteMode::RejectReason { .. }
            | PaletteMode::FileName { .. }
            | PaletteMode::DeleteFile { .. }
            | PaletteMode::CopyFiles { .. } => return None,
            PaletteMode::TaskConfirm { .. } => return None,
            PaletteMode::Branches { names, .. } => PaletteChoice::Branch {
                name: names.get(index)?.clone(),
                create: false,
            },
            PaletteMode::Question { id, choices, .. } => PaletteChoice::Answer {
                id: *id,
                text: choices.get(index)?.clone(),
            },
            PaletteMode::Problems { rows, .. } => {
                let row = rows.get(index)?;
                PaletteChoice::Symbol {
                    path: row.path.clone(),
                    line: row.line,
                    start: row.start,
                    end: row.end,
                }
            }
            PaletteMode::Actions { .. } => PaletteChoice::Action(index),
            PaletteMode::RecentFolders { folders, .. } => {
                PaletteChoice::Folder(folders.get(index)?.clone())
            }
            PaletteMode::Packs { offers, .. } => PaletteChoice::Pack(offers.get(index)?.clone()),
            PaletteMode::Symbols { symbols, .. } => {
                let symbol = symbols.get(index)?;
                PaletteChoice::Symbol {
                    path: symbol.path.clone(),
                    line: symbol.line,
                    start: symbol.start,
                    end: symbol.end,
                }
            }
        })
    }

    /// Re-shape the palette's text: the input row, then the listed rows.
    /// Also scrolls the list so the selection is visible.
    pub(crate) fn palette_rebuild(&mut self) {
        let window_width = self.width();
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        if palette.selected < palette.top {
            palette.top = palette.selected;
        } else if palette.selected >= palette.top + PALETTE_ROWS {
            palette.top = palette.selected + 1 - PALETTE_ROWS;
        }
        // How many characters fit in a row (the palette font is the
        // document's monospace font at another size).
        let width = match palette.mode {
            PaletteMode::Commands | PaletteMode::Rename { .. } => PALETTE_WIDTH,
            _ => FILE_PALETTE_WIDTH,
        };
        let width = width.min(window_width - 40.0).max(100.0);
        let char_width = self.char_width * MENU_FONT / self.font_size;
        let columns = (((width - 2.0 * MENU_PADDING_X) / char_width) as usize).saturating_sub(3);

        let mut text = String::new();
        if let PaletteMode::Question { lines, .. } = &palette.mode {
            for line in lines {
                text.push_str(line);
                text.push('\n');
            }
        }
        if let PaletteMode::TaskConfirm {
            lines, runnable, ..
        } = &mut palette.mode
        {
            let mut wrapped = lines
                .iter()
                .flat_map(|line| wrap(line, columns.max(10)))
                .collect::<Vec<_>>();
            *runnable = wrapped.len() <= TASK_REVIEW_LINES;
            if !*runnable {
                wrapped.truncate(TASK_REVIEW_LINES - 1);
                wrapped.push("Task details do not fit; it will not run".to_string());
            }
            for line in wrapped {
                text.push_str(&line);
                text.push('\n');
            }
        }
        // The input, wrapped: a commit message or an answer can be long.
        // What the input method is composing goes at the cursor. The caret
        // is drawn after it (not typed into the text, where it would take
        // a cell of its own), unless something is selected.
        let cursor = palette.input.cursor();
        let selection = palette.input.selection();
        let (before, after) = palette.input.text().split_at(cursor);
        let mut input = format!("> {before}{}{after}", self.preedit);
        let inserted = self.preedit.len();
        let caret = 2 + cursor + inserted;
        let selected = {
            let shift = |at: usize, past: bool| 2 + at + if past { inserted } else { 0 };
            shift(selection.start, selection.start >= cursor)
                ..shift(selection.end, selection.end > cursor)
        };
        let empty_query = palette.input.is_empty();
        match &palette.mode {
            // A search says how much it found, next to the query.
            PaletteMode::Search { hits, .. } if !hits.is_empty() => {
                let more = if hits.len() == SEARCH_HIT_LIMIT {
                    "+"
                } else {
                    ""
                };
                input.push_str(&format!("    {}{more} lines", hits.len()));
            }
            PaletteMode::References { places } => {
                input.push_str(&format!("    used in {} places", places.len()));
            }
            PaletteMode::Problems { summary, .. } => {
                input.push_str(&format!("    {summary}"));
            }
            _ => {}
        }
        let rows = wrap_ranges(&input, columns.max(10));
        palette.selection_cells = selection_cells(&input, &rows, selected);
        palette.caret_cell = selection.is_empty().then(|| {
            // On the last row starting at or before it.
            let row = rows.iter().rposition(|r| r.start <= caret).unwrap_or(0);
            let indent = if row == 0 { 0 } else { 2 };
            let start = rows[row].start.min(caret);
            (row, indent + input[start..caret].chars().count())
        });
        palette.input_rows = rows.len();
        let rows: Vec<&str> = rows.iter().map(|range| &input[range.clone()]).collect();
        text.push_str(&rows.join("\n  "));
        if palette.matches.is_empty() {
            text.push_str(match &palette.mode {
                PaletteMode::Commands => "\n  no matching commands",
                PaletteMode::Tasks { .. } if empty_query => "\n  no tasks in this project",
                PaletteMode::Tasks { .. } => "\n  no matching tasks",
                PaletteMode::TaskConfirm { runnable: true, .. } => {
                    "\n  Enter runs this task · Esc cancels"
                }
                PaletteMode::TaskConfirm { .. } => "\n  Task was not run",
                PaletteMode::Files { loading: true, .. } => "\n  listing the project's files…",
                PaletteMode::Search { loading: true, .. } => "\n  reading the project's files…",
                PaletteMode::Files { .. } if empty_query => "\n  no files in this project",
                PaletteMode::Files { .. } => "\n  no matching files",
                PaletteMode::Search { .. } if empty_query => "\n  type to search the project",
                PaletteMode::Search { .. } => "\n  no matching lines",
                PaletteMode::References { .. } => "\n  no matching places",
                PaletteMode::Rename { .. } => "\n  Enter renames it wherever it is used",
                PaletteMode::Commit { what }
                | PaletteMode::AgentNote { what }
                | PaletteMode::RejectReason { what, .. }
                | PaletteMode::FileName { what, .. }
                | PaletteMode::DeleteFile { what, .. }
                | PaletteMode::CopyFiles { what, .. } => what.as_str(),
                PaletteMode::Problems { .. } => "\n  no matching problems",
                PaletteMode::Branches { .. } if empty_query => "\n  no branches",
                PaletteMode::Branches { .. } => "\n  Enter creates this branch and switches to it",
                PaletteMode::Question { .. } if empty_query => {
                    "\n  type your answer · Enter answers · Esc answers later"
                }
                PaletteMode::Question { strict: true, .. } => {
                    "\n  Enter refuses, with what you typed as the reason"
                }
                PaletteMode::Question { .. } => "\n  Enter answers with what you typed",
                PaletteMode::Actions { .. } => "\n  no matching actions",
                PaletteMode::Symbols { project: true, .. } if empty_query => {
                    "\n  type to search what the project defines"
                }
                PaletteMode::Symbols { .. } => "\n  no matching symbols",
                PaletteMode::RecentFolders { .. } if empty_query => "\n  no folders opened before",
                PaletteMode::RecentFolders { .. } => "\n  no matching folders",
                PaletteMode::Packs { loading: true, .. } => "\n  looking for language packs…",
                PaletteMode::Packs { .. } => "\n  no matching language packs",
            });
        }
        for index in palette.matches.iter().skip(palette.top).take(PALETTE_ROWS) {
            text.push_str("\n  ");
            match &palette.mode {
                PaletteMode::Commands => {
                    text.push_str(self.palette_labels.get(*index).map_or("", |l| l.1.as_str()));
                }
                PaletteMode::Tasks { tasks } => {
                    if let Some(task) = tasks.get(*index) {
                        text.extend(task.label.chars().take(columns));
                    }
                }
                PaletteMode::Files { files, .. } => {
                    text.push_str(&fit_path(&files[*index], columns));
                }
                PaletteMode::Search { files, hits, .. } => {
                    let hit = &hits[*index];
                    let file = &files[hit.file];
                    text.push_str(&fit_hit(
                        &file.path,
                        hit.line + 1,
                        &file.text[hit.line_range.clone()],
                        hit.start..hit.end,
                        columns,
                    ));
                }
                PaletteMode::References { places } => {
                    let place = &places[*index];
                    text.push_str(&fit_hit(
                        &place.shown,
                        place.line + 1,
                        &place.text,
                        place.start..place.end,
                        columns,
                    ));
                }
                PaletteMode::Rename { .. }
                | PaletteMode::Commit { .. }
                | PaletteMode::AgentNote { .. }
                | PaletteMode::RejectReason { .. }
                | PaletteMode::FileName { .. }
                | PaletteMode::DeleteFile { .. }
                | PaletteMode::CopyFiles { .. } => {}
                PaletteMode::TaskConfirm { .. } => {}
                PaletteMode::Branches { names, current } => {
                    text.extend(names[*index].chars().take(columns));
                    if names[*index] == *current {
                        text.push_str("  (current)");
                    }
                }
                PaletteMode::Actions { titles } => {
                    text.extend(titles[*index].chars().take(columns));
                }
                PaletteMode::Question { choices, .. } => {
                    text.extend(choices[*index].chars().take(columns));
                }
                PaletteMode::Problems { rows, .. } => {
                    text.extend(rows[*index].label.chars().take(columns));
                }
                PaletteMode::Symbols { symbols, .. } => {
                    text.extend(symbols[*index].label.chars().take(columns));
                }
                PaletteMode::Packs { shown, .. } => {
                    text.extend(shown[*index].chars().take(columns));
                }
                PaletteMode::RecentFolders { shown, .. } => {
                    text.push_str(&fit_path(&shown[*index], columns));
                }
            }
        }
        let mut buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(MENU_FONT, MENU_ROW_HEIGHT),
        );
        buffer.set_size(None, None);
        buffer.set_text(
            &text,
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut self.font_system, false);
        self.palette_buffer = buffer;
        self.window.request_redraw();
    }

    /// Screen-space geometry of the open palette: the whole box, and one
    /// rect per listed command row (the input row is the strip above them).
    /// `None` when the palette is closed.
    pub(crate) fn palette_geometry(&self) -> Option<(MenuRect, Vec<MenuRect>)> {
        let palette = self.palette.as_ref()?;
        let window_w = self.width();
        let widest = match palette.mode {
            PaletteMode::Commands | PaletteMode::Rename { .. } => PALETTE_WIDTH,
            _ => FILE_PALETTE_WIDTH,
        };
        let w = widest.min(window_w - 40.0).max(100.0);
        let x = ((window_w - w) / 2.0).round();
        let y = TOP_BAR_HEIGHT + 6.0;
        let listed = palette
            .matches
            .len()
            .saturating_sub(palette.top)
            .min(PALETTE_ROWS);
        // A question's lines come first.
        let char_width = self.char_width * MENU_FONT / self.font_size;
        let columns = (((w - 2.0 * MENU_PADDING_X) / char_width) as usize).saturating_sub(3);
        let header = match &palette.mode {
            PaletteMode::Question { lines, .. } => lines.len(),
            PaletteMode::TaskConfirm { lines, .. } => lines
                .iter()
                .map(|line| wrap(line, columns.max(10)).len())
                .sum::<usize>()
                .min(TASK_REVIEW_LINES),
            _ => 0,
        };
        // The input's rows, then the list (or the "no matches" line).
        let input = palette.input_rows;
        let rows = header + input + listed.max(1);
        let h = rows as f32 * MENU_ROW_HEIGHT + PALETTE_PAD * 2.0;
        let items = (0..listed)
            .map(|i| {
                (
                    x,
                    y + PALETTE_PAD + (header + input + i) as f32 * MENU_ROW_HEIGHT,
                    w,
                    MENU_ROW_HEIGHT,
                )
            })
            .collect();
        Some(((x, y, w, h), items))
    }

    /// Which listed row (0 = first visible) is at `(x, y)`, if any.
    pub(crate) fn palette_row_at(&self, x: f32, y: f32) -> Option<usize> {
        let (_, items) = self.palette_geometry()?;
        items
            .iter()
            .position(|(ix, iy, iw, ih)| x >= *ix && x < ix + iw && y >= *iy && y < iy + ih)
    }

    /// Where the input's selection is drawn, in screen space.
    pub(crate) fn palette_selection_rects(&self) -> Vec<MenuRect> {
        let Some(palette) = self.palette.as_ref() else {
            return Vec::new();
        };
        let cells = palette.selection_cells.iter();
        cells
            .filter_map(|(row, start, end)| {
                let (x, y, char_width) = self.palette_cell(*row, *start)?;
                Some((x, y, (end - start) as f32 * char_width, MENU_ROW_HEIGHT))
            })
            .collect()
    }

    /// Where the input's caret is drawn, in screen space: a thin bar
    /// between two characters.
    pub(crate) fn palette_caret_rect(&self) -> Option<MenuRect> {
        let (row, column) = self.palette.as_ref()?.caret_cell?;
        let (x, y, _) = self.palette_cell(row, column)?;
        Some((x - 1.0, y + 3.0, 2.0, MENU_ROW_HEIGHT - 6.0))
    }

    /// The top-left corner of the cell at `column` of the input's `row`,
    /// and the width of a cell.
    fn palette_cell(&self, row: usize, column: usize) -> Option<(f32, f32, f32)> {
        let palette = self.palette.as_ref()?;
        let (x, y) = self.palette_text_origin()?;
        let header = match &palette.mode {
            PaletteMode::Question { lines, .. } => lines.len(),
            _ => 0,
        };
        let char_width = self.char_width * MENU_FONT / self.font_size;
        Some((
            x + column as f32 * char_width,
            y + (header + row) as f32 * MENU_ROW_HEIGHT,
            char_width,
        ))
    }

    /// Where the palette's text goes: the top-left corner of its first row.
    pub(crate) fn palette_text_origin(&self) -> Option<(f32, f32)> {
        let ((x, y, _, _), _) = self.palette_geometry()?;
        Some((x + MENU_PADDING_X, y + PALETTE_PAD))
    }
}

/// The most lines of a question the palette shows; and of one whose
/// answers grant something, which is to be seen whole.
const QUESTION_LINES: usize = 6;
const STRICT_QUESTION_LINES: usize = 16;

/// `question` in lines of at most `columns` characters, at most `most`
/// of them (the last one then ends in `…`); and whether that is all of it.
fn question_lines(question: &str, columns: usize, most: usize) -> (Vec<String>, bool) {
    let mut lines = wrap(question, columns);
    let whole = lines.len() <= most;
    if !whole {
        lines.truncate(most);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    (lines, whole)
}

/// `text` in lines of at most `columns` characters, broken after a space
/// where it can be (the spaces there go); its own line breaks are kept,
/// and so are the spaces within a line.
fn wrap(text: &str, columns: usize) -> Vec<String> {
    let ranges = wrap_ranges(text, columns);
    ranges
        .into_iter()
        .map(|range| text[range].to_string())
        .collect()
}

/// The cells the selection `selected` takes on each of `rows` it is on
/// (the rows of `input`, as `wrap_ranges` gives them): the row, and from
/// which column to which. Rows after the first are indented by two.
fn selection_cells(
    input: &str,
    rows: &[std::ops::Range<usize>],
    selected: std::ops::Range<usize>,
) -> Vec<(usize, usize, usize)> {
    rows.iter()
        .enumerate()
        .filter_map(|(row, range)| {
            let start = selected.start.max(range.start);
            let end = selected.end.min(range.end);
            // (A row the selection is not on has its start after its end:
            // nothing of it may be sliced.)
            (start < end).then(|| {
                let indent = if row == 0 { 0 } else { 2 };
                let column = indent + input[range.start..start].chars().count();
                (row, column, column + input[start..end].chars().count())
            })
        })
        .collect()
}

/// The lines `wrap` breaks `text` into, as byte ranges of it.
fn wrap_ranges(text: &str, columns: usize) -> Vec<std::ops::Range<usize>> {
    let columns = columns.max(1);
    let chars = |range: std::ops::Range<usize>| text[range].chars().count();
    let trimmed =
        |range: std::ops::Range<usize>| range.start..range.start + text[range].trim_end().len();
    let mut lines = Vec::new();
    let mut offset = 0;
    for paragraph in text.split_inclusive('\n') {
        let base = offset;
        offset += paragraph.len();
        let paragraph = paragraph.strip_suffix('\n').unwrap_or(paragraph);
        let paragraph = paragraph.strip_suffix('\r').unwrap_or(paragraph);
        // The line being filled, and where the next token starts.
        let (mut start, mut end) = (base, base);
        let mut at = base;
        for token in paragraph.split_inclusive(' ') {
            let word = token.trim_end_matches(' ');
            let have = chars(start..end);
            if have > 0 && have + word.chars().count() > columns {
                lines.push(trimmed(start..end));
                start = at;
            }
            // A word longer than a line is cut where the line ends.
            let token_end = at + token.len();
            let mut rest = at;
            loop {
                let have = chars(start..rest);
                let left = &text[rest..token_end];
                if have + left.chars().count() <= columns
                    || have + left.chars().filter(|c| *c != ' ').count() <= columns
                {
                    break;
                }
                let room = columns - have;
                let cut = rest + left.char_indices().nth(room).map_or(left.len(), |(i, _)| i);
                lines.push(start..cut);
                (start, rest) = (cut, cut);
            }
            (end, at) = (token_end, token_end);
        }
        lines.push(trimmed(start..end));
    }
    if lines.is_empty() {
        lines.push(0..0);
    }
    lines
}

/// `path` cut to at most `columns` characters. The end of a path says the
/// most (the file name), so a long one loses its beginning.
fn fit_path(path: &str, columns: usize) -> String {
    let len = path.chars().count();
    if len <= columns {
        return path.to_string();
    }
    let keep = columns.saturating_sub(1);
    let tail: String = path.chars().skip(len - keep).collect();
    format!("…{tail}")
}

/// A search result as one row of at most `columns` characters:
/// `path:line: text`. `line_number` is 1-based, `text` the whole line and
/// `matched` the byte range of the match in it. The path may lose its
/// beginning; the text loses its indentation and, if the match would
/// otherwise be cut off, its beginning too.
fn fit_hit(
    path: &str,
    line_number: usize,
    text: &str,
    matched: std::ops::Range<usize>,
    columns: usize,
) -> String {
    let location = format!("{}:{line_number}: ", fit_path(path, columns / 2));
    let room = columns.saturating_sub(location.chars().count());

    let indent = text.len() - text.trim_start().len();
    let shown: Vec<char> = text[indent..]
        .chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .collect();
    // Where the match starts and ends, in characters of `shown`.
    let chars_to = |byte: usize| text.get(indent..byte).map_or(0, |t| t.chars().count());
    let (at, until) = (chars_to(matched.start), chars_to(matched.end));
    // If the match would not fit, cut the start off instead — keeping a
    // little of what precedes the match.
    let skip = if until > room {
        at.saturating_sub(room / 4)
    } else {
        0
    };
    let mut row = location;
    if skip > 0 {
        row.push('…');
    }
    let room = room.saturating_sub(usize::from(skip > 0));
    row.extend(shown.iter().skip(skip).take(room));
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_wraps_between_words() {
        assert_eq!(
            wrap("Which of these should I rename first?", 16),
            ["Which of these", "should I rename", "first?"]
        );
        // Its own line breaks stay; a word too long for a line is cut.
        assert_eq!(wrap("a\nb", 10), ["a", "b"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        // Spaces within a line stay as typed.
        assert_eq!(wrap("> a  b▏", 20), ["> a  b▏"]);
        assert_eq!(wrap("", 5), [""]);
    }

    #[test]
    fn the_palette_takes_the_files_it_is_waiting_for() {
        use crate::project::Loaded;
        let root = |name: &str| std::path::PathBuf::from(name);
        let listed = |of: &str| Loaded::Files {
            root: root(of),
            files: vec!["a.rs".to_string()],
        };
        let read = |of: &str| Loaded::Texts {
            root: root(of),
            files: vec![SearchFile {
                path: "a.rs".to_string(),
                text: "fn a() {}".to_string(),
            }],
        };
        let waiting = || PaletteMode::Files {
            root: root("/p"),
            files: Vec::new(),
            loading: true,
        };

        // Go to File, opened before its files were listed, takes them.
        let mut mode = waiting();
        assert!(mode.take(listed("/p")));
        let PaletteMode::Files { files, loading, .. } = &mode else {
            panic!("another mode");
        };
        assert_eq!(
            (files.as_slice(), *loading),
            (&["a.rs".to_string()][..], false)
        );
        // Not a second time (it was opened twice, quickly).
        assert!(!mode.take(listed("/p")));

        // Nor those of another folder, or the texts of a search.
        let mut mode = waiting();
        assert!(!mode.take(listed("/other")));
        assert!(!mode.take(read("/p")));
        // And a palette opened on something else meanwhile takes nothing.
        assert!(!PaletteMode::Commands.take(listed("/p")));

        // Find in Files takes the texts read.
        let mut mode = PaletteMode::Search {
            root: root("/p"),
            files: Vec::new(),
            hits: Vec::new(),
            loading: true,
        };
        assert!(!mode.take(listed("/p")));
        assert!(mode.take(read("/p")));
        let PaletteMode::Search { files, loading, .. } = &mode else {
            panic!("another mode");
        };
        assert_eq!((files.len(), *loading), (1, false));
    }

    #[test]
    fn a_question_says_whether_it_is_shown_whole() {
        let question = "Run `cargo build --release` in the terminal?";
        let (lines, whole) = question_lines(question, 16, 6);
        assert!(whole);
        assert_eq!(lines.join(" "), question);
        // Cut, it says so: the command after the sixth line would run
        // unseen. (Then only "Don't run it" is offered.)
        let (lines, whole) = question_lines(question, 16, 2);
        assert!(!whole);
        assert_eq!(lines, ["Run `cargo build", "--release` in…"]);
    }

    #[test]
    fn a_selection_is_marked_on_the_rows_it_is_on() {
        let input = "> one two three four";
        let rows = wrap_ranges(input, 9);
        assert_eq!(rows, [0..9, 10..15, 16..20]);
        // On one row, and across a break (the later rows are indented).
        assert_eq!(selection_cells(input, &rows, 2..5), [(0, 2, 5)]);
        assert_eq!(
            selection_cells(input, &rows, 6..18),
            [(0, 6, 9), (1, 2, 7), (2, 2, 4)]
        );
        // Nothing selected, the caret on a row before the last (Home in a
        // long commit message): the rows after it were sliced from their
        // start back to the caret, which panicked.
        assert!(selection_cells(input, &rows, 3..3).is_empty());
        assert_eq!(selection_cells(input, &rows, 0..4), [(0, 0, 4)]);
        // And one that ends before a row starts, in the space between.
        assert!(selection_cells(input, &rows, 9..10).is_empty());
    }

    #[test]
    fn search_rows_show_the_location_and_the_match() {
        // Fits: indentation dropped, tabs turned into spaces.
        assert_eq!(
            fit_hit("src/a.rs", 7, "    let\tx = 1;", 8..9, 60),
            "src/a.rs:7: let x = 1;"
        );
        // Too long: cut at the end.
        assert_eq!(
            fit_hit("a.rs", 1, "let value = compute();", 4..9, 20),
            "a.rs:1: let value = "
        );
        // The match is far into the line: the start goes instead.
        let line = format!("{}needle here", "x".repeat(80));
        let row = fit_hit("a.rs", 1, &line, 80..86, 40);
        assert!(row.starts_with("a.rs:1: …x"), "{row}");
        assert!(row.contains("needle"), "{row}");
        assert!(row.chars().count() <= 40, "{row}");
        // And a long tail after the match is cut at the row's width.
        let line = format!("{}needle {}", "x".repeat(80), "y".repeat(80));
        assert_eq!(fit_hit("a.rs", 1, &line, 80..86, 40).chars().count(), 40);
    }

    #[test]
    fn long_paths_keep_their_end() {
        assert_eq!(fit_path("src/main.rs", 20), "src/main.rs");
        assert_eq!(fit_path("src/main.rs", 11), "src/main.rs");
        assert_eq!(fit_path("src/view/palette.rs", 11), "…palette.rs");
        assert_eq!(fit_path("größe/datei.rs", 9), "…datei.rs");
        assert_eq!(fit_path("abc", 0), "…");
    }
}
