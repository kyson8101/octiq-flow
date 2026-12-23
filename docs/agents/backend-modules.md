# Backend modules

Moved verbatim from AGENTS.md on 2026-11-24.

### Backend modules (`src-tauri/src/`)

- `pty.rs` — multi-PTY sessions keyed by a **client-supplied String id**, plus
  OSC attention scanning (see Alerts). Shells are login shells (`$SHELL -l` on
  Unix, powershell on Windows; see `resolve_shell`) so `PATH` is fully
  populated — otherwise `claude` would not be found.
- `agent_chat.rs` — agents run as a JSON stream (`claude -p`, `codex exec`)
  rather than a TUI, for the chat view. All four providers are launched from
  ONE place here, through a POSIX shell, because `build_command` returns a
  POSIX-quoted line; `proc::resolve_agent_shell` picks that shell (Git for
  Windows' bash off Windows' own `PATH`). Each provider's command line and
  stream vocabulary live in `agent_provider.rs`, behind `provider_for`.
  `agent_chat/recorded.rs` reads the settings of a turn to a chat that is not on
  screen (`chat_start_recorded`; `docs/agents/action-drawer.md`).
- `proc_identity.rs` — which process a pid names: a start-time **mark** kept
  beside a job's wrapper pid, so the host ends a wrapper only while that very
  process runs, and marks only a process running this server's binary or
  `octiq-job` (the pid comes from the agent's side). Used by
  `chat_jobs::Store::stop_chat`; see `docs/jobs.md`, Stopping a chat's jobs.
- Antigravity CLI (`agy --input-format stream-json --output-format
  stream-json`) keeps one process per chat like Claude: each turn is one NDJSON
  line on stdin, and `--conversation <id>` resumes a conversation in a new
  process. Its stdin takes no control message, so Stop ends the process and
  the next message resumes it (`interrupt_ends_process`). Its events carry an
  `event` field (`init` / `step_update` / `result`) no other provider writes;
  `result.usage` totals the whole conversation, so usage is read per model call
  off each `step_update` instead. Captured streams (agy 1.2.16) are
  `web/src/lib/__fixtures__/antigravity-*.jsonl`, shared by both test suites.
- **Antigravity cannot ask.** Headless, it refuses any call its mode would
  ask about, the refusal ends the turn, and the `result` lists it in
  `denied_actions`; nothing reaches the stream to put a card on. So Read is
  `--mode plan` (refuses even `ls` and any file write), Edits is `--mode
  accept-edits` (writes inside the project; refuses every shell command and any
  file read or write outside the project), and Auto and Full are
  `--dangerously-skip-permissions`.
  `--sandbox` was tried for Auto and refuses writes inside the project and
  git's read of `~/.gitconfig`, so Auto is unguarded and the UI says so. A
  refused turn is stamped `octiq_access`; the page fails the refused tool row
  (agy may report it as a silent success) and asks for the least level that
  lets it through — Accept edits for a project file write, Auto otherwise — on
  the access card (see **An agent asks for more access on a card**). The
  `result`'s `denied_actions` keeps every refusal of the conversation, so only
  the ones past the previous `result`'s count are this turn's. The plugin rules
  tell the model the level it runs at. PreToolUse hooks and workspace settings
  files cannot lift the refusal.
- **What OctiqFlow writes for Antigravity.** Its MCP server and host rules
  ride a plugin in a folder each launch adds with `--add-dir`:
  `~/.octiqflow/mcp/antigravity/<chat-<level>|worker-<level>>/.agents/plugins/octiqflow/`
  (`mcp_config.json`, `rules/AGENTS.md`). The server inherits agy's
  environment, so it knows its chat. Antigravity names it `octiqflow_octiq`.
  One thing goes outside `~/.octiqflow`: the rule `mcp(octiqflow_octiq/*)` in
  `permissions.allow` of `~/.gemini/antigravity-cli/settings.json`, because a
  call through agy's generic `call_mcp_tool` is otherwise refused even in
  accept-edits, and only that file can allow it. It names a server that exists
  only in an OctiqFlow launch, so it allows nothing elsewhere. It is written
  once, order-preserving, after copying the file to
  `~/.octiqflow/mcp/antigravity/settings.json.before-octiqflow` (never
  overwritten); a failure shows in the chat and the chat still starts. To
  remove it, delete that one entry from `permissions.allow`; the next
  Antigravity chat adds it again. No `command(...)` rule is ever written.
- `workspaces.rs` — the "project" store (a project groups several folder paths).
- `disk_report.rs` — manual metadata-only disk inventory, history and downloadable cleanup scripts; [contract and kinds](../disk-report.md).
- `git.rs` — the **single** git-read backend (status summary, changed files,
  file diff). Read-only; shells out to `git`. Resolves each project path to its
  repo top-level and de-dups so one repo shows once. `git_ops.rs` holds
  everything that MUTATES a repo, so "can this touch my repo?" is answered by
  the module name alone.
- `chat_task.rs` — where a chat is and what became of its work. See **A chat's
  status is half reported, half verified** below.
- `claude_catalog.rs` — reads the model list Claude Code keeps for its own
  picker (`<config dir>/cache/model-catalog/*-cc.json`, the newest `fetchedAt`),
  so a new Claude model needs no code change on a subscription login.
  `agents::claude_models` asks the Models API first when `ANTHROPIC_API_KEY` is
  set, then this, then the bundled list. **Read only, never written**, and
  nothing it cannot read is an error: a missing, unreadable or
  unknown-version file means the bundled list. The config dir is the server
  environment's `CLAUDE_CONFIG_DIR`, else `.claude` under the home folder
  (`chat_recover::claude_config_dir`); one set by a project or only in a shell
  profile is not seen. The same list says which efforts a model takes
  (`agents::claude_effort_fits`; `ultracode` goes with `xhigh`).
- `chat_recover.rs` — puts back, or replaces, the folder of a chat whose
  worktree was removed, before its agent starts. See **A chat whose folder was
  removed is recovered before it starts** below.
- `chat_move.rs` — moves a chat with no worktree into a new one, once.
  `worktree_guard.rs` — refuses an agent's own attempt to make a worktree.
  `write_guard.rs` — refuses the coordinator's writes while a worker holds the
  chat's folder. `git_shim.rs` — the `git` first on every agent's `PATH` that
  enforces both for shell commands. See **A chat has at most one worktree, and
  only the person makes it** in `chat-status-and-folder-recovery.md`.
- `fsbrowse.rs` — file browser listing and reads.
- `scheduled_turns.rs` — the one-shot turns agents schedule for their own chat,
  delivered by `agent_chat/scheduled_delivery.rs`. See `scheduled-turns.md`.
  It also carries the messages one chat sends others
  (`agent_chat/chat_messages.rs`). See `chat-messages.md`.
- `weekly_review.rs` — the weekly lead review: a once-a-minute tick opens one
  new chat per lead at the weekly slot, run as that lead and seeded with a
  digest the host builds from the ledger and the vault. The intent (chat id and
  a stable turn id) is saved before anything is created, so a crash never makes
  a second chat. State: `<profile dir>/weekly-review.json`. Tests are in
  `weekly_review/tests.rs`. `memory_archive.rs` (move old dated entries to an
  archive note, archive confirmed before removal) and `skill_propose.rs` (a
  skill into `~/.claude/skills` through `paths::home_dir()`) are the tools its
  prompt names; all three writes wait for the person's Allow. See **The weekly
  lead review** in `docs/agents-mode.md`.
- `review_proposals.rs` — the cards of a weekly review chat: stored, not held
  in memory, and answered whenever the person gets to them.
  `review_proposals::propose` is the door the write tools' hooks go
  through; in any other chat it asks on the ordinary card (`permission::ask`)
  as before. A new card-raising tool gets an `Action` here and gives its
  `permission::Request` a `basis` and `targets`, or a late Allow cannot tell
  that its target moved. A change saved with no card elsewhere (agent model
  and effort) takes a card in a review chat and in its apply
  (`Roster::card_every_change`), and a roster save the apply reaches asks
  `team::still_authorised` under its lock. State: `<profile dir>/review-proposals.json`; tests in
  `review_proposals/tests.rs`.
- `memory.rs` — what this app holds in RAM, and which chat or terminal holds it.
  One `ps` sweep, then a walk DOWN from the server's own pid, carrying the
  nearest claimed ancestor: a chat claims its pid (`ChatManager::chat_pids`), a
  terminal claims its shell's (`PtyManager::shell_pids`), so an agent's MCP
  servers land on the chat that started them however deep they sit. Nothing
  outside this process tree is counted — a `claude` running in the person's own
  Terminal is not ours to report. Cached for a few seconds so several open
  browser tabs share one sweep. Read-only; it can only ever run `ps`.
- `bin/octiq-notify.rs` — a **separate binary target** (auto-discovered from
  `src/bin/`). It prints an OSC 777 sequence to its own stdout; run inside an
  OctiqFlow terminal, the PTY scanner sees it and raises an attention alert.
  See `docs/octiq-notify.md`.
- `bin/octiq-job.rs` — `octiq-job`, the job wrapper (`job_wrapper.rs`,
  progress parsers in `job_progress.rs`). Agents reach the same code as
  `octiq-server job` through `OCTIQ_JOB`; see **Jobs** below.
