//! Files brought into the project: dropped on the file tree, or pasted
//! into it with Ctrl+V (Cmd+V on a Mac) while the tree has the keyboard.
//! Each is copied into a folder of the tree — dropped onto a folder's row
//! into it, onto a file's row into the folder that file is in, anywhere
//! else in the tree into its root; pasted into the selected folder (or the
//! one the selected file is in, or the root). A name that is already in
//! the way is asked about: Enter replaces, Esc keeps.
//!
//! Which of the two it was — dropped on the tree or on the documents —
//! needs where in the window the file was let go, which not every system
//! says: during a drag the mouse's moves do not reach the window on
//! Windows, X11 and a Mac, so there the pointer's place is asked directly.
//! Under Wayland the drag listener brings its own motion events with the
//! dropped file.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::app::Application;
use crate::view::layout::{STATUS_BAR_HEIGHT, TOP_BAR_HEIGHT};
use crate::view::palette::PaletteMode;

impl Application {
    /// The folder of the file tree a drop at the pointer's place is into:
    /// the folder of the row under it, the folder the file of that row is
    /// in, or the tree's root — `None` for a drop not on the tree (which
    /// must be open, showing files, not the source-control list).
    pub(crate) fn tree_folder_at_drop(&mut self, at: Option<(f32, f32)>) -> Option<PathBuf> {
        if !self
            .window_state
            .as_ref()
            .is_some_and(|state| state.sidebar_open && !state.sidebar_changes)
        {
            return None;
        }
        let (x, y) = at.or_else(|| self.drop_position())?;
        let state = self.window_state.as_ref()?;
        // The tree's own area: below the bars, left of its edge, above the
        // status bar.
        if x < 0.0
            || x >= state.sidebar_width
            || y < TOP_BAR_HEIGHT
            || y >= state.height() - STATUS_BAR_HEIGHT
        {
            return None;
        }
        match state.sidebar_row_at(y) {
            Some(row) => {
                let entry = &state.sidebar_entries[row];
                if entry.is_dir {
                    Some(entry.path.clone())
                } else {
                    entry.path.parent().map(Path::to_path_buf)
                }
            }
            // Below the last row: the tree's root.
            None => state.sidebar_root.clone(),
        }
    }

    /// Where the pointer is at the moment of a drop, in window coordinates
    /// (logical pixels): asked of the system where it can say. A real
    /// window does not fall back to an old cursor position, which may be
    /// from before the drag; a test's windowless app uses its last position.
    fn drop_position(&mut self) -> Option<(f32, f32)> {
        if let Some(position) = self.pending_drop_position {
            return position;
        }
        let position = {
            let state = self.window_state.as_ref()?;
            #[cfg(target_os = "macos")]
            let position = mac_pointer(state);
            #[cfg(target_os = "windows")]
            let position = windows_pointer(state);
            #[cfg(target_os = "linux")]
            let position = x11_pointer(state);
            #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
            let position = None::<(f32, f32)>;
            position.or_else(|| {
                if state.window.winit().is_none() {
                    state.last_mouse
                } else {
                    None
                }
            })
        };
        self.pending_drop_position = Some(position);
        position
    }

    /// The files dropped on the tree since, copied into it, all at once
    /// when the event batch is done: a drop names many files, and a name
    /// that is taken is asked about once for them. If more than one folder
    /// is involved, only one question is open at a time; the others wait
    /// for the next event batch after this one is answered.
    pub(crate) fn flush_dropped(&mut self) {
        self.pending_drop_position = None;
        if self.pending_drops.is_empty()
            || self
                .window_state
                .as_ref()
                .is_some_and(|state| state.palette.is_some())
        {
            return;
        }
        let pending = std::mem::take(&mut self.pending_drops);
        // One call per folder dropped on (usually one; the pointer may
        // have moved between two drops in the same batch).
        let mut groups: VecDeque<(PathBuf, Vec<PathBuf>)> = VecDeque::new();
        for (source, dir) in pending {
            if let Some((_, sources)) = groups.iter_mut().find(|(at, _)| *at == dir) {
                sources.push(source);
            } else {
                groups.push_back((dir, vec![source]));
            }
        }
        while let Some((dir, sources)) = groups.pop_front() {
            self.copy_to_tree(sources, dir);
            let asking = self.window_state.as_ref().is_some_and(|state| {
                matches!(
                    state.palette.as_ref().map(|palette| &palette.mode),
                    Some(PaletteMode::CopyFiles { .. })
                )
            });
            if asking {
                // This question owns the current group. The others stay
                // pending until it is answered, rather than replacing its
                // palette with another question.
                self.pending_drops = groups
                    .into_iter()
                    .flat_map(|(dir, sources)| {
                        sources.into_iter().map(move |source| (source, dir.clone()))
                    })
                    .collect();
                return;
            }
        }
    }

    /// Copy `sources` — files and folders from outside — into the folder
    /// `dir` of the tree: what is dropped on it or pasted into it. What is
    /// already there under the same name is asked about first.
    fn copy_to_tree(&mut self, sources: Vec<PathBuf>, dir: PathBuf) {
        if sources.is_empty() {
            return;
        }
        if let Some(err) = duplicate_names(&sources) {
            self.notify(err);
            return;
        }
        let total = sources.len();
        let first_name = sources
            .first()
            .and_then(|source| source.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        // What is already there under the same name is the same file:
        // nothing to do.
        let todo: Vec<PathBuf> = sources
            .into_iter()
            .filter(|source| match source.file_name() {
                Some(name) => !super::file_ops::same_file(source, &dir.join(name)),
                None => false,
            })
            .collect();
        if todo.is_empty() {
            match (total, first_name) {
                (1, Some(name)) => self.notify(format!("{name} is already there")),
                _ => self.notify("They are already there".to_string()),
            }
            return;
        }
        // A name that is taken: asked about before anything is copied.
        let taken: Vec<&PathBuf> = todo
            .iter()
            .filter(|source| {
                source
                    .file_name()
                    .is_some_and(|name| std::fs::symlink_metadata(dir.join(name)).is_ok())
            })
            .collect();
        if taken.is_empty() {
            self.copy_into_tree(todo, dir, false);
            return;
        }
        let what = if taken.len() == 1 {
            let name = taken[0]
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            format!("\n  {name} is already there · Enter replaces it · Esc keeps it")
        } else {
            format!(
                "\n  {} are already there · Enter replaces them · Esc keeps them",
                taken.len()
            )
        };
        if let Some(state) = self.window_state.as_mut() {
            state.open_palette(
                PaletteMode::CopyFiles {
                    sources: todo,
                    dir,
                    what,
                },
                String::new(),
            );
        } else {
            // Without a window there is nobody to ask: keep the old name.
            self.copy_into_tree(todo, dir, false);
        }
    }

    /// Copy what was left to copy, replacing what is there with `replace`.
    pub(crate) fn copy_into_tree(&mut self, sources: Vec<PathBuf>, dir: PathBuf, replace: bool) {
        if let Some(err) = duplicate_names(&sources) {
            self.notify(err);
            return;
        }
        let mut copied: Vec<PathBuf> = Vec::new();
        let mut failed: Option<String> = None;
        for source in &sources {
            match copy_into(source, &dir, replace) {
                Ok(dest) => copied.push(dest),
                Err(err) => {
                    failed.get_or_insert_with(|| {
                        format!("Could not copy {}: {err}", source.display())
                    });
                }
            }
        }
        if let Some(first) = copied.first() {
            self.show_in_tree(first);
        }
        if let Some(err) = failed {
            self.notify(err);
        } else if copied.len() == 1 {
            let name = copied[0]
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            self.notify(format!("Copied {name} to {}", self.shown_path(&dir)));
        } else if !copied.is_empty() {
            self.notify(format!(
                "Copied {} files to {}",
                copied.len(),
                self.shown_path(&dir)
            ));
        }
    }

    /// Paste with the file tree's keyboard or menu command: the files
    /// copied in the file manager go into the selected folder, or the one
    /// the selected file is in, or the tree's root. Returns whether the
    /// command was taken; with no files on the clipboard it is left for the
    /// document's text paste.
    pub(crate) fn paste_into_tree(&mut self) -> bool {
        let in_tree = self.window_state.as_ref().is_some_and(|state| {
            state.sidebar_open && state.sidebar_focused && !state.sidebar_changes
        });
        if !in_tree {
            return false;
        }
        let files = self.copied_files();
        if files.is_empty() {
            return false;
        }
        let Some(dir) = self.paste_folder() else {
            self.notify("Open a folder to paste into".to_string());
            return true;
        };
        self.copy_to_tree(files, dir);
        true
    }

    /// The folder pasting goes into: the selected one, else the one the
    /// selected file is in, else the tree's root.
    fn paste_folder(&self) -> Option<PathBuf> {
        let state = self.window_state.as_ref()?;
        if let Some(entry) = state.sidebar_entries.get(state.sidebar_selected) {
            if entry.is_dir {
                return Some(entry.path.clone());
            }
            return entry.path.parent().map(Path::to_path_buf);
        }
        state.sidebar_root.clone()
    }

    /// The files on the clipboard: copied in the file manager.
    fn copied_files(&mut self) -> Vec<PathBuf> {
        #[cfg(all(target_os = "macos", not(test)))]
        {
            super::mac_drop::copied_files()
        }
        #[cfg(not(all(target_os = "macos", not(test))))]
        {
            self.clipboard()
                .and_then(|clipboard| clipboard.get().file_list().ok())
                .unwrap_or_default()
        }
    }
}

/// Copy `src` — a file, or a folder with everything in it — into `dir`,
/// under its own name. With `replace`, what is there already is gone;
/// else a name that is taken is an error. Already the same file there:
/// nothing to do. Returns what was copied to.
///
/// The new entry is made in a temporary sibling first. An old entry is
/// moved aside only after that copy succeeds, and is put back if the final
/// rename fails: a failed replacement does not destroy the old one.
fn copy_into(src: &Path, dir: &Path, replace: bool) -> Result<PathBuf, String> {
    let name = src
        .file_name()
        .ok_or_else(|| format!("{} has no name", src.display()))?;
    let dest = dir.join(name);
    if super::file_ops::same_file(src, &dest) {
        return Ok(dest);
    }
    // Neither direction of overlap is safe. In particular, replacing a
    // destination that contains the source would remove the source before
    // it could be read. Resolve missing names through their nearest
    // existing ancestor, so a symlinked parent cannot hide the overlap.
    let source = resolved_path(src, true);
    let source_entry = resolved_path(src, false);
    let destination = resolved_path(&dest, false);
    if paths_overlap(&source, &destination) || paths_overlap(&source_entry, &destination) {
        return Err("A folder cannot be copied into itself".to_string());
    }
    match std::fs::symlink_metadata(&dest) {
        Ok(_) if !replace => return Err(format!("{} is there already", dest.display())),
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("Could not read {}: {err}", dest.display())),
    }
    std::fs::create_dir_all(dir)
        .map_err(|err| format!("Could not create {}: {err}", dir.display()))?;
    let stage = make_stage(dir)?;
    let staged = stage.join("new");
    if let Err(err) = copy_entry(src, &staged) {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(err);
    }

    // Ask again after the copy: another program may have made the name in
    // the meantime, and without replace that must not be overwritten.
    let old = stage.join("old");
    match std::fs::symlink_metadata(&dest) {
        Ok(_) if !replace => {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(format!("{} is there already", dest.display()));
        }
        Ok(_) => {
            if let Err(err) = crate::platform::rename(&dest, &old) {
                let _ = std::fs::remove_dir_all(&stage);
                return Err(format!("Could not replace {}: {err}", dest.display()));
            }
            if let Err(err) = crate::platform::rename(&staged, &dest) {
                return match crate::platform::rename(&old, &dest) {
                    Ok(()) => {
                        let _ = std::fs::remove_dir_all(&stage);
                        Err(format!("Could not replace {}: {err}", dest.display()))
                    }
                    Err(rollback) => Err(format!(
                        "Could not replace {}: {err}; rollback failed: {rollback}; the old entry is kept at {}",
                        dest.display(),
                        old.display()
                    )),
                };
            }
            // The new entry is in place. If cleaning the old one up fails,
            // leaving it in the private stage is safer than reporting a
            // failed copy after a successful replacement.
            let _ = std::fs::remove_dir_all(&stage);
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if let Err(err) = crate::platform::rename(&staged, &dest) {
                let _ = std::fs::remove_dir_all(&stage);
                return Err(format!("Could not copy to {}: {err}", dest.display()));
            }
            let _ = std::fs::remove_dir_all(&stage);
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(format!("Could not read {}: {err}", dest.display()));
        }
    }
    Ok(dest)
}

/// A private, uniquely named sibling of the destination, made with
/// `create_dir` so another process cannot take its name first.
fn make_stage(dir: &Path) -> Result<PathBuf, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let stage = dir.join(format!(".lighted-copy-{}-{id}", std::process::id()));
        match std::fs::create_dir(&stage) {
            Ok(()) => return Ok(stage),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(format!(
                    "Could not make a temporary folder in {}: {err}",
                    dir.display()
                ));
            }
        }
    }
    Err(format!(
        "Could not make a temporary folder in {}",
        dir.display()
    ))
}

/// The absolute name of `path`, with every existing parent resolved. When
/// `follow_final` is false, the last name itself is not resolved: replacing
/// a symbolic link replaces the link, not what it points at. Missing names
/// are appended after the nearest existing ancestor.
fn resolved_path(path: &Path, follow_final: bool) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut current = if follow_final {
        absolute.clone()
    } else {
        absolute.parent().unwrap_or(Path::new("")).to_path_buf()
    };
    let mut tail: Vec<PathBuf> = if follow_final {
        Vec::new()
    } else {
        absolute
            .components()
            .next_back()
            .map(|part| PathBuf::from(part.as_os_str()))
            .into_iter()
            .collect()
    };
    loop {
        if let Ok(real) = crate::platform::canonicalize(&current) {
            return append_parts(real, &tail);
        }
        let Some(part) = current.components().next_back() else {
            break;
        };
        if matches!(part, Component::RootDir | Component::Prefix(_)) {
            break;
        }
        tail.push(PathBuf::from(part.as_os_str()));
        let Some(parent) = current.parent() else {
            break;
        };
        if parent == current {
            break;
        }
        current = parent.to_path_buf();
    }
    append_parts(current, &tail)
}

/// Append the names that did not exist yet, resolving `.` and `..` in
/// that unresolved tail. Existing ancestors have already been canonicalized.
fn append_parts(mut base: PathBuf, tail: &[PathBuf]) -> PathBuf {
    for part in tail.iter().rev() {
        if part == Path::new("..") {
            base.pop();
        } else if part != Path::new(".") {
            base.push(part);
        }
    }
    base
}

/// Do two resolved names contain one another? Windows names are folded
/// because its file system normally is not case-sensitive.
fn paths_overlap(a: &Path, b: &Path) -> bool {
    path_starts_with(a, b) || path_starts_with(b, a)
}

#[cfg(not(windows))]
fn path_starts_with(path: &Path, ancestor: &Path) -> bool {
    path.starts_with(ancestor)
}

#[cfg(windows)]
fn path_starts_with(path: &Path, ancestor: &Path) -> bool {
    let fold =
        |path: &Path| PathBuf::from(path.to_string_lossy().replace('/', "\\").to_lowercase());
    fold(path).starts_with(fold(ancestor))
}

/// Two different sources cannot both take the same destination name:
/// without a pre-existing name there would be no question to ask, and with
/// replace the second would silently overwrite the first.
fn duplicate_names(sources: &[PathBuf]) -> Option<String> {
    let mut names: Vec<(&OsStr, &PathBuf)> = Vec::new();
    for source in sources {
        let Some(name) = source.file_name() else {
            return Some(format!("{} has no name", source.display()));
        };
        for (other_name, other) in &names {
            if names_equal(other_name, name) {
                return Some(format!(
                    "Could not copy {} and {}: both are named {}",
                    other.display(),
                    source.display(),
                    name.to_string_lossy()
                ));
            }
        }
        names.push((name, source));
    }
    None
}

#[cfg(not(windows))]
fn names_equal(a: &OsStr, b: &OsStr) -> bool {
    a == b
}

#[cfg(windows)]
fn names_equal(a: &OsStr, b: &OsStr) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Copy the folder `src` to `dest`, which does not exist yet: every entry
/// in it, folders with everything in them.
fn copy_tree(src: &Path, dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest)
        .map_err(|err| format!("Could not create {}: {err}", dest.display()))?;
    let entries =
        std::fs::read_dir(src).map_err(|err| format!("Could not read {}: {err}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| err.to_string())?;
        copy_entry(&entry.path(), &dest.join(entry.file_name()))?;
    }
    Ok(())
}

/// One entry of a folder being copied: a file, a folder, or a symbolic
/// link, which is made again as one.
fn copy_entry(from: &Path, to: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(from)
        .map_err(|err| format!("Could not read {}: {err}", from.display()))?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let target = std::fs::read_link(from)
            .map_err(|err| format!("Could not read {}: {err}", from.display()))?;
        if make_symlink(&target, to, from.is_dir()).is_ok() {
            return Ok(());
        }
        // Where a link cannot be made (Windows without the right), a file
        // it points at is copied instead. A folder link is refused rather
        // than followed: following one could lead back into this copy.
        if !from.exists() {
            return Err(format!(
                "Could not copy {}: the link is broken",
                from.display()
            ));
        }
        if from.is_dir() {
            return Err(format!(
                "Could not copy {}: the folder link could not be made",
                from.display()
            ));
        }
    }
    if from.is_dir() {
        copy_tree(from, to)
    } else {
        std::fs::copy(from, to)
            .map(drop)
            .map_err(|err| format!("Could not copy {}: {err}", from.display()))?;
        Ok(())
    }
}

/// Make `to` a symbolic link to `target`.
#[cfg(unix)]
fn make_symlink(target: &Path, to: &Path, _is_dir: bool) -> Result<(), String> {
    std::os::unix::fs::symlink(target, to)
        .map(drop)
        .map_err(|err| err.to_string())
}

/// Make `to` a symbolic link to `target`, as a file or a folder link.
#[cfg(windows)]
fn make_symlink(target: &Path, to: &Path, is_dir: bool) -> Result<(), String> {
    let made = if is_dir {
        std::os::windows::fs::symlink_dir(target, to)
    } else {
        std::os::windows::fs::symlink_file(target, to)
    };
    made.map_err(|err| err.to_string())
}

/// On a Mac: where the pointer is, in window coordinates. `NSEvent`'s
/// mouse moves do not reach the window during a drag, but the pointer's
/// place is asked here: screen coordinates, turned into the window's.
#[cfg(target_os = "macos")]
fn mac_pointer(state: &crate::view::WindowState) -> Option<(f32, f32)> {
    use objc2_app_kit::NSEvent;
    let mouse = NSEvent::mouseLocation();
    mac_screen_position(state, mouse.x, mouse.y)
}

/// Convert a screen point captured during a drag into lighted's logical
/// window coordinates. Used for winit's path-only file-drop events.
#[cfg(target_os = "macos")]
pub(crate) fn mac_screen_position(
    state: &crate::view::WindowState,
    x: f64,
    y: f64,
) -> Option<(f32, f32)> {
    mac_position(state, x, y, true)
}

/// Convert `NSDraggingInfo::draggingLocation`, which AppKit expresses in
/// the destination window's base coordinates, into lighted's logical
/// window coordinates. Also used for AppKit's promised-file callbacks.
#[cfg(target_os = "macos")]
pub(crate) fn mac_window_position(
    state: &crate::view::WindowState,
    x: f64,
    y: f64,
) -> Option<(f32, f32)> {
    mac_position(state, x, y, false)
}

#[cfg(target_os = "macos")]
fn mac_position(
    state: &crate::view::WindowState,
    x: f64,
    y: f64,
    from_screen: bool,
) -> Option<(f32, f32)> {
    use objc2_app_kit::NSView;
    use objc2_foundation::NSPoint;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let window = state.window.winit()?;
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: winit's view, which lives as long as `window`.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    let window = view.window()?;
    let point = NSPoint { x, y };
    // This is winit's own conversion: a window point becomes a point in
    // its flipped view, whose origin is the top left. A screen point first
    // becomes a window point. Lighted's logical pixels are the AppKit points
    // divided by the zoom.
    let point = if from_screen {
        window.convertPointFromScreen(point)
    } else {
        point
    };
    let point = view.convertPoint_fromView(point, None);
    let zoom = state.ui_scale as f64;
    Some(((point.x / zoom) as f32, (point.y / zoom) as f32))
}

/// On Windows: where the pointer is, in window coordinates.
#[cfg(target_os = "windows")]
fn windows_pointer(state: &crate::view::WindowState) -> Option<(f32, f32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let window = state.window.winit()?;
    let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    // (winit's handle is an `isize`, this windows-sys's a pointer.)
    let hwnd = handle.hwnd.get() as *mut core::ffi::c_void;
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: `point` is valid, and `hwnd` is the window's own.
    if unsafe { GetCursorPos(&mut point) == 0 || ScreenToClient(hwnd, &mut point) == 0 } {
        return None;
    }
    let scale = state.scale();
    Some((point.x as f32 / scale, point.y as f32 / scale))
}

/// Under X11: where the pointer is, in window coordinates. The query uses
/// winit's own display, not a second connection with different authentication.
#[cfg(target_os = "linux")]
fn x11_pointer(state: &crate::view::WindowState) -> Option<(f32, f32)> {
    use winit::raw_window_handle::{
        HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    };
    use x11rb::protocol::xproto::ConnectionExt;

    let window = state.window.winit()?;
    let display = window.display_handle().ok()?.as_raw();
    let window = window.window_handle().ok()?.as_raw();
    let scale = state.scale();
    match (display, window) {
        (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(window)) => {
            let display = display.display?.as_ptr() as *mut x11_dl::xlib::Display;
            let xlib = x11_dl::xlib::Xlib::open().ok()?;
            let (mut root, mut child) = (0, 0);
            let (mut root_x, mut root_y, mut win_x, mut win_y) = (0, 0, 0, 0);
            let mut mask = 0;
            // SAFETY: `display` is winit's live Xlib display, `window` belongs
            // to it, and every out-pointer is valid for the call.
            let answered = unsafe {
                (xlib.XQueryPointer)(
                    display,
                    window.window as _,
                    &mut root,
                    &mut child,
                    &mut root_x,
                    &mut root_y,
                    &mut win_x,
                    &mut win_y,
                    &mut mask,
                )
            };
            (answered != 0).then_some((win_x as f32 / scale, win_y as f32 / scale))
        }
        (RawDisplayHandle::Xcb(display), RawWindowHandle::Xcb(window)) => {
            let connection = display.connection?.as_ptr();
            // SAFETY: winit owns this connection for at least as long as its
            // window. The wrapper does not disconnect it when dropped.
            let connection = unsafe {
                x11rb::xcb_ffi::XCBConnection::from_raw_xcb_connection(connection, false)
            }
            .ok()?;
            let reply = connection
                .query_pointer(window.window.get())
                .ok()?
                .reply()
                .ok()?;
            Some((reply.win_x as f32 / scale, reply.win_y as f32 / scale))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of the test's own, gone when the test is done.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("lighted-into-tree-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::platform::canonicalize(&dir).unwrap()
    }

    #[test]
    fn a_file_is_copied_into_a_folder() {
        let dir = scratch("file");
        let src = dir.join("src.txt");
        std::fs::write(&src, "text").unwrap();
        let into = dir.join("into");
        std::fs::create_dir(&into).unwrap();
        let copied = copy_into(&src, &into, false).unwrap();
        assert_eq!(copied, into.join("src.txt"));
        assert_eq!(std::fs::read_to_string(&copied).unwrap(), "text");
        assert_eq!(std::fs::read_to_string(&src).unwrap(), "text");
        // Not over what is there, unless asked to replace.
        std::fs::write(&copied, "other").unwrap();
        assert!(copy_into(&src, &into, false).is_err());
        assert_eq!(std::fs::read_to_string(&copied).unwrap(), "other");
        copy_into(&src, &into, true).unwrap();
        assert_eq!(std::fs::read_to_string(&copied).unwrap(), "text");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_is_copied_with_everything_in_it() {
        let dir = scratch("folder");
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), "a").unwrap();
        std::fs::write(src.join("sub/b.txt"), "b").unwrap();
        let into = dir.join("into");
        std::fs::create_dir(&into).unwrap();
        let copied = copy_into(&src, &into, false).unwrap();
        assert_eq!(std::fs::read_to_string(copied.join("a.txt")).unwrap(), "a");
        assert_eq!(
            std::fs::read_to_string(copied.join("sub/b.txt")).unwrap(),
            "b"
        );
        // Replacing a folder takes what was in it along with it.
        std::fs::write(copied.join("old.txt"), "old").unwrap();
        copy_into(&src, &into, true).unwrap();
        assert!(!copied.join("old.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_is_made_again_as_one() {
        let dir = scratch("symlink");
        let src = dir.join("src");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("target.txt"), "t").unwrap();
        std::os::unix::fs::symlink("target.txt", src.join("link.txt")).unwrap();
        let into = dir.join("into");
        std::fs::create_dir(&into).unwrap();
        copy_into(&src, &into, false).unwrap();
        let link = into.join("src/link.txt");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "t");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_is_not_copied_into_itself() {
        let dir = scratch("self");
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("nested")).unwrap();
        std::fs::write(src.join("a.txt"), "a").unwrap();
        let err = copy_into(&src, &src, false).unwrap_err();
        assert!(err.contains("itself"), "{err}");
        assert!(!src.join("src").exists());
        let err = copy_into(&src, &src.join("nested"), false).unwrap_err();
        assert!(err.contains("itself"), "{err}");
        assert!(!src.join("nested/src").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_is_not_copied_over_itself() {
        // Dropped onto the folder it is already in: nothing to do.
        let dir = scratch("same");
        let file = dir.join("a.txt");
        std::fs::write(&file, "a").unwrap();
        let copied = copy_into(&file, &dir, false).unwrap();
        assert_eq!(copied, file);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_is_not_copied_over_its_parent() {
        let dir = scratch("reverse");
        let source = dir.join("foo/foo");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("a.txt"), "source").unwrap();
        std::fs::write(dir.join("foo/old.txt"), "old").unwrap();
        let err = copy_into(&source, &dir, true).unwrap_err();
        assert!(err.contains("itself"), "{err}");
        assert_eq!(
            std::fs::read_to_string(source.join("a.txt")).unwrap(),
            "source"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("foo/old.txt")).unwrap(),
            "old"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_destination_through_a_link_cannot_hide_overlap() {
        let dir = scratch("link-parent");
        let source = dir.join("real");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("a.txt"), "source").unwrap();
        std::os::unix::fs::symlink("real", dir.join("link")).unwrap();
        let into = dir.join("link/missing");
        let err = copy_into(&source, &into, true).unwrap_err();
        assert!(err.contains("itself"), "{err}");
        assert!(!source.join("missing").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_replacement_keeps_the_old_entry() {
        let dir = scratch("failed-replacement");
        let into = dir.join("into");
        std::fs::create_dir(&into).unwrap();
        let old = into.join("missing.txt");
        std::fs::write(&old, "old").unwrap();
        // The source does not exist: staging must fail before the old name
        // is moved aside.
        let err = copy_into(&dir.join("missing.txt"), &into, true).unwrap_err();
        assert!(err.contains("Could not read"), "{err}");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "old");
        assert_eq!(std::fs::read_dir(&into).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_sources_with_one_name_are_rejected_before_copying() {
        let dir = scratch("duplicates");
        let first = dir.join("one/same.txt");
        let second = dir.join("two/same.txt");
        let err = duplicate_names(&[first, second]).unwrap();
        assert!(err.contains("both are named same.txt"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
