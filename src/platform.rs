//! What differs between the systems lighted runs on: where things are,
//! and what is asked of the system directly. Linux, macOS and Windows;
//! everything else in lighted is the same on all of them.

use std::path::PathBuf;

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

/// An environment variable's value, unless it is missing or empty.
fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// The folder the MCP sockets go in (`lighted/` below it): one only the
/// user can read. `$XDG_RUNTIME_DIR` where it is set; on a Mac otherwise
/// the user's own temporary folder (`/var/folders/…/T`), which is the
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
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home
            .map(|home| home.join("Library/Application Support/Zed"))
            .into_iter()
            .collect();
    }
    let data = std::env::var_os("XDG_DATA_HOME")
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

/// Take the PATH the user's login shell sets up, when we were not started
/// from a shell ourselves. An app a Mac starts from the Dock or Finder gets
/// only the system's PATH, without `~/.cargo/bin` or `/opt/homebrew/bin`,
/// and the language servers there would not be found.
///
/// Must be called before any other thread is started: it changes the
/// environment.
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
/// when it cannot be had within a few seconds.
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
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut output = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut output).ok()?;
    path_between_marks(&output, MARK)
}

/// The text between the last two `mark`s in `output`, if it is not empty.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn path_between_marks(output: &str, mark: &str) -> Option<String> {
    let end = output.rfind(mark)?;
    let start = output[..end].rfind(mark)? + mark.len();
    let path = output[start..end].trim();
    (!path.is_empty()).then(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
