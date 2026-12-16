//! OctiqFlow as a background service.
//!
//! The desktop app and this share every line of backend code; the difference is
//! that this one has no window, so it can run under launchd, survive a logout,
//! and be reached from a browser without anything visible on screen.
//!
//! What it does NOT serve is the classic terminal UI: those assets live inside
//! the Tauri bundle, and its commands (PTYs above all) exist only inside Tauri.
//! This serves the chat client, at the root, and it needs neither.
//!
//!     cargo run --bin octiq-server
//!     OCTIQ_WEB_BIND=127.0.0.1 OCTIQ_WEB_PORT=1421 octiq-server

fn main() {
    // `octiq-server job -- <cmd>` is `octiq-job` (docs/jobs.md), so one
    // binary serves both: the launcher agents are given (`OCTIQ_JOB`) runs
    // this, and the npm package ships nothing else.
    let first = std::env::args_os().nth(1);
    match first.as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("job") => std::process::exit(octiq_flow_lib::job_wrapper::main(
            std::env::args().skip(2).collect(),
        )),
        // The hook a Claude launch carries (`worktree_guard`).
        Some("guard-worktree") => std::process::exit(octiq_flow_lib::worktree_guard::hook_main()),
        // The `git` an agent's chat finds first (`git_shim`). Its arguments
        // may not be UTF-8.
        Some("git-shim") => std::process::exit(octiq_flow_lib::git_shim::main(
            std::env::args_os().skip(2).collect(),
        )),
        _ => {}
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("[server] could not start the async runtime: {e}");
            std::process::exit(1);
        }
    };
    runtime.block_on(octiq_flow_lib::run_headless());
}
