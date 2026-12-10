//! Which process a pid names, and ending a job's wrapper by it
//! (`chat_jobs::Store::stop_chat`, `docs/jobs.md`, Stopping a chat's jobs).
//!
//! A pid alone is not a process: once a process exits, the system may hand
//! its pid to another. So the host keeps a **mark** beside the pid, the
//! process's start time as the system keeps it, and acts on a pid only while
//! the process there carries the same mark.
//!
//! **Only an `octiq-job` wrapper is ever marked.** The pid a job names comes
//! from the agent's side (the hook's `wrapperPid`, or a line in a spool
//! folder a sandboxed agent writes), so a mark is given only to a process
//! that runs this server's own binary or a binary named `octiq-job`. A pid
//! that names anything else, the person's editor say, is never marked, and
//! nothing the host does to end a job can reach it.

use std::time::Duration;

/// How long a wrapper asked to end is given before it is ended hard. It
/// hands the request on to its command and waits for it; a command that
/// ignores it is what the hard end is for.
pub(crate) const GRACE: Duration = Duration::from_secs(10);

/// The mark of the process `pid` names now, if it is an `octiq-job`
/// wrapper. `None` for a pid that names no process, another user's, one
/// that cannot be asked about, or one running any other program.
pub(crate) fn wrapper_mark(pid: u32) -> Option<u64> {
    if pid == 0 || !is_wrapper_binary(&image_path(pid)?) {
        return None;
    }
    start_mark(pid)
}

/// Whether `pid` still names the process `mark` was taken from.
pub(crate) fn same(pid: u32, mark: u64) -> bool {
    start_mark(pid) == Some(mark)
}

/// Ask the wrapper to end: SIGTERM, which it hands on to its command. On
/// Windows, where the wrapper hands on no signal, the wrapper and every
/// process under it are ended at once. Nothing is sent unless `pid` still
/// carries `mark`. Says whether the request was sent.
pub(crate) fn ask_to_end(pid: u32, mark: u64) -> bool {
    if !same(pid, mark) {
        return false;
    }
    #[cfg(unix)]
    {
        signal(pid, libc::SIGTERM, false)
    }
    #[cfg(windows)]
    {
        end_tree(pid)
    }
}

/// End the wrapper hard, after `GRACE`. A wrapper started with `--detach`
/// leads a session of its own, and its command is in its process group, so
/// the whole group is killed; any other wrapper is killed alone. Nothing is
/// sent unless `pid` still carries `mark`.
pub(crate) fn end_hard(pid: u32, mark: u64) -> bool {
    if !same(pid, mark) {
        return false;
    }
    #[cfg(unix)]
    {
        signal(pid, libc::SIGKILL, true)
    }
    #[cfg(windows)]
    {
        end_tree(pid)
    }
}

#[cfg(unix)]
fn signal(pid: u32, signal: libc::c_int, group: bool) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 1 {
        return false;
    }
    // SAFETY: getpgid, killpg and kill take plain integers and touch no
    // memory of ours. `pid` is above 1, so neither names every process.
    unsafe {
        if group && libc::getpgid(pid) == pid {
            return libc::killpg(pid, signal) == 0;
        }
        libc::kill(pid, signal) == 0
    }
}

/// `taskkill /T /F`: the process and everything it started. A native
/// process handle ends only the one process, and the command would be left.
#[cfg(windows)]
fn end_tree(pid: u32) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let taskkill = std::env::var_os("SystemRoot")
        .map(|root| {
            std::path::PathBuf::from(root)
                .join("System32")
                .join("taskkill.exe")
        })
        .unwrap_or_else(|| "taskkill".into());
    std::process::Command::new(taskkill)
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|status| status.success())
}

/// Whether a program is a wrapper: this server's own binary (the launcher
/// runs `<server> job`), or the standalone `octiq-job` binary.
fn is_wrapper_binary(path: &std::path::Path) -> bool {
    let named_octiq_job = path
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("octiq-job"));
    if named_octiq_job {
        return true;
    }
    let Ok(own) = std::env::current_exe() else {
        return false;
    };
    // `paths::canonicalize` answers `C:\...`, as `QueryFullProcessImageNameW`
    // does on Windows, never the std call's `\\?\C:\...`.
    let canonical =
        |p: &std::path::Path| crate::paths::canonicalize(p).unwrap_or_else(|_| p.into());
    canonical(path) == canonical(&own)
}

#[cfg(target_os = "macos")]
fn start_mark(pid: u32) -> Option<u64> {
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: an all-zero proc_bsdinfo is a valid value of a plain C struct.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is a proc_bsdinfo of exactly the size passed, and
    // proc_pidinfo writes at most that many bytes into it.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (read == size).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[cfg(target_os = "macos")]
fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is as long as the size passed, and proc_pidpath
    // writes at most that many bytes, returning how many it wrote.
    let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    buf.truncate(len as usize);
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(buf).into())
}

/// The 22nd field of `/proc/<pid>/stat`, the start time in clock ticks
/// after boot. The fields are counted after the command's closing `)`,
/// since the command itself may hold spaces and parentheses.
#[cfg(all(unix, not(target_os = "macos")))]
fn start_mark(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(19)?.parse().ok()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    let link = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    // A binary replaced on disk since the process started reads
    // "<path> (deleted)": it is still the program at that path.
    let text = link.to_string_lossy();
    Some(text.strip_suffix(" (deleted)").unwrap_or(&text).into())
}

#[cfg(windows)]
struct Handle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Handle {
    fn open(pid: u32) -> Option<Self> {
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: OpenProcess makes a non-inherited handle with query access
        // only, closed exactly once by Drop.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!handle.is_null()).then_some(Self(handle))
    }
}

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// The creation time, and only while the process runs: a handle keeps an
/// exited process's times readable, and that process is gone.
#[cfg(windows)]
fn start_mark(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{FILETIME, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, GetProcessTimes};
    let handle = Handle::open(pid)?;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    let mut code = 0u32;
    // SAFETY: every out-pointer is a local of the type the call writes.
    let ok = unsafe {
        GetExitCodeProcess(handle.0, &mut code) != 0
            && GetProcessTimes(handle.0, &mut created, &mut exited, &mut kernel, &mut user) != 0
    };
    (ok && code == STILL_ACTIVE as u32)
        .then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

#[cfg(windows)]
fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
    let handle = Handle::open(pid)?;
    let mut buf = vec![0u16; 32_768];
    let mut len = buf.len() as u32;
    // SAFETY: `len` holds the buffer's length in u16s; the call writes at
    // most that many and sets `len` to what it wrote.
    let ok = unsafe {
        QueryFullProcessImageNameW(handle.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
    };
    if ok == 0 {
        return None;
    }
    buf.truncate(len as usize);
    Some(std::ffi::OsString::from_wide(&buf).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_chat::stand_in;

    /// A stand-in runs this test binary, which is what `current_exe` names
    /// under test, so it is taken for a wrapper the way the live server's
    /// `octiq-server job` is.
    fn wrapper() -> std::process::Child {
        stand_in::still().spawn().expect("a stand-in")
    }

    #[test]
    fn a_wrapper_is_marked_and_the_mark_holds_while_it_runs() {
        let mut child = wrapper();
        let mark = wrapper_mark(child.id()).expect("a running wrapper is marked");
        assert!(same(child.id(), mark));
        assert_eq!(wrapper_mark(child.id()), Some(mark), "the mark is stable");
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!same(child.id(), mark), "an ended process keeps no mark");
    }

    /// The loss this prevents: a pid reused by another process after the
    /// wrapper exited is signalled as if it were the wrapper.
    #[test]
    fn a_wrong_mark_sends_nothing() {
        let mut child = wrapper();
        let mark = wrapper_mark(child.id()).unwrap();
        assert!(!ask_to_end(child.id(), mark.wrapping_add(1)));
        assert!(!end_hard(child.id(), mark.wrapping_add(1)));
        assert!(same(child.id(), mark), "still running: nothing was sent");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn asking_a_marked_wrapper_to_end_ends_it() {
        let mut child = wrapper();
        let mark = wrapper_mark(child.id()).unwrap();
        assert!(ask_to_end(child.id(), mark));
        let status = child.wait().unwrap();
        assert!(!status.success(), "it was ended, not left to finish");
    }

    /// The loss this prevents: an agent names another program's pid as its
    /// wrapper and has the host kill it when the chat ends.
    #[test]
    fn a_process_running_another_program_is_never_marked() {
        #[cfg(unix)]
        let mut other = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 30"])
            .spawn()
            .unwrap();
        #[cfg(windows)]
        let mut other = std::process::Command::new("cmd")
            .args(["/C", "ping -n 30 127.0.0.1 >NUL"])
            .spawn()
            .unwrap();
        assert_eq!(wrapper_mark(other.id()), None);
        other.kill().unwrap();
        other.wait().unwrap();
    }
}
