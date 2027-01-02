//! What differs between the systems lighted runs on: where things are,
//! and what is asked of the system directly. Linux, macOS and Windows;
//! everything else in lighted is the same on all of them.

use std::path::PathBuf;

/// End lighted with `code`, once everything it has to do is done.
///
/// On Linux past the libraries' own clean-up at exit: there is nothing left
/// for it to do, and a graphics driver's can hang. Qualcomm's under WSL
/// waits in its shader compiler's `llvm_shutdown` for a lock nobody will
/// release, and lighted, its window already closed, never ends. What lighted
/// wrote is flushed first; everything else ends with the process anyway.
pub(crate) fn exit(code: i32) -> ! {
    #[cfg(target_os = "linux")]
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        // SAFETY: `_exit` ends the process at once; nothing in it can be
        // left in a state anyone sees.
        unsafe { libc::_exit(code) }
    }
    #[cfg(not(target_os = "linux"))]
    std::process::exit(code)
}

/// The real path of `path`: absolute, with links resolved (what
/// `std::fs::canonicalize` gives). On Windows without its `\\?\` prefix
/// where the path is a plain one with a drive letter or a share, since that
/// prefix is not understood by other programs (git, language servers) and
/// does not compare equal to the same path without it.
#[allow(clippy::disallowed_methods)]
pub(crate) fn canonicalize(path: impl AsRef<std::path::Path>) -> std::io::Result<PathBuf> {
    let real = std::fs::canonicalize(path)?;
    #[cfg(windows)]
    return Ok(without_verbatim_prefix(real));
    #[cfg(not(windows))]
    return Ok(real);
}

/// `\\?\C:\a` as `C:\a`, and `\\?\UNC\server\share` as `\\server\share`.
/// Paths that need the prefix (too long, or with names Windows would
/// otherwise read differently) keep it.
#[cfg_attr(not(windows), allow(dead_code))]
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    let plain = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        let drive = rest.as_bytes();
        if !(drive.len() >= 3 && drive[0].is_ascii_alphabetic() && &drive[1..3] == br":\") {
            return path;
        }
        rest.to_string()
    } else {
        return path;
    };
    // Without the prefix, Windows would cut trailing dots and spaces off
    // names, and the old limit on a path's length would apply again.
    let unchanged = plain
        .split('\\')
        .all(|name| !name.ends_with(['.', ' ']) || name == "." || name == "..");
    if plain.len() < 260 && unchanged {
        PathBuf::from(plain)
    } else {
        path
    }
}

/// Rename `from` to `to`, as `std::fs::rename` does. On Windows, where a
/// file or folder cannot be renamed while a program has it (or something in
/// it) open, with patience: what has it is often a virus scanner, or a git
/// of lighted's own running in the folder, and done in a moment. For what
/// someone asked for and waits for, up to a second.
pub(crate) fn rename(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    rename_within(std::time::Duration::from_secs(1), from, to)
}

/// `rename` with less patience, a fifth of a second: for what happens often
/// (a save, where another program may keep the file open for good), or by
/// itself while someone types.
pub(crate) fn rename_soon(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    rename_within(std::time::Duration::from_millis(200), from, to)
}

#[cfg_attr(not(windows), allow(unused_variables))]
fn rename_within(
    patience: std::time::Duration,
    from: &std::path::Path,
    to: &std::path::Path,
) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::time::{Duration, Instant};
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
        };
        // (Not for long: the window waits along. Access is denied for good
        // too, which cannot be told from a folder in use.)
        let deadline = Instant::now() + patience;
        loop {
            let Err(err) = std::fs::rename(from, to) else {
                return Ok(());
            };
            let in_use = matches!(
                err.raw_os_error().map(|code| code as u32),
                Some(ERROR_ACCESS_DENIED | ERROR_LOCK_VIOLATION | ERROR_SHARING_VIOLATION)
            );
            if !in_use || Instant::now() >= deadline {
                return Err(err);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    #[cfg(not(windows))]
    std::fs::rename(from, to)
}

/// An environment variable's value, unless it is missing or empty.
fn env_dir(name: &str) -> Option<PathBuf> {
    var_os(name)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// An environment variable's value. In a test's sandbox (see `Sandbox`),
/// the folders lighted keeps things in are the sandbox's, and lighted's
/// own variables (`LIGHTED_SETTINGS`, …) are not set: a test's app reads
/// and writes nothing of the user's.
pub(crate) fn var_os(name: &str) -> Option<std::ffi::OsString> {
    #[cfg(any(test, feature = "self-test"))]
    if let Some(dir) = sandbox::dir() {
        let inside = match name {
            "HOME" | "USERPROFILE" => "home",
            "XDG_CONFIG_HOME" | "APPDATA" => "config",
            "XDG_DATA_HOME" => "data",
            "XDG_RUNTIME_DIR" => "run",
            "LOCALAPPDATA" => "local",
            _ if name.starts_with("LIGHTED_") => return None,
            _ => return std::env::var_os(name),
        };
        return Some(dir.join(inside).into_os_string());
    }
    std::env::var_os(name)
}

/// In tests and in the self-test: a folder that stands in for the user's home, config and
/// runtime folders while it is in force (see `var_os`), for one test at a
/// time. Tests that change or depend on those folders take `exclusive`,
/// which waits for the others.
#[cfg(any(test, feature = "self-test"))]
pub(crate) mod sandbox {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, MutexGuard};

    static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// The sandbox in force, if one is.
    pub(crate) fn dir() -> Option<PathBuf> {
        DIR.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Wait until no other test has the environment, and have it.
    /// (A test that failed with it gave it back all the same.)
    pub(crate) fn exclusive() -> MutexGuard<'static, ()> {
        ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The sandbox in `dir`, in force until it is dropped. The caller
    /// holds `exclusive`.
    pub(crate) struct Sandbox(());

    impl Sandbox {
        pub(crate) fn enter(dir: &Path) -> Self {
            for inside in ["home", "config", "data", "run", "local"] {
                let folder = dir.join(inside);
                std::fs::create_dir_all(&folder).expect("make the sandbox");
                // (As `$XDG_RUNTIME_DIR` is: the user's alone.)
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let only_user = std::fs::Permissions::from_mode(0o700);
                    let _ = std::fs::set_permissions(&folder, only_user);
                }
            }
            *DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.to_path_buf());
            Self(())
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            *DIR.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}

/// The folder the MCP sockets go in (`lighted/` below it): one only the
/// user can read. `$XDG_RUNTIME_DIR` where it is set; on a Mac otherwise
/// the user's own temporary folder (`/var/folders/â€¦/T`), which is the
/// same for the app started from the Dock and the bridge started from a
/// terminal; on Windows `%LOCALAPPDATA%`, which only the user can open.
/// `None` when there is no such folder for certain.
pub(crate) fn runtime_dir() -> Option<PathBuf> {
    let xdg = env_dir("XDG_RUNTIME_DIR");
    #[cfg(target_os = "macos")]
    return xdg.or_else(darwin_user_temp_dir);
    #[cfg(windows)]
    return xdg.or_else(|| env_dir("LOCALAPPDATA"));
    #[cfg(not(any(target_os = "macos", windows)))]
    return xdg;
}

/// The folder lighted's own config folder (`lighted/`) goes in:
/// `$XDG_CONFIG_HOME`, else `~/.config` (on a Mac too: the folder is meant
/// to be edited by hand); on Windows `%APPDATA%`, where Windows programs
/// keep their settings.
pub(crate) fn config_home() -> Option<PathBuf> {
    let xdg = env_dir("XDG_CONFIG_HOME");
    #[cfg(windows)]
    return xdg.or_else(|| env_dir("APPDATA"));
    #[cfg(not(windows))]
    return xdg.or_else(|| env_dir("HOME").map(|home| home.join(".config")));
}

/// The system's answer for the user's temporary folder (what `$TMPDIR`
/// is set to, but without depending on the environment we were given).
#[cfg(target_os = "macos")]
fn darwin_user_temp_dir() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buffer = vec![0u8; 1024];
    // SAFETY: the buffer is as long as said; confstr writes a terminated
    // string into it, or returns 0.
    let needed = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    if needed == 0 || needed > buffer.len() {
        return std::env::var_os("TMPDIR")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);
    }
    buffer.truncate(needed - 1);
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buffer)))
}

/// Zed's data folders, where its extensions (themes, highlight queries)
/// are looked for: `$XDG_DATA_HOME/zed` or `~/.local/share/zed` on Linux,
/// `~/Library/Application Support/Zed` on a Mac, `%LOCALAPPDATA%\Zed` on
/// Windows.
pub(crate) fn zed_data_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        return env_dir("LOCALAPPDATA")
            .map(|local| local.join("Zed"))
            .into_iter()
            .collect();
    }
    let home = var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home
            .map(|home| home.join("Library/Application Support/Zed"))
            .into_iter()
            .collect();
    }
    let data = var_os("XDG_DATA_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| home.join(".local/share")));
    data.map(|data| data.join("zed")).into_iter().collect()
}

/// The login shell of the user's account, as the system has it.
#[cfg(target_os = "linux")]
pub(crate) fn login_shell() -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    // Our own process directory belongs to the user we run as.
    let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).ok()?;
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    shell_in_passwd(&passwd, uid)
}

/// The login shell of the user's account, as the system has it (a Mac
/// keeps its users in Directory Services, not in `/etc/passwd`).
#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn login_shell() -> Option<String> {
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    let mut buffer = vec![0 as libc::c_char; 4096];
    // SAFETY: every pointer is to memory of ours, of the length given;
    // `entry`'s strings point into `buffer`, which outlives their use.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() || entry.pw_shell.is_null() {
        return None;
    }
    // SAFETY: (as above) a terminated string inside `buffer`.
    let shell = unsafe { std::ffi::CStr::from_ptr(entry.pw_shell) };
    let shell = shell.to_string_lossy().trim().to_string();
    (!shell.is_empty()).then_some(shell)
}

/// The user's shell on Windows, which has no login shell: PowerShell 7
/// (`pwsh.exe`) where it is installed, else the Windows PowerShell every
/// Windows has.
#[cfg(windows)]
pub(crate) fn login_shell() -> Option<String> {
    let pwsh = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("pwsh.exe").is_file()));
    Some(if pwsh { "pwsh.exe" } else { "powershell.exe" }.to_string())
}

/// The shell field of the `/etc/passwd` line (the text `passwd`) for the
/// user with id `uid`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn shell_in_passwd(passwd: &str, uid: u32) -> Option<String> {
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        let matches = fields.get(2)?.parse() == Ok(uid);
        let shell = fields.get(6)?.trim();
        (matches && !shell.is_empty()).then(|| shell.to_string())
    })
}

/// The name of the program process `pid` runs (its command, without the
/// folder), as `ps` would show it.
#[cfg(target_os = "linux")]
pub(crate) fn process_name(pid: u32) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The folder process `pid` works in, if the system says.
#[cfg(target_os = "linux")]
pub(crate) fn process_dir(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// The folder process `pid` works in, if the system says (libproc).
#[cfg(target_os = "macos")]
pub(crate) fn process_dir(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: the buffer is a `proc_vnodepathinfo`, as long as said; it
    // was zeroed, and is read only if the call filled it whole.
    let info = unsafe {
        let filled = libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        );
        if filled != size {
            return None;
        }
        info.assume_init()
    };
    // (The path is a C string in an array of arrays: see libc.)
    let bytes: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .iter()
        .flatten()
        .map(|&c| c as u8)
        .take_while(|&b| b != 0)
        .collect();
    (!bytes.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&bytes)))
}

/// Windows does not tell another process's folder without reading its
/// memory: unknown.
#[cfg(windows)]
pub(crate) fn process_dir(_pid: u32) -> Option<PathBuf> {
    None
}

/// The name of the program process `pid` runs (its command, without the
/// folder), as `ps` would show it. A Mac has no `/proc`: libproc tells.
#[cfg(target_os = "macos")]
pub(crate) fn process_name(pid: u32) -> Option<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is as long as said; proc_name returns how much
    // of it it filled.
    let length = unsafe {
        libc::proc_name(
            pid as libc::c_int,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    };
    let length = usize::try_from(length).ok().filter(|&n| n > 0)?;
    let name = String::from_utf8_lossy(&buffer[..length.min(buffer.len())]);
    let name = name.trim_end_matches('\0').trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The name of the program process `pid` runs (its file name, without the
/// folder and without `.exe`), as the Task Manager shows it.
#[cfg(windows)]
pub(crate) fn process_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    // SAFETY: a handle we close again; the buffer is as long as said, and
    // the call says how much of it it filled.
    let path = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            buffer.as_mut_ptr(),
            &mut length,
        );
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        String::from_utf16_lossy(&buffer[..length as usize])
    };
    program_name(&path)
}

/// The name of a program from the path of its file: `pwsh` for
/// `C:\Program Files\PowerShell\7\pwsh.exe`.
#[cfg_attr(not(windows), allow(dead_code))]
fn program_name(path: &str) -> Option<String> {
    let file = path.rsplit(['\\', '/']).next()?;
    let name = match file.len().checked_sub(4) {
        Some(at) if file[at..].eq_ignore_ascii_case(".exe") => &file[..at],
        _ => file,
    };
    (!name.is_empty()).then(|| name.to_string())
}

/// Wait until process `pid` has exited (at once if it cannot be asked).
#[cfg(windows)]
pub(crate) fn wait_for_exit(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: a handle of our own, closed again.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return;
        }
        WaitForSingleObject(process, INFINITE);
        CloseHandle(process);
    }
}

/// The program the shell `shell` (a process id) runs, if it runs one: the
/// child process of the shell started last. Windows has no foreground
/// process group to ask, so this stands in for it.
#[cfg(windows)]
pub(crate) fn shell_child(shell: u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: a snapshot handle we close again; `entry` is ours, with its
    // size set as the calls require.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut child = None;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            // (The list is in the order the processes were started.)
            if entry.th32ParentProcessID == shell && entry.th32ProcessID != shell {
                child = Some(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        child
    }
}

/// The largest file read whole, in bytes.
pub(crate) const MAX_FILE: u64 = 1 << 30;

/// The bytes of the file at `path`, which the user or an agent named: if
/// it is a file, and not larger than `MAX_FILE`.
///
/// Read without looking, a named pipe waits for someone to write to it,
/// for good (a click on one in the file tree was the window's last), a
/// device such as `/dev/zero` never ends, and a disk image of many
/// gigabytes is all taken into memory. A file that is not there is the
/// error it was (`NotFound`: a new file).
pub(crate) fn read_file(path: impl AsRef<std::path::Path>) -> std::io::Result<Vec<u8>> {
    let about = std::fs::metadata(&path)?;
    if let Some(why) = not_to_read(about.is_dir(), about.is_file(), about.len()) {
        return Err(std::io::Error::other(why));
    }
    std::fs::read(path)
}

/// `read_file`, for a file that is to be UTF-8 text.
pub(crate) fn read_text(path: impl AsRef<std::path::Path>) -> std::io::Result<String> {
    String::from_utf8(read_file(path)?)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "it is not UTF-8 text"))
}

/// Why something that is a folder, a file or neither, `len` bytes long,
/// is not read whole, if it is not.
fn not_to_read(is_dir: bool, is_file: bool, len: u64) -> Option<&'static str> {
    if is_dir {
        Some("it is a folder")
    } else if !is_file {
        Some("it is not a file (a pipe, a device or a socket)")
    } else if len > MAX_FILE {
        Some("it is larger than 1 GB")
    } else {
        None
    }
}

/// Take the PATH the user's login shell sets up, when we were not started
/// from a shell ourselves. An app a Mac starts from the Dock or Finder gets
/// only the system's PATH, without `~/.cargo/bin` or `/opt/homebrew/bin`,
/// and the language servers there would not be found.
///
/// Must be called before any other thread is started that reads the
/// environment: it changes it. (Its own threads only read the shell's
/// output and wait for the shell to end.)
pub(crate) fn adopt_login_path() {
    #[cfg(target_os = "macos")]
    {
        // A terminal sets TERM, and its shell has set up the PATH already.
        if std::env::var_os("TERM").is_some() {
            return;
        }
        let Some(path) = login_shell_path() else {
            return;
        };
        // SAFETY: (the caller's promise) there is no other thread yet that
        // could read the environment at the same time.
        unsafe { std::env::set_var("PATH", path) };
    }
}

/// The PATH an interactive login shell of the user's ends up with. `None`
/// when it cannot be had within three seconds.
#[cfg(target_os = "macos")]
fn login_shell_path() -> Option<String> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const MARK: &str = "_LIGHTED_PATH_";
    let shell = login_shell()
        .or_else(|| std::env::var("SHELL").ok())
        .filter(|shell| !shell.is_empty())?;
    // The marks set the PATH apart from what the shell's startup files
    // print. (fish joins a quoted "$PATH" with colons too.)
    let script = format!("printf '{MARK}%s{MARK}' \"$PATH\"");
    let mut child = Command::new(&shell)
        .args(["-l", "-i", "-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let path = child
        .stdout
        .take()
        .and_then(|output| marked_within(output, MARK, Duration::from_secs(3)));
    // The shell is left to end as it would (its history, its exit
    // hooks) if it has said its PATH, for a few seconds; one that has
    // not is stopped. Not waited for here.
    let had = path.is_some();
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while had && Instant::now() < deadline && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    });
    path
}

/// What `output` says between two `mark`s, as soon as it has said it, or
/// `None` if it has not within `limit`.
///
/// Read on a thread, and not to the end. The end comes when everything
/// that holds the other side has let go of it: a startup file that
/// leaves a program running in the background (an agent, a `&` job)
/// kept it open, and reading to the end then never returned, at every
/// start of the app, before its window was made. Nor is the shell's exit
/// waited for first: one that writes more than a pipe holds does not
/// exit before it is read.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn marked_within(
    mut output: impl std::io::Read + Send + 'static,
    mark: &'static str,
    limit: std::time::Duration,
) -> Option<String> {
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut read = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            match output.read(&mut buffer) {
                Ok(n) if n > 0 => read.extend_from_slice(&buffer[..n]),
                _ => break, // the end, with no PATH between marks
            }
            if let Some(path) = path_between_marks(&String::from_utf8_lossy(&read), mark) {
                let _ = tell.send(path);
                break;
            }
        }
    });
    told.recv_timeout(limit).ok()
}

/// The text between the last two `mark`s in `output`, if it is not empty.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn path_between_marks(output: &str, mark: &str) -> Option<String> {
    let end = output.rfind(mark)?;
    let start = output[..end].rfind(mark)? + mark.len();
    let path = output[start..end].trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// On Windows, where lighted is a windowed program (no console of its
/// own): when it was started from a terminal, write to that terminal â€”
/// `lighted --version`, `--help`, and what goes wrong. Output that goes
/// elsewhere already (a pipe, as `lighted --mcp` has) is left as it is.
/// Elsewhere this does nothing.
pub(crate) fn attach_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        };
        let missing = |which| {
            // SAFETY: `GetStdHandle` only reads the process's handles.
            let handle = unsafe { GetStdHandle(which) };
            handle.is_null() || handle as isize == -1
        };
        if missing(STD_OUTPUT_HANDLE) && missing(STD_ERROR_HANDLE) {
            // SAFETY: attaching fails harmlessly when there is no console.
            unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        }
    }
}

/// Let the process `pid` bring its window to the front. Windows gives the
/// foreground only to a program the one in front allows (else its button
/// in the taskbar only flashes); elsewhere this does nothing.
pub(crate) fn allow_foreground(pid: u64) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
        if let Ok(pid) = u32::try_from(pid) {
            // SAFETY: it only grants a permission; failing harmlessly.
            unsafe { AllowSetForegroundWindow(pid) };
        }
    }
    #[cfg(not(windows))]
    let _ = pid;
}

/// A command that runs `program` in the background, as lighted runs git
/// and the language servers.
///
/// On Windows, `program` is looked up on the PATH as the command line
/// would, with the extensions in `PATHEXT`: npm installs servers as
/// `.cmd` scripts (`typescript-language-server.cmd`), which `Command`
/// does not find by their bare name. And it gets no console window of its
/// own, which a program started from a windowed one otherwise does.
pub(crate) fn command(program: &str) -> std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let extensions = std::env::var("PATHEXT").unwrap_or_default();
        let found = find_on_path(program, &path, &extensions, |file| file.is_file());
        let mut command = std::process::Command::new(found.as_deref().unwrap_or(program.as_ref()));
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    std::process::Command::new(program)
}

/// Open the web address `url` with the program the user has for such: the
/// browser. Not waited for. (`xdg-open`, the Mac's `open` and Windows'
/// shell open whatever they are given, a program too: only what is known
/// to be a web address is to come here.)
#[cfg(not(windows))]
pub(crate) fn open_url(url: &str) -> std::io::Result<()> {
    use std::process::Stdio;
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| std::io::Error::new(err.kind(), format!("{program}: {err}")))?;
    // (It hands the address on and ends; waited for so that it is not
    // left behind as a process that has ended.)
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Open the web address `url` with the program the user has for such: the
/// browser. (See the other `open_url`.)
#[cfg(windows)]
pub(crate) fn open_url(url: &str) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |text: &str| -> Vec<u16> {
        let text = std::ffi::OsStr::new(text).encode_wide();
        text.chain(std::iter::once(0)).collect()
    };
    let (verb, file) = (wide("open"), wide(url));
    // SAFETY: both strings end in a zero and live through the call; the
    // other pointers may be null.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // (More than 32 is success; less says why not.)
    let code = result as usize;
    if code > 32 {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "Windows could not open it ({code})"
        )))
    }
}

/// The file `program` is, links followed: a path as it is, a name looked
/// up on the PATH (as `command` does).
pub(crate) fn locate(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = if program.contains(std::path::is_separator) {
        PathBuf::from(program)
    } else if cfg!(windows) {
        let extensions = std::env::var("PATHEXT").unwrap_or_default();
        find_on_path(program, &path, &extensions, |file| file.is_file())?
    } else {
        std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|file| file.is_file())?
    };
    canonicalize(found).ok()
}

/// Where Windows' command line would find `program`: in the folders of
/// `path` (a PATH), as it is or with one of the `extensions` (a PATHEXT,
/// such as `.COM;.EXE;.BAT;.CMD`), the first that `exists`. A name with a
/// folder in it, or with an extension of `extensions`, is not looked up
/// with another extension; nor is it looked up at all with a folder in it.
#[cfg_attr(not(windows), allow(dead_code))]
fn find_on_path(
    program: &str,
    path: &std::ffi::OsStr,
    extensions: &str,
    exists: impl Fn(&std::path::Path) -> bool,
) -> Option<PathBuf> {
    if program.contains(['/', '\\']) {
        return None;
    }
    let extensions: Vec<&str> = if extensions.trim().is_empty() {
        vec![".COM", ".EXE", ".BAT", ".CMD"]
    } else {
        extensions.split(';').filter(|e| !e.is_empty()).collect()
    };
    let has_extension = extensions.iter().any(|ext| {
        program.len() > ext.len() && program[program.len() - ext.len()..].eq_ignore_ascii_case(ext)
    });
    let names: Vec<String> = if has_extension {
        vec![program.to_string()]
    } else {
        extensions
            .iter()
            .map(|ext| format!("{program}{}", ext.to_ascii_lowercase()))
            .collect()
    };
    std::env::split_paths(path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|file| exists(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_folder_in_use_for_a_moment_is_renamed() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!("lighted-in-use-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, to) = (dir.join("new"), dir.join("old"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("b.txt"), "b").unwrap();
        // (Shared with nobody, as a scanner may have it.)
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(from.join("b.txt"))
            .unwrap();
        assert!(std::fs::rename(&from, &to).is_err(), "it is not in use");
        let other = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        rename(&from, &to).unwrap();
        other.join().unwrap();
        assert!(to.join("b.txt").is_file() && !from.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Makes Windows' icon, `assets/windows/lighted.ico`, from lighted's
    /// SVG icon: run it when the SVG changes (the icon is kept in the
    /// repository, so a build does not need this):
    ///
    ///   cargo test -- --ignored make_the_windows_icon
    ///
    /// The sizes are those Explorer, the taskbar and the Start menu ask
    /// for, at 100% to 200% scaling.
    #[test]
    #[ignore]
    fn make_the_windows_icon() {
        use image::codecs::ico::{IcoEncoder, IcoFrame};
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let svg = std::fs::read(root.join("assets/desktop/io.github.bml303.lighted.svg")).unwrap();
        let tree = resvg::usvg::Tree::from_data(
            &svg,
            &resvg::usvg::Options::default(),
            &Default::default(),
        )
        .unwrap();
        let frames: Vec<IcoFrame> = [16, 20, 24, 32, 40, 48, 64, 96, 256]
            .into_iter()
            .map(|size: u32| {
                let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
                let scale = size as f32 / tree.size().width();
                resvg::render(
                    &tree,
                    resvg::tiny_skia::Transform::from_scale(scale, scale),
                    &mut pixmap.as_mut(),
                );
                // (tiny-skia's pixels are premultiplied; an icon's are not.)
                let rgba: Vec<u8> = pixmap
                    .pixels()
                    .iter()
                    .flat_map(|p| {
                        let c = p.demultiply();
                        [c.red(), c.green(), c.blue(), c.alpha()]
                    })
                    .collect();
                let mut png = Vec::new();
                image::RgbaImage::from_raw(size, size, rgba)
                    .unwrap()
                    .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                    .unwrap();
                IcoFrame::with_encoded(png, size, size, image::ExtendedColorType::Rgba8).unwrap()
            })
            .collect();
        let out = root.join("assets/windows");
        std::fs::create_dir_all(&out).unwrap();
        let file = std::fs::File::create(out.join("lighted.ico")).unwrap();
        IcoEncoder::new(file).encode_images(&frames).unwrap();
    }

    /// A server npm installed (a `.cmd` script) starts, once found.
    #[cfg(windows)]
    #[test]
    fn a_cmd_script_on_the_path_runs() {
        let dir = std::env::temp_dir().join(format!("lighted-cmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("lighted-test-server.cmd"),
            "@echo off\r\necho %1\r\n",
        )
        .unwrap();
        let path = std::env::join_paths([dir.clone()]).unwrap();
        let found = find_on_path("lighted-test-server", &path, "", |f| f.is_file()).unwrap();
        let out = std::process::Command::new(found)
            .arg("--stdio")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "--stdio");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn programs_are_found_as_the_windows_command_line_finds_them() {
        let path = std::env::join_paths(["/a", "/b"]).unwrap();
        let there = |files: &'static [&'static str]| {
            move |file: &std::path::Path| files.iter().any(|f| file == std::path::Path::new(f))
        };
        let exts = ".COM;.EXE;.BAT;.CMD";
        // An npm script, in the second folder.
        let found = find_on_path("tsserver", &path, exts, there(&["/b/tsserver.cmd"]));
        assert_eq!(found, Some(PathBuf::from("/b/tsserver.cmd")));
        // .exe before .cmd, in the same folder; the first folder first.
        let both = there(&["/a/x.cmd", "/a/x.exe", "/b/x.exe"]);
        assert_eq!(
            find_on_path("x", &path, exts, both),
            Some(PathBuf::from("/a/x.exe"))
        );
        // Named with its extension: as it is.
        let found = find_on_path("x.CMD", &path, exts, there(&["/b/x.CMD"]));
        assert_eq!(found, Some(PathBuf::from("/b/x.CMD")));
        // A path is not looked up; nothing found is `None`.
        assert_eq!(
            find_on_path("/a/x", &path, exts, there(&["/a/x.exe"])),
            None
        );
        assert_eq!(find_on_path("y", &path, exts, there(&[])), None);
        // No PATHEXT: the usual ones.
        let found = find_on_path("z", &path, "", there(&["/a/z.bat"]));
        assert_eq!(found, Some(PathBuf::from("/a/z.bat")));
    }

    #[test]
    fn finds_the_users_shell_in_passwd() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\n\
                      me:x:1000:1000:Me:/home/me:/usr/bin/fish\n\
                      nologin:x:1001:1001::/:\n";
        assert_eq!(
            shell_in_passwd(passwd, 1000).as_deref(),
            Some("/usr/bin/fish")
        );
        assert_eq!(shell_in_passwd(passwd, 0).as_deref(), Some("/bin/bash"));
        assert_eq!(shell_in_passwd(passwd, 1001), None);
        assert_eq!(shell_in_passwd(passwd, 4242), None);
    }

    #[test]
    fn the_path_is_found_between_the_marks() {
        let output = "Welcome!\n_M_/a:/b_M_";
        assert_eq!(path_between_marks(output, "_M_").as_deref(), Some("/a:/b"));
        assert_eq!(path_between_marks("no marks", "_M_"), None);
        assert_eq!(path_between_marks("_M__M_", "_M_"), None);
    }

    #[test]
    fn only_a_file_of_a_size_is_read_whole() {
        assert_eq!(not_to_read(false, true, 0), None);
        assert_eq!(not_to_read(false, true, MAX_FILE), None);
        assert!(not_to_read(false, true, MAX_FILE + 1).is_some());
        assert!(not_to_read(true, false, 64).is_some());
        // A pipe, a device, a socket.
        assert!(not_to_read(false, false, 0).is_some());

        let dir = std::env::temp_dir().join(format!("lighted-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "text").unwrap();
        assert_eq!(read_file(dir.join("a.txt")).unwrap(), b"text");
        assert_eq!(read_text(dir.join("a.txt")).unwrap(), "text");
        assert!(read_file(&dir).is_err());
        // A file that is not there is a new one: the error says so.
        let missing = read_file(dir.join("new.txt")).unwrap_err();
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        std::fs::write(dir.join("b.bin"), [0xff, 0xfe]).unwrap();
        assert!(read_text(dir.join("b.bin")).is_err());

        // A named pipe nobody writes to: reading it never returned.
        #[cfg(unix)]
        {
            let pipe = dir.join("pipe");
            let made = std::process::Command::new("mkfifo").arg(&pipe).status();
            if made.is_ok_and(|status| status.success()) {
                assert!(read_file(&pipe).is_err());
                assert!(read_text(&pipe).is_err());
            }
            // A device that never ends.
            assert!(read_file("/dev/zero").is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_shell_s_path_is_had_without_its_output_ending() {
        use std::time::{Duration, Instant};
        // Output that comes in pieces and then does not end: something
        // the startup files left running holds it open.
        struct Held(std::sync::mpsc::Receiver<&'static str>);
        impl std::io::Read for Held {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                let Ok(piece) = self.0.recv() else {
                    return Ok(0);
                };
                buffer[..piece.len()].copy_from_slice(piece.as_bytes());
                Ok(piece.len())
            }
        }
        let (say, said) = std::sync::mpsc::channel();
        for piece in ["Welcome!\n_M", "_/a:", "/b_M", "_"] {
            say.send(piece).unwrap();
        }
        let started = Instant::now();
        let path = marked_within(Held(said), "_M_", Duration::from_secs(30));
        assert_eq!(path.as_deref(), Some("/a:/b"));
        assert!(started.elapsed() < Duration::from_secs(10));

        // One that never says it is not waited for beyond the limit.
        let (_quiet, said) = std::sync::mpsc::channel();
        let started = Instant::now();
        assert_eq!(
            marked_within(Held(said), "_M_", Duration::from_millis(100)),
            None
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// The same with a real shell whose startup leaves a program running
    /// that holds the output: reading it to its end took as long as that
    /// program ran.
    #[cfg(unix)]
    #[test]
    fn a_program_left_running_does_not_hold_the_path_back() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        let mut shell = Command::new("/bin/sh")
            .args(["-c", "sleep 20 & printf '_M_%s_M_' /a:/b"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        let path = marked_within(shell.stdout.take().unwrap(), "_M_", Duration::from_secs(15));
        assert_eq!(path.as_deref(), Some("/a:/b"));
        assert!(started.elapsed() < Duration::from_secs(10));
        let _ = shell.wait();
    }

    #[test]
    fn verbatim_prefixes_are_dropped_where_they_are_not_needed() {
        let plain = |path: &str| without_verbatim_prefix(PathBuf::from(path));
        assert_eq!(
            plain(r"\\?\C:\Users\me\a.rs"),
            PathBuf::from(r"C:\Users\me\a.rs")
        );
        assert_eq!(
            plain(r"\\?\UNC\host\share\a"),
            PathBuf::from(r"\\host\share\a")
        );
        assert_eq!(plain(r"C:\a"), PathBuf::from(r"C:\a"));
        // A name with a trailing dot, or a device path, needs the prefix.
        assert_eq!(plain(r"\\?\C:\a.\b"), PathBuf::from(r"\\?\C:\a.\b"));
        let device = r"\\?\GLOBALROOT\Device\HarddiskVolume1";
        assert_eq!(plain(device), PathBuf::from(device));
        let long = format!(r"\\?\C:\{}", "x".repeat(300));
        assert_eq!(plain(&long), PathBuf::from(&long));
    }

    #[test]
    fn a_programs_name_is_its_file_without_exe() {
        let pwsh = r"C:\Program Files\PowerShell\7\pwsh.exe";
        assert_eq!(program_name(pwsh).as_deref(), Some("pwsh"));
        assert_eq!(program_name(r"C:\bin\Cargo.EXE").as_deref(), Some("Cargo"));
        assert_eq!(program_name("/usr/bin/fish").as_deref(), Some("fish"));
        assert_eq!(program_name(r"C:\bin\"), None);
    }

    #[test]
    fn this_users_shell_and_process_are_found() {
        let shell = login_shell().expect("a shell");
        if cfg!(windows) {
            assert!(shell.ends_with(".exe"));
        } else {
            assert!(shell.starts_with('/'));
        }
        let name = process_name(std::process::id()).expect("our own name");
        assert!(!name.is_empty());
    }
}
