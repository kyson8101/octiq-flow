// OctiqFlow's backend, as a service.
//
// There is one front end: the browser client in `web/`. A request arrives over
// HTTP/WebSocket (web.rs), is routed by name through the dispatch table
// (dispatch.rs) and runs here. Terminals are real PTYs (pty.rs) whose output
// goes back out over the event bus (bus.rs) to every attached browser.
//
// This used to be a Tauri desktop app with the server bolted on the side. The
// window went; what is left is the part that did the work.

mod access;
mod access_request;
mod agent_avatar;
mod agent_chat;
mod agent_history;
mod agent_provider;
mod agent_usage;
mod agents;
mod auto_resume;
mod background_tasks;
mod bus;
mod canvas;
mod chat_index;
mod chat_jobs;
mod chat_move;
mod chat_recover;
mod chat_search;
mod chat_task;
mod claude_allow;
mod claude_catalog;
mod coalesce;
mod codex_app_server;
mod codex_git;
mod codex_mcp_ready;
mod codex_threads;
mod conversation_tools;
mod diagnostics;
mod disk_report;
mod dispatch;
mod failover_policy;
mod feedback;
mod file_memo;
mod file_watch;
mod fsbrowse;
mod git;
mod git_ops;
pub mod git_shim;
mod git_watch;
mod handover;
mod job_progress;
mod job_spool;
pub mod job_wrapper;
mod lead_threads;
mod media_comments;
mod memory;
mod memory_activity;
mod memory_archive;
mod memory_lessons;
mod memory_vault;
mod notify_hook;
mod orchestration;
mod outcome;
mod paths;
mod permission;
mod personal_preferences;
mod pi_gate;
mod pr_workflow;
mod proc;
mod proc_identity;
mod profile;
mod profile_lock;
mod provider_failover;
mod pty;
mod push;
mod question;
mod question_media;
mod question_store;
mod record_storage;
mod record_trim;
mod review_proposals;
mod safety_block;
mod scheduled_turns;
mod scheduling;
mod shutdown;
mod skill_propose;
mod team;
mod team_tools;
#[cfg(test)]
mod test_dir;
#[cfg(test)]
mod test_hook;
mod transcript;
mod turn_delivery;
mod unsaved;
mod usage_limits;
mod web;
mod weekly_review;
mod worker_browser;
mod workspaces;
pub mod worktree_guard;
mod worktree_lifespan;
mod write_guard;

/// Run the backend as a service: no window, no Dock icon.
///
/// `enabled` in web.json is deliberately ignored here. That flag decided whether
/// the old desktop app opened a port as a side effect; running this binary is
/// already the decision.
pub async fn run_headless() {
    // Before anything reads or writes profile state: the folder is resolved
    // here, once, and is the same for every store until this process exits
    // (profile.rs). The owner lock below is for exactly that folder.
    profile::pin();
    // Refuse rather than fight. A service that silently overwrites another
    // copy's project list is worse than one that does not start.
    if let Err(owner) = profile_lock::acquire("server") {
        eprintln!("[server] {}", profile_lock::conflict_message(&owner));
        std::process::exit(1);
    }
    // After the profile is ours: a stop writes what is still owed first.
    shutdown::install();
    // Once, before anything can be running: tidy away transcripts no chat
    // points at any more.
    chat_index::reconcile();
    agent_chat::start_deleted_chat_reaper();
    // Before anything can start a chat: the orchestration scheduler starts
    // workers from a plain thread, and their permission questions are waited
    // on here.
    agent_chat::remember_runtime(tokio::runtime::Handle::current());
    let cfg = web::load_config();
    // Before the scheduler can start a worker: every agent is told this port.
    web::remember_hook_port(cfg.port);
    let services = dispatch::Services::load();
    let chats = services.chats.clone();
    std::thread::spawn(move || {
        record_trim::prune_old_records(&chats);
        chat_search::retire_legacy_index();
        std::thread::sleep(std::time::Duration::from_secs(60));
        record_trim::compact_records(&chats);
    });
    // Memory update lines whose intent a crash left unconfirmed are written
    // (or found already written) now, not only when that write is retried,
    // and a confirmed line a transcript has lost is written back. A
    // coordinator's line needs the orchestration ledger to say it still is.
    let orchestrations = services.orchestrations.clone();
    std::thread::spawn(move || memory_activity::recover(&orchestrations));
    println!("[server] OctiqFlow backend — no window, agents run here");
    web::start_headless(cfg, services).await;
}
