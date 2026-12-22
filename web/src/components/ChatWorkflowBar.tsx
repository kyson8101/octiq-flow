import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { ActionIcon } from "./ActionIcon";
import type { OrchestrationRun, OrchestrationSnapshot } from "../lib/orchestration";
import { isActiveRun } from "../lib/chatWorkflow";
import { createPortal } from "react-dom";
import { useWorkspaceSlot } from "./WorkspaceHeader";
import { OpenBesideButton } from "./OpenBesideButton";
import { ReadOnlyBadge } from "./ReadOnlyBadge";
import "./ChatWorkflowBar.css";

/** What a held title holds its line with: a no-break space, made from its
 *  code so no invisible character sits in this file. */
const HELD_TITLE = String.fromCharCode(160);

/** The line over a chat that has work in a run: its title and Tasks/Chat.
 *  Progress and approvals stay in the task details. A chat with no run draws
 *  nothing here; the agent decides how to work, and a run exists only once
 *  one is explicitly started. */
export function ChatWorkflowBar({ snapshot, orchestrated, view, onView, split = false, unified = false, selectedRun, onBackToMain, onOpenBeside, besideTitle = "this task", readOnly = false, held = false, history = false, chatTitle }: {
  /** The open chat's own name, as the chat list has it: the title. Without
   *  one, the mission's objective stands in. */
  chatTitle?: string;
  /** The ledger has not been read yet and the page is holding this chat's
   *  run column (`lib/runColumn`): the line holds its place too, with no
   *  title in it, so the run's arrival fills it in rather than adding it. */
  held?: boolean;
  /** Historical membership is known; its selected title is read on demand. */
  history?: boolean;
  snapshot: OrchestrationSnapshot; orchestrated: boolean; view: "chat" | "run";
  onView: (view: "chat" | "run") => void;
  pendingApprovals?: number;
  /** Accepted for callers; the bar is the same in focus mode. */
  focusMode?: boolean; split?: boolean;
  unified?: boolean;
  selectedRun?: OrchestrationRun | null;
  worker?: boolean;
  /** Worker chats return to their coordinator from beside the run title. */
  onBackToMain?: () => void;
  /** A worker chat open full-width can go back beside its main chat. */
  onOpenBeside?: () => void;
  besideTitle?: string;
  /** A task (worker) chat: it takes no messages, and the line says so. */
  readOnly?: boolean;
}) {
  const slot = useWorkspaceSlot("context");
  const active = snapshot.runs.find(isActiveRun);
  const run = selectedRun === undefined ? active ?? snapshot.runs[0] : selectedRun;
  // With both columns on screen there is nothing to switch between, so the
  // tabs go. Progress and approval state live in the run/task details.
  const views = (orchestrated || !!run) && !split;
  // The Chat/Run tabs and the run line are how you get back to work in
  // flight, so they stay in focus mode too. A normal chat has neither, so the
  // bar itself goes rather than leaving an empty rule across the column.
  if (!views && !run && !held) return null;
  const chatName = chatTitle?.trim();
  const objective = run?.objective.trim() || undefined;
  const title = unified && <>
    {onBackToMain && <button type="button" className="workflow-back-main" title="Back to main chat" aria-label="Back to main chat" onClick={onBackToMain} data-icon-action>
      <ActionIcon name="back" />
    </button>}
    {onOpenBeside && <OpenBesideButton className="is-bar" title={besideTitle} onClick={onOpenBeside} />}
    {held && !run && !chatName
      ? <div className="workflow-heading" aria-hidden="true"><h1 className="workflow-title">{HELD_TITLE}</h1></div>
      : <RunTitle name={chatName || objective || (history ? "Missions" : "New mission")}
        brief={chatName && objective !== chatName ? objective : undefined} />}
    {readOnly && <ReadOnlyBadge className="workflow-read-only" />}
  </>;
  const nav = views ? <nav className="chat-workflow-bar" aria-label="Chat workflow">
    <div className="chat-workflow-views" role="group" aria-label="Conversation view">
      <button type="button" aria-pressed={view === "run"} onClick={() => onView("run")}>{unified ? "Tasks" : "Mission"}</button>
      <button type="button" aria-pressed={view === "chat"} onClick={() => onView("chat")}>Chat</button>
    </div>
  </nav> : null;
  // Where the app's top bar offers room, the run's title and its views ride
  // in it, after the chat's project, instead of a second header under it.
  if (slot) return createPortal(<div className="topbar-workflow">
    {title && <span className="topbar-crumb-sep" aria-hidden="true">/</span>}
    {title}{nav}
  </div>, slot);
  return <header className={unified ? "workflow-header" : undefined}>{title}{nav}</header>;
}

/** The top bar's switch for the Tasks column beside the chat. It only exists
 *  where the two sit side by side; narrower, the Tasks/Chat tabs already take
 *  turns. While the column is put away, decisions waiting in it ride on the
 *  button, so hiding the tasks never hides a decision waiting for you. */
export function TasksButton({ tasks, decisions, open, onToggle }: {
  tasks: number; decisions: number; open: boolean; onToggle: () => void;
}) {
  const owed = !open && decisions > 0;
  const label = `${open ? "Hide" : "Show"} the task column${tasks ? ` — ${tasks} ${tasks === 1 ? "task" : "tasks"}` : ""}${owed ? `, ${decisions} waiting for you` : ""}`;
  return (
    <button className={`icon-btn tasks-toggle${open ? " is-on" : ""}`} type="button"
      aria-expanded={open} aria-label={label} title={label} onClick={onToggle} data-icon-action>
      <ActionIcon name="tasks" />{tasks > 0 && <span className="tasks-toggle-count">{tasks}</span>}{owed && <span className="tasks-toggle-owed" aria-hidden="true">{decisions}</span>}
    </button>
  );
}

/** The chat's name on one line, and its mission's brief behind the arrow. The
 *  objective is written for the agent and can run to a paragraph: as the title
 *  it filled the bar and squeezed the project beside it to a letter. */
function RunTitle({ name, brief }: { name: string; brief?: string }) {
  const ref = useRef<HTMLHeadingElement>(null);
  const id = useId();
  const [open, setOpen] = useState(false);
  const [clipped, setClipped] = useState(false);
  useEffect(() => setOpen(false), [name, brief]);
  // Measured, not guessed from the length. Only while shut — an open title is
  // never clipped, and would hide its own way back.
  useLayoutEffect(() => {
    const title = ref.current;
    if (!title || open) return;
    const measure = () => setClipped(title.scrollWidth > title.clientWidth + 1);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(title);
    return () => observer.disconnect();
  }, [name, open]);
  const label = brief ? (open ? "Hide the mission brief" : "Show the mission brief")
    : open ? "Show less of the title" : "Show the full title";
  return <div className={`workflow-heading${open ? " is-open" : ""}`}>
    <div className="workflow-title-body" id={id} tabIndex={open ? 0 : undefined}>
      <h1 className="workflow-title" ref={ref} title={open ? undefined : name}>{name}</h1>
      {open && brief && <p className="workflow-brief">{brief}</p>}
    </div>
    <button type="button" className="workflow-title-toggle" hidden={!brief && !clipped && !open} aria-expanded={open} aria-controls={id}
      aria-label={label} onClick={() => setOpen(!open)} data-icon-action title={label}>
      <ActionIcon name={open ? "collapse" : "expand"} />
    </button>
  </div>;
}
