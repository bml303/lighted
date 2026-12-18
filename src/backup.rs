//! Backups of unsaved changes, so that a crash or a power cut does not
//! lose them, and writing files so that a crash during a save does not
//! lose the file.
//!
//! A document with unsaved changes is written, a few seconds after it
//! changed, to a file of its own in `lighted/backup/` in the config
//! folder: `PID-ID.backup`, for the process it belongs to and the
//! document. Its first line says what it is (JSON: the file, and the hash
//! of the file's content the changes were made to); the text follows.
//! Another lighted takes a backup over by renaming it to its own number.
//! When the changes are saved or dropped, the backup goes. What is left
//! belongs to a lighted that stopped without quitting: the next one to
//! open the file brings the text back as unsaved changes (see
//! `app::backups`).
//!
//! Quitting (or leaving a folder) with unsaved changes keeps them
//! (hot exit): their backups become `kept-….backup`, which belong to no
//! process, and say which folder they were left in, to come back when
//! that folder is opened again.
//!
//! Every file here is written whole or not at all (`write_atomically`):
//! to a temporary file beside it, flushed to the disk, then renamed over
//! it. Files the user saves are written the same way where that keeps
//! the file what it was (`write_file`).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use serde_json::{Value, json};

/// The folder of backups: `lighted/backup` in the config folder, or the
/// folder `$LIGHTED_BACKUP` names.
pub(crate) fn backup_dir() -> Option<PathBuf> {
    if let Some(dir) = crate::platform::var_os("LIGHTED_BACKUP") {
        return Some(PathBuf::from(dir));
    }
    Some(crate::app::keymap::config_dir()?.join("backup"))
}

/// What a backup says about itself, in its first line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Header {
    /// The document's file, absolute; `None` for a document without one.
    pub path: Option<PathBuf>,
    /// The hash of the file's content as the document last read or wrote
    /// it (see `Editor::disk_hash`): different from the file's now, the
    /// file was changed by something else since.
    pub disk_hash: Option<u64>,
    /// Kept on purpose when lighted quit or left a folder (hot exit), not
    /// left behind by a crash.
    pub kept: bool,
    /// The folder open when it was kept: it comes back with that folder.
    pub folder: Option<PathBuf>,
    /// Kept as a document of the session: one without a file, which is
    /// the window's rather than a folder's, and comes back when lighted
    /// is started without arguments.
    pub session: bool,
}

impl Header {
    fn to_line(&self) -> String {
        let mut line = json!({
            "path": self.path,
            // (As a string: JSON numbers do not hold 64 bits.)
            "disk_hash": self.disk_hash.map(|hash| hash.to_string()),
            "kept": self.kept,
            "folder": self.folder,
            "session": self.session,
        })
        .to_string();
        line.push('\n');
        line
    }

    fn from_line(line: &str) -> Option<Header> {
        let value: Value = serde_json::from_str(line).ok()?;
        Some(Header {
            path: value["path"].as_str().map(PathBuf::from),
            disk_hash: value["disk_hash"].as_str().and_then(|s| s.parse().ok()),
            kept: value["kept"].as_bool().unwrap_or(false),
            folder: value["folder"].as_str().map(PathBuf::from),
            session: value["session"].as_bool().unwrap_or(false),
        })
    }
}

/// A backup found in the folder.
#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub file: PathBuf,
    /// The process it belongs to, by its name; `None` for one kept on
    /// purpose, which belongs to whoever opens it.
    pub owner: Option<u32>,
    pub header: Header,
    pub modified: std::time::SystemTime,
}

impl Found {
    /// The text kept in it.
    pub(crate) fn text(&self) -> std::io::Result<String> {
        let bytes = std::fs::read(&self.file)?;
        let start = bytes
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |at| at + 1);
        String::from_utf8(bytes[start..].to_vec()).map_err(std::io::Error::other)
    }
}

/// The name of the backup of document `id` of process `pid`.
pub(crate) fn file_name(pid: u32, id: u64) -> String {
    format!("{pid}-{id}.backup")
}

/// A name for a backup kept on purpose (see `Header::kept`), of document
/// `id`: of no process, and not to be met again.
pub(crate) fn kept_file_name(id: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("kept-{}-{id}-{now}.backup", std::process::id())
}

/// Before process `pid` writes its first backup in `dir`: the backups
/// there under its number are not its own. They are those of a lighted
/// that ended without removing them (a crash, a power cut) and whose
/// number the system has given out again, to this one. Left as they
/// are, they looked like this lighted's own, so they were not restored,
/// and its backups, numbered from the same start, were written over
/// them. They are renamed to belong to no process: restored like any
/// other lighted's that is gone. Returns how many there were.
pub(crate) fn disown_previous(dir: &Path, pid: u32) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let mine = format!("{pid}-");
    let mut disowned = 0;
    for entry in entries.flatten() {
        let file = entry.path();
        let id = file
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".backup"))
            .and_then(|stem| stem.strip_prefix(&mine))
            .and_then(|id| id.parse::<u64>().ok());
        if let Some(id) = id {
            let left = file.with_file_name(format!("left-{pid}-{id}-{now}.backup"));
            if crate::platform::rename_soon(&file, &left).is_ok() {
                disowned += 1;
            }
        }
    }
    disowned
}

/// Every backup in `dir`, by what its first line says; files that are not
/// backups are passed over.
pub(crate) fn list(dir: &Path) -> Vec<Found> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "backup"))
        .filter_map(|entry| {
            let file = entry.path();
            let name = file.file_stem()?.to_str()?;
            let owner = match name.split_once('-')? {
                ("kept" | "left", _) => None,
                (pid, _) => Some(pid.parse().ok()?),
            };
            let mut line = String::new();
            std::io::BufReader::new(std::fs::File::open(&file).ok()?)
                .read_line(&mut line)
                .ok()?;
            Some(Found {
                owner,
                header: Header::from_line(&line)?,
                modified: entry.metadata().ok()?.modified().ok()?,
                file,
            })
        })
        .collect()
}

/// Whether the lighted that is process `pid` is still running: a process
/// of that number that runs lighted's program. (A number taken over by
/// another program is not lighted.)
pub(crate) fn lighted_running(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    let ours = crate::platform::process_name(std::process::id());
    match (crate::platform::process_name(pid), ours) {
        (Some(theirs), Some(ours)) => theirs == ours,
        // (Not known what we are: running is the safe answer, so that a
        // running lighted's backup is never taken.)
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// The backups left by lighteds that are no longer running, newest
/// first.
pub(crate) fn orphans(dir: &Path) -> Vec<Found> {
    let mut found: Vec<Found> = list(dir)
        .into_iter()
        .filter(|found| found.owner.is_none_or(|pid| !lighted_running(pid)))
        .collect();
    found.sort_by_key(|found| std::cmp::Reverse(found.modified));
    found
}

/// `found` in the order it was written in, oldest first: by the time,
/// and where that is the same (a file system may keep it to the second)
/// by the number its name ends in, which counts up within a lighted.
pub(crate) fn oldest_first(mut found: Vec<Found>) -> Vec<Found> {
    let number = |found: &Found| -> u128 {
        let stem = found.file.file_stem().and_then(|stem| stem.to_str());
        stem.and_then(|stem| stem.rsplit('-').next()?.parse().ok())
            .unwrap_or(0)
    };
    found.sort_by_key(|found| (found.modified, number(found)));
    found
}

/// Write `bytes` to `path` whole or not at all: to a temporary file in
/// the same folder, flushed to the disk, then renamed over `path`.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = temporary_beside(path)?;
    let written = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        crate::platform::rename_soon(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// A name for a temporary file next to `path`: hidden, and naming the
/// process, so that it is told apart and nothing else is overwritten.
fn temporary_beside(path: &Path) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("no file name"))?;
    let mut temporary = std::ffi::OsString::from(".");
    temporary.push(name);
    temporary.push(format!(".lighted-{}.tmp", std::process::id()));
    Ok(path.with_file_name(temporary))
}

/// Save `bytes` as the file `path`. Where it can be done without making
/// the file something else, written whole or not at all (as
/// `write_atomically` does), so that a crash or a power cut in the middle
/// leaves the file as it was: through a symbolic link to the file it
/// names, with the file's permissions, its group, and what else is
/// attached to it (extended attributes, such as the Finder's tags, and
/// access lists). Otherwise written in place, as before: a file with
/// other names (hard links), one owned by someone else, one that may not
/// be written (it is then not, and that is the error), one whose group
/// or attributes cannot be given to a new file, one in a folder where no
/// file can be made, and on Windows a hidden or system file and one that
/// another program keeps open.
///
/// If the new file cannot be written (the disk is full, say), that is the
/// error, and the file stays as it was: writing it in place then would
/// empty it first, for a text there is no room for.
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_file_with(path, bytes, |file, bytes| {
        file.write_all(bytes)?;
        match file.sync_all() {
            // (A file system that cannot flush: the file is written all
            // the same, and replaces the old one whole.)
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
                ) =>
            {
                Ok(())
            }
            flushed => flushed,
        }
    })
}

/// `write_file`, with `write` to put the bytes into the new file.
fn write_file_with(
    path: &Path,
    bytes: &[u8],
    write: impl Fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    // The file itself, not a link to it.
    let target = crate::platform::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let existing = std::fs::metadata(&target).ok();
    if existing.as_ref().is_some_and(|meta| !replaceable(meta)) {
        return std::fs::write(&target, bytes);
    }
    let Ok(temporary) = temporary_beside(&target) else {
        return std::fs::write(&target, bytes);
    };
    let made = (|| {
        let file = std::fs::File::create(&temporary)?;
        if let Some(meta) = &existing {
            file.set_permissions(meta.permissions())?;
            if !carry_over(&target, meta, &file) {
                return Err(std::io::Error::other("not all of the file can be kept"));
            }
        }
        Ok::<_, std::io::Error>(file)
    })();
    let Ok(mut file) = made else {
        // (No file can be made here, or not one like it.)
        let _ = std::fs::remove_file(&temporary);
        return std::fs::write(&target, bytes);
    };
    if let Err(err) = write(&mut file, bytes) {
        drop(file);
        let _ = std::fs::remove_file(&temporary);
        return Err(err);
    }
    drop(file);
    if crate::platform::rename_soon(&temporary, &target).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return std::fs::write(&target, bytes);
    }
    // (The rename itself is on the disk once the folder is.)
    #[cfg(unix)]
    if let Some(dir) = target.parent()
        && let Ok(dir) = std::fs::File::open(if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        })
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Can the file `meta` describes be replaced by a new one without
/// becoming something else? (And may it be written at all: a new file
/// in its place would get around its permissions.)
#[cfg(unix)]
fn replaceable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: no arguments, no failure.
    let me = unsafe { libc::geteuid() };
    meta.is_file() && meta.nlink() == 1 && meta.uid() == me && meta.mode() & 0o200 != 0
}

#[cfg(windows)]
fn replaceable(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // (Read-only, hidden, system: a new file would be none of them.)
    const NOT_PLAIN: u32 = 0x1 | 0x2 | 0x4;
    meta.is_file() && meta.file_attributes() & NOT_PLAIN == 0
}

#[cfg(not(any(unix, windows)))]
fn replaceable(meta: &std::fs::Metadata) -> bool {
    meta.is_file()
}

/// Give the new file `new`, which is to replace the one at `old` (`meta`
/// describes it), what the old one has besides its text and permissions:
/// its group, its extended attributes (the Finder's tags and comments,
/// the mark of a downloaded file), its access list. False if it could not
/// be given all of it: the old file is then written in place.
#[cfg(unix)]
fn carry_over(old: &Path, meta: &std::fs::Metadata, new: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    let group = meta.gid();
    if new.metadata().map(|now| now.gid()).ok() != Some(group) {
        // SAFETY: an open file, and ids as the call takes them (the
        // owner, all bits set, is left as it is).
        let changed = unsafe { libc::fchown(new.as_raw_fd(), u32::MAX, group) };
        if changed != 0 {
            return false;
        }
    }
    carry_attributes(old, new)
}

#[cfg(not(unix))]
fn carry_over(_old: &Path, _meta: &std::fs::Metadata, _new: &std::fs::File) -> bool {
    true
}

/// The extended attributes and the access list of `old`, given to `new`.
#[cfg(target_vendor = "apple")]
fn carry_attributes(old: &Path, new: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(old) = std::fs::File::open(old) else {
        return false;
    };
    // SAFETY: two open files; no state is asked for.
    let copied = unsafe {
        libc::fcopyfile(
            old.as_raw_fd(),
            new.as_raw_fd(),
            std::ptr::null_mut(),
            libc::COPYFILE_XATTR | libc::COPYFILE_ACL,
        )
    };
    copied == 0
}

/// The extended attributes of `old`, given to `new`. (An access list is
/// one of them here.) The system's own (`security.`) it gives a new file
/// itself.
#[cfg(all(
    unix,
    not(target_vendor = "apple"),
    any(target_os = "linux", target_os = "android")
))]
fn carry_attributes(old: &Path, new: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(old.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY (all three calls): a path that ends in NUL, buffers of the
    // sizes given, and the sizes the calls return checked before use.
    let size = unsafe { libc::listxattr(path.as_ptr(), std::ptr::null_mut(), 0) };
    if size <= 0 {
        // (None, or a file system that has none.)
        return true;
    }
    let mut names = vec![0u8; size as usize];
    let size = unsafe { libc::listxattr(path.as_ptr(), names.as_mut_ptr().cast(), names.len()) };
    if size < 0 {
        return false;
    }
    names.truncate(size as usize);
    for name in names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        if name.starts_with(b"security.") {
            continue;
        }
        let Ok(name) = std::ffi::CString::new(name) else {
            return false;
        };
        let size = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if size < 0 {
            return false;
        }
        let mut value = vec![0u8; size as usize];
        let size = unsafe {
            libc::getxattr(
                path.as_ptr(),
                name.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
            )
        };
        if size < 0 {
            return false;
        }
        let set = unsafe {
            libc::fsetxattr(
                new.as_raw_fd(),
                name.as_ptr(),
                value.as_ptr().cast(),
                size as usize,
                0,
            )
        };
        if set != 0 {
            return false;
        }
    }
    true
}

#[cfg(all(
    unix,
    not(target_vendor = "apple"),
    not(any(target_os = "linux", target_os = "android"))
))]
fn carry_attributes(_old: &Path, _new: &std::fs::File) -> bool {
    true
}

/// What the writer thread is asked to do.
enum Job {
    /// Write a backup: the file, then its header and text.
    Write(PathBuf, String, String),
    Remove(PathBuf),
}

/// The thread that writes backups, so that the window does not wait for
/// the disk.
pub(crate) struct Writer {
    jobs: Option<mpsc::Sender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Write `text` as backup `file`, with `header` (its first line), making
/// the folder if need be.
fn write_backup(file: &Path, header: String, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut bytes = header.into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    write_atomically(file, &bytes)
}

/// Write `text` as backup `file`, with `header`, now: for what must be
/// written before lighted goes on (see `Writer::write` for the rest).
pub(crate) fn write_now(file: &Path, header: &Header, text: &str) -> std::io::Result<()> {
    write_backup(file, header.to_line(), text)
}

impl Writer {
    pub(crate) fn start() -> Writer {
        let (jobs, received) = mpsc::channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("backups".into())
            .spawn(move || {
                for job in received {
                    match job {
                        Job::Write(file, header, text) => {
                            if let Err(err) = write_backup(&file, header, &text) {
                                eprintln!(
                                    "lighted: could not write the backup {}: {err}",
                                    file.display()
                                );
                            }
                        }
                        Job::Remove(file) => {
                            let _ = std::fs::remove_file(file);
                        }
                    }
                }
            })
            .ok();
        Writer {
            jobs: Some(jobs),
            thread,
        }
    }

    /// Write `text` as backup `file`, with `header`.
    pub(crate) fn write(&self, file: PathBuf, header: &Header, text: String) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job::Write(file, header.to_line(), text));
        }
    }

    pub(crate) fn remove(&self, file: PathBuf) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job::Remove(file));
        }
    }

    /// Do what was asked, then stop.
    pub(crate) fn finish(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lighted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// (Written in place, it would be an error: the other program lets
    /// nobody write.)
    #[cfg(windows)]
    #[test]
    fn a_file_in_use_for_a_moment_is_saved_whole() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;

        let dir = temp_dir("save-in-use");
        let file = dir.join("a.txt");
        std::fs::write(&file, "old").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&file)
            .unwrap();
        assert!(std::fs::write(&file, "in place").is_err(), "not in use");
        let other = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(held);
        });
        write_file(&file, b"new").unwrap();
        other.join().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        // (And no temporary file is left.)
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_backup_is_written_listed_and_read_back() {
        let dir = temp_dir("backup-list");
        let pid = std::process::id();
        let header = Header {
            path: Some(PathBuf::from("/some/where/a.rs")),
            disk_hash: Some(u64::MAX - 3),
            kept: false,
            folder: None,
            session: false,
        };
        let mut writer = Writer::start();
        writer.write(
            dir.join(file_name(pid, 7)),
            &header,
            "fn a() {}\nä\n".into(),
        );
        let untitled = Header {
            path: None,
            disk_hash: None,
            kept: false,
            folder: None,
            session: false,
        };
        writer.write(dir.join(file_name(pid, 8)), &untitled, String::new());
        std::fs::write(dir.join("other.txt"), "not a backup").unwrap();
        writer.finish();

        let mut found = list(&dir);
        found.sort_by_key(|f| f.file.clone());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].header, header);
        assert_eq!(found[0].owner, Some(pid));
        assert_eq!(found[0].text().unwrap(), "fn a() {}\nä\n");
        assert_eq!(found[1].header, untitled);
        assert_eq!(found[1].text().unwrap(), "");
        // Ours, and we are running: nobody else's to take.
        assert!(orphans(&dir).is_empty());

        // Removed, it is gone.
        let mut writer = Writer::start();
        writer.remove(found[0].file.clone());
        writer.finish();
        assert_eq!(list(&dir).len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn backups_under_this_number_from_before_are_another_lighted_s() {
        let dir = temp_dir("backup-number");
        let me = std::process::id();
        let header = Header {
            path: None,
            disk_hash: None,
            kept: false,
            folder: None,
            session: false,
        };
        // A lighted that crashed had this number, and two documents;
        // another, which runs (it has ours here), has one of its own.
        let text = |text: &str| format!("{}{text}", header.to_line());
        write_atomically(&dir.join(file_name(me, 1)), text("first").as_bytes()).unwrap();
        write_atomically(&dir.join(file_name(me, 2)), text("second").as_bytes()).unwrap();
        std::fs::write(dir.join(format!("{me}-notes.txt")), "not a backup").unwrap();
        // Under our number they are taken for ours: not restored...
        assert!(orphans(&dir).is_empty());

        // ...until, starting, we say they are not: then they are anyone's
        // to restore, and our own first backup does not write over them.
        assert_eq!(disown_previous(&dir, me), 2);
        assert_eq!(disown_previous(&dir, me), 0);
        write_atomically(&dir.join(file_name(me, 1)), text("mine").as_bytes()).unwrap();
        let mut left: Vec<String> = orphans(&dir).iter().map(|f| f.text().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["first", "second"]);
        assert!(dir.join(format!("{me}-notes.txt")).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_stopped_lighteds_backups_are_orphans() {
        let dir = temp_dir("backup-orphans");
        // A process number nothing runs as (above Linux's highest).
        let gone = 4_194_304 + 17;
        let header = Header {
            path: None,
            disk_hash: None,
            kept: false,
            folder: None,
            session: false,
        };
        write_atomically(&dir.join(file_name(gone, 1)), header.to_line().as_bytes()).unwrap();
        assert!(!lighted_running(gone));
        assert!(lighted_running(std::process::id()));
        assert_eq!(orphans(&dir).len(), 1);
        // Taken over (renamed to a running lighted's number), it is not
        // anyone else's to take.
        std::fs::rename(
            dir.join(file_name(gone, 1)),
            dir.join(file_name(std::process::id(), 9)),
        )
        .unwrap();
        assert!(orphans(&dir).is_empty());

        // Kept on purpose, it is no one's: anyone's to take, even while
        // the lighted that kept it runs.
        let kept = Header {
            path: Some(PathBuf::from("/p/a.rs")),
            disk_hash: Some(5),
            kept: true,
            folder: Some(PathBuf::from("/p")),
            session: false,
        };
        write_atomically(&dir.join(kept_file_name(3)), kept.to_line().as_bytes()).unwrap();
        let found = orphans(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].owner, None);
        assert_eq!(found[0].header, kept);
        // (One written before a backup said whether it is the session's
        // is not.)
        let before = r#"{"path":null,"disk_hash":null,"kept":true,"folder":null}"#;
        assert!(!Header::from_line(before).unwrap().session);

        // The session's documents come back in the order they were kept
        // in, also where the file system gives them all the same time:
        // then by the number their names end in.
        let note = Header {
            path: None,
            disk_hash: None,
            kept: true,
            folder: None,
            session: true,
        };
        std::fs::remove_file(&found[0].file).unwrap();
        for id in [2, 10, 9] {
            let file = dir.join(format!("kept-1-{id}-{}.backup", 1000 + id));
            write_backup(&file, note.to_line(), &format!("{id}\n")).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
            let file = std::fs::File::options().write(true).open(&file).unwrap();
            file.set_modified(at).unwrap();
        }
        let found = oldest_first(orphans(&dir));
        assert!(found.iter().all(|found| found.header == note));
        let texts: Vec<String> = found.iter().map(|f| f.text().unwrap()).collect();
        assert_eq!(texts, ["2\n", "9\n", "10\n"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn saving_replaces_the_file_whole_and_keeps_what_it_was() {
        let dir = temp_dir("backup-save");
        let file = dir.join("a.txt");
        std::fs::write(&file, "old").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o750)).unwrap();
        }
        write_file(&file, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o750);
        }
        // No temporary file is left.
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(names.len(), 1);
        // A new file is made.
        write_file(&dir.join("b.txt"), b"b").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "b");

        // When the new text cannot be written (a full disk), the file
        // stays as it was, whole: it was written in place then, which
        // emptied it first. Nothing is left beside it.
        let full = |file: &mut std::fs::File, bytes: &[u8]| {
            file.write_all(&bytes[..2])?;
            Err(std::io::Error::other("no space left on device"))
        };
        let err = write_file_with(&file, b"newer", full).unwrap_err();
        assert_eq!(err.to_string(), "no space left on device");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn saving_keeps_what_is_attached_to_the_file() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = temp_dir("backup-attached");
        let file = dir.join("a.txt");
        std::fs::write(&file, "old").unwrap();

        // Another of my groups, if I have one.
        let mine = std::process::Command::new("id").arg("-G").output().unwrap();
        let mine = String::from_utf8_lossy(&mine.stdout).into_owned();
        let was = std::fs::metadata(&file).unwrap().gid();
        let other = mine
            .split_whitespace()
            .filter_map(|group| group.parse::<u32>().ok())
            .find(|group| *group != was);
        if let Some(other) = other {
            let changed = std::process::Command::new("chgrp")
                .arg(other.to_string())
                .arg(&file)
                .status();
            assert!(changed.is_ok_and(|status| status.success()));
        }
        // An extended attribute, as the Finder's tags are.
        let tagged = if cfg!(target_vendor = "apple") {
            let set = std::process::Command::new("xattr")
                .args(["-w", "com.example.tag", "red"])
                .arg(&file)
                .status();
            set.is_ok_and(|status| status.success())
        } else {
            false
        };

        write_file(&file, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        if let Some(other) = other {
            assert_eq!(std::fs::metadata(&file).unwrap().gid(), other);
        }
        if tagged {
            let tag = std::process::Command::new("xattr")
                .args(["-p", "com.example.tag"])
                .arg(&file)
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&tag.stdout).trim(), "red");
        }

        // A file that may not be written is not: a new one in its place
        // got around that, without a word.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        // (Whoever may write everything is not held back by it.)
        if unsafe { libc::geteuid() } != 0 {
            assert!(write_file(&file, b"newer").is_err());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        }
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn saving_through_a_link_or_to_a_linked_file_keeps_the_links() {
        let dir = temp_dir("backup-links");
        let file = dir.join("real.txt");
        std::fs::write(&file, "old").unwrap();
        // A symbolic link stays a link; the file it names is written.
        let link = dir.join("link.txt");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        write_file(&link, b"through the link").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "through the link");
        // A file with a second name is written in place: both names see it.
        let second = dir.join("second.txt");
        std::fs::hard_link(&file, &second).unwrap();
        write_file(&file, b"both").unwrap();
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "both");
        std::fs::remove_dir_all(&dir).ok();
    }
}
