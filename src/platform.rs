//! What differs between the systems lighted runs on: where things are,
//! and what is asked of the system directly. Linux and macOS for now;
//! everything else in lighted is the same on both.

use std::path::PathBuf;

/// The folder the MCP sockets go in (`lighted/` below it): one only the
/// user can read. `$XDG_RUNTIME_DIR` where it is set; on a Mac otherwise
/// the user's own temporary folder (`/var/folders/…/T`), which is the
/// same for the app started from the Dock and the bridge started from a
/// terminal. `None` when there is no such folder for certain.
pub(crate) fn runtime_dir() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from);
    #[cfg(target_os = "macos")]
    return xdg.or_else(darwin_user_temp_dir);
    #[cfg(not(target_os = "macos"))]
    return xdg;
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
/// `~/Library/Application Support/Zed` on a Mac.
pub(crate) fn zed_data_dirs() -> Vec<PathBuf> {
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
#[cfg(not(target_os = "linux"))]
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
    fn this_users_shell_and_process_are_found() {
        assert!(login_shell().is_some_and(|shell| shell.starts_with('/')));
        let name = process_name(std::process::id()).expect("our own name");
        assert!(!name.is_empty());
    }
}
