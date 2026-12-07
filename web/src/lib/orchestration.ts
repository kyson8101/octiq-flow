import type { TaskReport } from "./chatTask";
import type { TaskAcceptance, TaskSize } from "./agentLevels";

export type WorkspaceMode = "mission" | "auto" | "worktree" | "direct" | "agent";
export type RecoveryPolicy = { maxRetries?: number; baseDelayMs?: number; maxDelayMs?: number; fallbackModel?: string | null; stallAfterMs?: number; toolStallAfterMs?: number };
export type WorkerSettings = { agent: "codex" | "claude" | "pi" | "antigravity"; access: string; model?: string; effort?: string; recovery?: RecoveryPolicy | null };
/** Omitting agent lets the main agent select workers individually. */
export type WorkerDefaults = Omit<WorkerSettings, "agent"> & { agent?: WorkerSettings["agent"] };
export type TaskWorkspace = {
  plan: {
    mode: WorkspaceMode; cwd: string; checkoutRoot: string; repositoryRoot: string;
    branch: string; baseBranch: string; baseSha: string; managed: boolean; isRepo: boolean;
    warnings: string[]; initialStatus: string;
  };
  state: "preparing" | "ready" | "retained" | "cleaning" | "cleaned";
  leaseAttemptId?: string | null;
  abandoned: boolean;
  validationPaths: string[];
  delivery?: {
    headSha: string; dirty: boolean; hasCommits: boolean; pushed: boolean;
    remoteBranch?: string; pullRequest?: string; reviewState?: string;
    merged: boolean; checkedAt: number; notes: string[];
    /** In what is running, by the project's release check; absent when
     *  unverified (not merged, or no release check). */
    released?: boolean; releaseNote?: string;
  } | null;
};

/** What the host WILL allocate for a task with no workspace yet: planned
 *  read-only when the task was created, and the only thing its first launch
 *  may allocate. Never evidence that the branch or directory exists. */
export type WorkspaceProposal = {
  plan?: TaskWorkspace["plan"];
  /** Launch creates this branch; nothing by that name exists yet. */
  newBranch: boolean;
  /** Something already holds the planned branch or path; launch refuses it. */
  conflict?: string;
  /** Why nothing could be planned. */
  error?: string;
  /** Planned before a worker was chosen; a read-only launch may differ. */
  provisional?: boolean;
  proposedAt: number;
};

export const WORKSPACE_MODES: { value: WorkspaceMode; label: string; description: string }[] = [
  { value: "auto", label: "Auto", description: "Isolate writing tasks; let read-only workers use this checkout." },
  { value: "mission", label: "Mission worktree", description: "One branch for the whole mission; tasks take turns writing and follow-ups stay on it." },
  { value: "worktree", label: "New worktree", description: "Give each task an isolated branch and keep it through review." },
  { value: "agent", label: "Agent worktree", description: "One reused worktree per agent and repository, with a new branch per batch." },
  { value: "direct", label: "Current checkout", description: "Modify this folder directly, one worker at a time." },
];

/** Said in the words a person would use. These strings are read on a phone,
 *  in a row one line tall, by someone who wants to know whether the work
 *  landed — not by someone reading the state machine. */
export function workspaceDeliveryLabel(workspace: TaskWorkspace): string {
  if (workspace.state === "cleaned") return workspace.abandoned ? "Abandoned · workspace removed" : "Merged · workspace removed";
  if (workspace.state === "cleaning") return "Removing workspace";
  const delivery = workspace.delivery;
  if (!delivery) return "Not checked yet";
  if (delivery.dirty) return "Uncommitted changes";
  if (delivery.merged) return "Merged";
  if (delivery.reviewState) return `Review · ${delivery.reviewState.toLowerCase().replaceAll("_", " ")}`;
  if (delivery.pullRequest) return "Pull request open";
  if (delivery.pushed) return "Pushed · awaiting review";
  if (delivery.hasCommits) return "Committed, not pushed";
  return "No new commits";
}

/** Colour follows meaning, never emphasis: green for work that landed, amber
 *  for work that still owes something, and nothing at all for the rest. A row
 *  merely waiting its turn stays quiet. */
export function deliveryTone(workspace: TaskWorkspace): "ok" | "warn" | "quiet" {
  if (workspace.state === "cleaned") return workspace.abandoned ? "quiet" : "ok";
  const delivery = workspace.delivery;
  if (!delivery) return "quiet";
  if (delivery.merged) return "ok";
  if (delivery.dirty || (delivery.hasCommits && !delivery.pushed)) return "warn";
  return "quiet";
}

export type RunStatus = "planning" | "running" | "waiting" | "completed" | "failed" | "stopped" | "closed";
export type TaskStatus = "pending" | "ready" | "running" | "blocked" | "completed" | "failed" | "cancelled";
type AttemptStatus = "preparing" | "running" | "blocked" | "completed" | "failed" | "cancelled";

/** Agents mode: the lead's plan and the person's answer to it. `revision`
 *  moves on every change to what an approval would cover; an approval names
 *  the revision it saw and the host refuses any other. */
export type PlanApproval = {
  status: "pending" | "approved" | "rejected";
  requestedAt: number;
  decidedAt?: number;
  revision?: number;
  revisedAt?: number;
  /** How the last approval was given. `words` is the person's own message
   *  when they approved in chat. */
  consent?: {
    via: "button" | "conversation" | "standing"; enabledAt?: number; includeFull?: boolean; revision: number; at: number; turnId?: string; words?: string;
    /** A button approval: which card, and how long it had shown the revision. */
    surface?: "chat" | "panel" | "unknown"; shownMs?: number;
  };
  rejection?: {
    by: "person"; revision: number; at: number; reason?: string; taskIds: string[];
    restoredTaskIds?: string[];
    surface: "chat" | "panel" | "unknown"; shownMs?: number;
  };
};

export type OrchestrationRun = {
  id: string;
  objective: string;
  coordinatorChatKey: string;
  workspaceId: string;
  rootPath: string;
  status: RunStatus;
  maxConcurrent: number;
  workspaceMode?: WorkspaceMode;
  workerDefaults?: WorkerDefaults | null;
  /** Agents mode: the lead's plan waits for the person before workers start. */
  planApproval?: PlanApproval;
  autoPlan?: { enabled: true; includeFull: boolean; held?: { reason: "access" | "peerRequest"; taskIds: string[] } };
  createdAt: number;
  updatedAt: number;
  stoppedReason?: string;
  /** Hidden from the run list by the person; every record is kept, and
   *  restoring clears it. Only a finished run is archived. */
  archivedAt?: number;
  /** When the person closed this mission (`mission.rs`). */
  closedAt?: number;
  /** Closed without its work merged; the branch is kept. */
  abandoned?: boolean;
  /** What git last said about each of the mission's worktrees. */
  missionDelivery?: MissionDelivery[];
};

/** Where one of a mission's worktrees stands, as git last said. */
export type MissionDelivery = {
  repositoryRoot: string;
  checkoutRoot: string;
  branch: string;
  baseBranch: string;
  evidence: NonNullable<TaskWorkspace["delivery"]>;
  merged: boolean;
  /** `null` until merged, and whenever the project has no release check. */
  released?: boolean | null;
  releaseNote?: string;
  removed?: boolean;
  branchDeleted?: boolean;
};

/** A registered project and one repository registered on it
 *  (`orchestration/destination.rs`). */
export type TaskDestination = {
  projectId: string;
  projectName: string;
  /** Absolute path of the repository. */
  repository: string;
};

export type OrchestrationTask = {
  /** The lead explicitly chose effort; retained across reassignment. */
  effortChosen?: boolean;
  id: string;
  runId: string;
  title: string;
  spec: string;
  worker?: WorkerSettings;
  /** Agents mode: the registered agent this task was handed to. */
  assignee?: { id: string; name: string };
  /** Where the task runs. Absent: the run's own checkout. */
  destination?: TaskDestination;
  /** The person's own MCP servers, by name, this task's worker gets beside
   *  OctiqFlow's tools, the browser and its agent's own. Named by the lead,
   *  shown on the plan card, fixed by the approval. Absent: none. */
  workerServers?: string[];
  /** Agents mode: when the person approved it. Absent: not yet approved. */
  approvedAt?: number;
  /** The standard plan card: one line of problem, one of goal, and a few
   *  checkable acceptance criteria. Fixed once the task is created. Absent on
   *  tasks from leads that did not give one. */
  card?: { problem: string; goal: string; acceptance: string[] };
  /** What the task pays when accepted. Chosen before it starts, locked after.
   *  Absent on a task that started before sizes existed. */
  size?: TaskSize;
  /** Who accepted the current result, and which attempt it was. */
  acceptance?: TaskAcceptance;
  workspace?: TaskWorkspace;
  /** The branch and directory planned for it before it starts. Kept after
   *  launch as the record of what was approved; `workspace` is what exists. */
  workspaceProposal?: WorkspaceProposal;
  /** Host-derived approval choices; absent on older hosts. Read through
   *  workspaceChoice.ts, including the approved choice after a decision. */
  workspaceChoice?: {
    advised: "worktree" | "checkout";
    chosen?: "worktree" | "checkout";
    options: ("worktree" | "checkout")[];
    onlyCheckoutBecause?: string;
  };
  dependsOn: string[];
  parentTaskId?: string;
  /** Set by the host on a subtask its parent's own manager split off: the
   *  attempt that split it. Only such a subtask goes by its parent's
   *  approval. A task the coordinator made under a parent has none, and is
   *  ordinary new work: on the plan card and approved on its own. */
  splitBy?: string;
  status: TaskStatus;
  slotWait?: { reason: "agent" | "host"; agentId?: string; ahead: number; running?: number; limit?: number };
  activeAttemptId?: string;
  result?: string;
  /** A review or check's own answer, apart from finishing: "fail" holds
   *  whatever depends on it. */
  verdict?: "pass" | "fail";
  /** What the task is for. "check", "review" and "acceptance" judge
   *  something: they settle only with a pass or fail verdict, and only a pass
   *  releases their dependants. Absent: "work" (every task made before
   *  kinds existed, which never has a verdict invented for it). */
  kind?: "work" | "check" | "review" | "acceptance";
  /** Every change of hands before the work finished, oldest first. */
  handoffs?: { from?: { id: string; name: string }; to: { id: string; name: string }; reason: string; at: number }[];
  /** The task the coordinator created to replace this blocked or failed one. */
  supersededBy?: string;
  /** A start of it would be refused because the person has not approved
   *  it. The host says `true` or `false` of every task of a run that has a
   *  plan approval, finished ones included, and leaves the key out only for
   *  a run with none. Absent on a host that does not say at all: the run's
   *  own approval is then all the page has (`taskHeldByPlan`). */
  heldByPlan?: boolean;
  /** A start of it would be refused because it was reopened and the notice
   *  of that is not confirmed on disk in the coordinator's chat. The host
   *  sends the key only while it holds, and only as `true`. */
  heldByReopen?: boolean;
  /** How many of its automatic retries after a failure the task has used
   *  (orchestration/retry.rs): every start an agent or the host made of it
   *  while it was in failure, and a replacement carries the count on. Absent
   *  on a host that does not count them. */
  retriesUsed?: number;
  /** How many it has. The host says it of every task, so its presence is how
   *  a reader knows this host counts retries. */
  retryLimit?: number;
  /** A retry of the task is at work (its latest attempt started on a failed
   *  task and is preparing or running), or the host has scheduled one. The
   *  host sends the key only while it holds, and only as `true`. */
  retrying?: boolean;
  /** The task's failure and whose move it is, as the host says: on every
   *  task that failed, was reported blocked with no decision open, or
   *  completed with a failing verdict, and on no other (never on a task the
   *  person stopped). Absent on a host that does not say. */
  failure?: TaskFailure;
  /** Every reopen of the task, oldest first (the newest twelve). Absent on a
   *  task that never was reopened. */
  reopens?: TaskReopenRecord[];
  /** The person stopped this task's worker from the page
   *  (`orchestration_task_stop`). While it is set only the person starts the
   *  task again: their Start, or their approval of a plan it is put back on. */
  stopped?: { at: number; attemptId: string; reason?: string };
  /** Set on a task a teammate asked for (orchestration/peer_request.rs): who
   *  asked, the result they expect back, and `maxMinutes` of working time
   *  (waiting for a decision does not count, and it is not extended). */
  peerRequest?: {
    requestedBy: { id: string; name: string };
    requesterChatKey: string;
    requesterAttemptId?: string;
    output: string;
    maxMinutes: number;
    requestedAt: number;
  };
  createdAt: number;
  updatedAt: number;
};

/** One reopen of a completed task, as the ledger keeps it. `attempt` is the
 *  number of the attempt the instructions are for. `noticeDelivered` is
 *  false until the notice of it is in the coordinator's chat and confirmed
 *  on disk; a record that does not say reads as false too. */
export type TaskReopenRecord = {
  byChatKey: string;
  at: number;
  attempt: number;
  previousSpec: string;
  spec: string;
  noticeDelivered?: boolean;
  /** Present and `true` only on the person's own reopen, made on the page
   *  (the socket's `orchestration_task_reopen`). The coordinator's has none. */
  byPerson?: boolean;
};

/** Blocked or failed and not replaced: something someone still has to deal
 *  with. A task the coordinator replaced keeps its history but is owed
 *  nothing, so it never counts as blocked (feedback 6b0870f9). */
/** Whether a gate belongs to a peer request. The host takes that gate's
 *  answer from the person's page and from no agent, so the page sends it to
 *  the host instead of through the main chat. */
export function isPeerRequestGate(
  gate: Pick<OrchestrationGate, "taskId">,
  tasks: readonly Pick<OrchestrationTask, "id" | "peerRequest">[],
): boolean {
  return !!gate.taskId && tasks.some((task) => task.id === gate.taskId && !!task.peerRequest);
}

/** Whether a start of this task would be refused because the person has not
 *  approved it. The task's own `heldByPlan` says, when the host sends it; a
 *  task that carries none, in a run where another task does, is not held.
 *  Only when no task of the run carries it (a host that does not say) is the
 *  run's own approval read instead, which is what the page did before and
 *  calls every unstarted task of a run with a pending plan held. */
export function taskHeldByPlan(
  task: Pick<OrchestrationTask, "runId" | "heldByPlan">,
  run: Pick<OrchestrationRun, "planApproval"> | undefined,
  tasks: readonly Pick<OrchestrationTask, "runId" | "heldByPlan">[],
): boolean {
  if (typeof task.heldByPlan === "boolean") return task.heldByPlan;
  if (tasks.some((other) => other.runId === task.runId && typeof other.heldByPlan === "boolean")) return false;
  return run?.planApproval?.status === "pending";
}

export function isStuck(task: Pick<OrchestrationTask, "status" | "supersededBy" | "stopped">): boolean {
  // A task the person stopped is left failed by the host and did not fail:
  // they held it themselves, and its row says so (`lib/taskHold`).
  return (task.status === "blocked" || task.status === "failed") && !task.supersededBy && !task.stopped;
}

/* ---- How a task ended ---------------------------------------------------
 *
 * "Completed" is the host's word for a task whose worker settled it, and it
 * is not "finished well": a review that completed with a failing verdict
 * still holds whatever depends on it (the host's `releases_dependants`). So
 * the ledger's status is read here and nowhere else, as three questions, and
 * every surface that hides, folds, counts or colours a task by "done" asks
 * one of them (`finishedWell.surfaces.test` asks every surface the same
 * counts, and scans the source for a second reader):
 *
 *   isSettled     the worker settled it, whatever its check said. For what
 *                 is true of any settled task: it takes no worker, its
 *                 result can be accepted, its worker can be archived. A
 *                 surface that counts these says "settled", never "done".
 *   checkFailed   it settled and its own answer was "fail", and nobody
 *                 replaced it: a failure, wherever a failure is shown.
 *   finishedWell  it settled and its check did not fail: the only thing
 *                 that is "done".
 *
 * Accepting a result does not lift a failed check's verdict or release its
 * dependants. Whether it is still a FAILURE is the host's to say
 * (`task.failure`): it says none once the result is accepted and no
 * unfinished task depends on it (`checkClosed`). A check that
 * completed with no verdict at all (only an older or hand-edited record
 * holds one) did not fail, and reads as done. */

type Ended = Pick<OrchestrationTask, "status" | "verdict" | "supersededBy">;

/** The word every surface names a failed check with. */
export const CHECK_FAILED_LABEL = "Check failed";

/** The task's worker settled it, whatever its check said. */
export function isSettled(task: Pick<OrchestrationTask, "status">): boolean {
  return task.status === "completed";
}

/** Settled with a failing verdict, and not replaced: a failure. A replaced
 *  one keeps its history and is owed nothing, like a replaced task that
 *  failed (`isStuck`). */
export function checkFailed(task: Ended): boolean {
  return isSettled(task) && task.verdict === "fail" && !task.supersededBy;
}

/** Settled, and its check did not fail. */
export function finishedWell(task: Ended): boolean {
  return isSettled(task) && !checkFailed(task);
}

/* ---- A failure, and whose move it is ------------------------------------
 *
 * A failed task is its coordinator's to fix before the person is asked
 * (`orchestration/retry.rs`), so most failures need nothing from them, and
 * the page is quiet until one does. The host says whose move each failure
 * is (`task.failure.awaits`), and it is read here and nowhere else, as one
 * question every surface that shows, colours or counts a failure asks:
 *
 *   failureMove   "coordinator"  retries remain: nothing is asked of the
 *                                person. No danger colour, no warning
 *                                colour, counted as failed nowhere.
 *                 "person"       they have to decide: the one failure that
 *                                is red, and counted, once, with what waits
 *                                on them (`lib/runWaits`).
 *                 "history"      replaced, or its run was stopped, closed or
 *                                archived: listed with what finished, muted,
 *                                counted nowhere.
 *                 "none"         the host says the task is not in failure.
 *                 "queued"       its Start waits for capacity: the previous
 *                                failure asks nobody for a decision.
 *                 "unsaid"       an older host, which says none of this:
 *                                the surface reads the task as it did
 *                                before (`isStuck`, `checkFailed`).
 *
 * Whether a failure is history is the host's to say and is never read from
 * the run's status: the host calls a run `failed` or `completed` when
 * nothing else is left to run, which is exactly what an unanswered failure
 * leaves behind (`shownRunStatus`). */

export type FailureMove = "coordinator" | "person" | "history";

type Failing = Pick<OrchestrationTask, "failure" | "retryLimit" | "slotWait">;

const MOVE: Record<Awaits, FailureMove> = { coordinator: "coordinator", person: "person", nobody: "history" };

/** Whether this host says whose move a failure is. It sends `retryLimit`
 *  on every task, so a task without one came from a host that does not. */
export function saysFailures(task: Pick<OrchestrationTask, "retryLimit">): boolean {
  return typeof task.retryLimit === "number";
}

/** Whose move the task's failure is, as the host says. */
export function failureMove(task: Failing): FailureMove | "none" | "unsaid" | "queued" {
  // A Start already queued for capacity asks nobody to decide the previous
  // failure, even on a host that still sends its exhausted failure fields.
  if (task.slotWait) return "queued";
  if (!saysFailures(task)) return "unsaid";
  if (!task.failure) return "none";
  // A word this page does not know is not guessed at: read as before.
  return MOVE[task.failure.awaits] ?? "unsaid";
}

/** The task's failure as the host sent it, when the host says whose move it
 *  is: what it failed as, why it is not the coordinator's, and the decision
 *  the coordinator put to the person about it. */
export function failureOf(task: Failing): (TaskFailure & { move: FailureMove }) | null {
  const move = failureMove(task);
  return task.failure && move !== "none" && move !== "unsaid" && move !== "queued" ? { ...task.failure, move } : null;
}

/** How a surface that shows failures draws this task: `red` is a failure
 *  that is counted and coloured as one, `quiet` one its coordinator is
 *  fixing or whose Start is queued, `history` one nothing is owed for,
 *  `null` no failure at all. On
 *  a host that does not say, a task that failed, is blocked or completed
 *  with a failed check is red, as it was (a caller that knows an open
 *  decision holds the task asks that first, as before). */
export function failureShown(
  task: Failing & Pick<OrchestrationTask, "status" | "verdict" | "supersededBy" | "stopped">,
): "red" | "quiet" | "history" | null {
  const move = failureMove(task);
  if (move === "unsaid") return isStuck(task) || checkFailed(task) ? "red" : null;
  return move === "person" ? "red" : move === "coordinator" || move === "queued" ? "quiet" : move === "history" ? "history" : null;
}

/** A retry of the task is at work or scheduled, as the host says. */
export function isRetrying(task: Pick<OrchestrationTask, "retrying">): boolean {
  return task.retrying === true;
}

/** A failed check the host reports no failure for: it is the final outcome,
 *  so it keeps its name and its fail verdict, and is nobody's move: no
 *  colour, no count, no question. The page never reads acceptance itself. */
export function checkClosed(task: Failing & Pick<OrchestrationTask, "status" | "verdict" | "supersededBy">): boolean {
  return checkFailed(task) && failureMove(task) === "none";
}

/** The word a failure is named with, by what the task failed as. */
export const FAILURE_WORD: Record<FailureKind, string> = { failed: "Failed", blocked: "Blocked", check_failed: CHECK_FAILED_LABEL };

/** A gate the run's coordinator opened about a failed task. The person's
 *  own answer on the page is what gives the task its retries back, so the
 *  page sends it to the host and not through the main chat. */
export function isFailureGate(gate: Pick<OrchestrationGate, "aboutTaskId">): boolean {
  return !!gate.aboutTaskId;
}

/** Where the page sends an answer to an open gate, and whether it offers
 *  one at all.
 *
 *  - `person`: the socket's `orchestration_gate_resolve`, which the host
 *    takes as the person's own decision (it gives a failed task its retries
 *    back, and it is the only answer a peer request's gate takes). Offered
 *    only for a gate the one reading says waits on the person (`mine`,
 *    from `lib/runWaits`): the page does not send the person's door for a
 *    gate that waits on the coordinator or on nobody.
 *  - `chat`: a message to the coordinator's chat, which decides and
 *    resolves the gate itself. It is the person writing to their agent, so
 *    it is there for any gate an agent can answer, theirs or not.
 *  - `none`: a peer request's gate that does not wait on the person. No
 *    agent may answer it, so there is nobody to write to. */
export type GateDoor = "person" | "chat" | "none";

export function gateDoor(
  gate: Pick<OrchestrationGate, "taskId"> & Parameters<typeof isFailureGate>[0],
  tasks: readonly Pick<OrchestrationTask, "id" | "peerRequest">[],
  mine: boolean,
): GateDoor {
  if (isPeerRequestGate(gate, tasks)) return mine ? "person" : "none";
  return isFailureGate(gate) && mine ? "person" : "chat";
}

/** A run's status as a surface draws it. The host calls a run `failed` when
 *  a task failed and nothing else is left to run, and `completed` when every
 *  task settled, failed checks included: such a run has not ended while a
 *  failure in it is somebody's move. It is drawn failed only when a failure
 *  waits on the person, and running while its coordinator is on one. A host
 *  that does not say whose move a failure is leaves the status as it is. */
export function shownRunStatus(run: Pick<OrchestrationRun, "id" | "status" | "planApproval">, tasks: readonly (Failing & Pick<OrchestrationTask, "runId" | "status" | "supersededBy" | "heldByPlan" | "heldByReopen" | "stopped">)[]): RunStatus | "queued" {
  const own = tasks.filter((task) => task.runId === run.id);
  const moves = own.map(failureMove);
  // Keep a run whose unfinished work is all waiting for capacity neutral,
  // including when the host still calls the run failed. Holds lead.
  if (["planning", "running", "waiting", "failed", "completed"].includes(run.status)
    && run.planApproval?.status !== "pending" && !moves.includes("person") && !moves.includes("coordinator")
    && moves.includes("queued")
    && own.every((task) => task.supersededBy || isSettled(task) || task.status === "cancelled"
      || (failureMove(task) === "queued" && !task.heldByPlan && !task.heldByReopen && !task.stopped))) return "queued";
  if (run.status !== "failed" && run.status !== "completed") return run.status;
  if (moves.includes("person")) return "failed";
  return moves.includes("coordinator") || moves.includes("queued") ? "running" : run.status;
}

export type AgentBatch = {
  id: string; agentId: string; runId: string; repository: string; baseBranch: string; branch: string; worktree: string;
  taskIds: string[]; status: "claiming" | "working" | "settled"; createdAt: number; settledAt?: number;
};

export type OrchestrationAttempt = {
  batchId?: string;
  id: string;
  runId: string;
  taskId: string;
  number: number;
  workerChatKey: string;
  agent: "claude" | "codex" | "pi" | "antigravity";
  model?: string;
  effort?: string;
  access: string;
  status: AttemptStatus;
  execution?: WorkerExecution;
  cwd: string;
  branch: string;
  isWorktree: boolean;
  summary?: string;
  /** What the worker reported of each acceptance criterion of the task's
   *  card. `id` is "A" and the criterion's 1-based place in
   *  `task.card.acceptance`. Absent when nothing was reported. Read through
   *  `lib/taskCriteria`. */
  criteria?: AttemptCriterion[];
  filesModified: string[];
  finishedAt?: number;
  archivedAt?: number | null;
  /** A read-only worker's closing words, held when its turn ended without a
   *  report. Not a settlement until the coordinator confirms this id. */
  proposedReport?: ProposedReport | null;
  /** An attempt of a peer-request task: what its limit of working time
   *  needs beyond the stamps here. `carriedMs` is what earlier attempts used;
   *  each of `waits` is a stretch the host saw it waiting with nothing
   *  running, which is not counted; `usedMs` is the most it was ever found
   *  to have used, and never goes down. */
  peerClock?: { carriedMs: number; usedMs: number; waits?: { from: number; to: number }[] };
  /** Tokens this attempt's worker chat has used, as the host counted them
   *  (`agent_usage.rs`). The key is absent until the provider has reported
   *  any, and for a chat that runs as no registered agent: never a row of
   *  zeros. A row and the run's Tokens tile leave the figure out then
   *  (`lib/runProgress`), and nothing is worked out in its place. */
  usage?: AttemptUsage | null;
  /** What the worker's session holds of its model's context window, both as
   *  the provider last said. There only once both are known: a count
   *  without a window is not sent, so an Antigravity attempt never has it.
   *  It describes a live session and is gone after a server restart. */
  context?: { tokens: number; window: number } | null;
  /** Set on an attempt that started on a failed task: the failure it
   *  retries, who started it, and which of the task's automatic retries it
   *  used (absent on the person's start, which uses none). */
  retry?: { after: FailureKind; by: "coordinator" | "host" | "person"; number?: number };
  createdAt: number;
  updatedAt: number;
};

export type AttemptCriterion = { id: string; passes: boolean; evidence: string };

/** `agent_usage::TokenUsage`:`input` and `output` are the whole of each, and
 *  the other three are parts already inside them. */
export type AttemptUsage = { input: number; cachedInput?: number; cacheWrite?: number; output: number; reasoning?: number };

export type ProposedReport = {
  id: string;
  text: string;
  capturedAt: number;
  truncated?: boolean;
  confirmedAt?: number | null;
  confirmedBy?: string | null;
};

export type ExecutionState = "queued" | "executing" | "waiting_tool" | "retrying" | "capacity_blocked" | "stalled" | "disconnected" | "awaiting_report" | "blocked" | "failed" | "completed" | "cancelled";
export type WorkerExecution = {
  state: ExecutionState;
  lastActivityAt?: number | null;
  lastProgressAt?: number | null;
  lastProgress?: string | null;
  currentOperation?: string | null;
  /** Operations in flight, by id. */
  pendingTools?: Record<string, string>;
  latestError?: { kind: string; message: string; at: number; retryable: boolean } | null;
  retryCount: number;
  nextRetryAt?: number | null;
  retryModel?: string | null;
  stalledAt?: number | null;
};

export type OrchestrationGate = {
  id: string;
  runId: string;
  taskId?: string;
  createdByChatKey: string;
  targetChatKey: string;
  question: string;
  options: string[];
  status: "open" | "resolved" | "cancelled";
  resolution?: string;
  createdAt: number;
  updatedAt: number;
  /** When it was resolved or cancelled. Absent while open, and on a gate
   *  closed before this was recorded. */
  closedAt?: number;
  /** Who an open gate waits on, as the host says. Absent on a host that does
   *  not say, and then the page does not guess (`lib/runWaits`). */
  awaits?: Awaits;
  /** The failed task this gate asks the person about, on a gate the run's
   *  coordinator opened for a task in failure. Such a gate has no `taskId`:
   *  nothing of the task waits on it. */
  aboutTaskId?: string;
};

/** Who a decision waits on: the person, the run's coordinator, or nobody at
 *  all (a refusal no one can approve). */
export type Awaits = "person" | "coordinator" | "nobody";

/** What a task failed as. */
export type FailureKind = "failed" | "blocked" | "check_failed";

/** A task's failure and whose move it is (`OrchestrationTask.failure`).
 *  `awaits` is the coordinator's while retries remain, the person's once
 *  they have to decide, and nobody's for a failure that is history; whether
 *  a failure is history is read here and never from the run's status.
 *  `because` says why whenever it is not the coordinator's, and `gateId` is
 *  the open decision the coordinator put to the person about it. */
export type TaskFailure = {
  kind: FailureKind;
  awaits: Awaits;
  because?: "retries_used" | "escalated" | "coordinator_gone" | "time_limit" | "replaced" | "run_ended";
  gateId?: string;
};

export type OrchestrationMessage = {
  id: string;
  runId: string;
  fromChatKey: string;
  toChatKey: string;
  kind: string;
  subject: string;
  body: string;
  createdAt: number;
  /** A notice relayed from another run: of the same coordinator, or over a
   *  bridge the person opened. */
  relay?: RelayOrigin | null;
};

export type RelayOrigin = {
  fromRunId: string;
  originAttemptId?: string | null;
  originTaskId?: string | null;
  originChatKey?: string | null;
  /** The person's bridge it went over, between different coordinators. */
  bridgeId?: string | null;
  digest: string;
  pairedMessageId?: string | null;
};

/** A one-way bridge the person opened from one run's coordinator to
 *  another's (`orchestration/bridge.rs`). */
export type RunBridge = {
  id: string;
  fromRunId: string;
  toRunId: string;
  fromCoordinatorChatKey: string;
  toCoordinatorChatKey: string;
  openedAt: number;
  closedAt?: number | null;
  closedReason?: string | null;
  sends: { digest: string; messageId: string; sentAt: number }[];
};

export type OrchestrationNotification = {
  id: string; runId: string; fromChatKey: string; targetChatKey: string;
  source: string; kind: string; body: string;
  state: "pending" | "delivering" | "acknowledged" | "cancelled";
  attempts: number; coalesced: number; createdAt: number; updatedAt: number;
  nextAttemptAt: number; lastError?: string | null;
};

export type OrchestrationSnapshot = {
  summary?: boolean;
  /** Lightweight routing for workers whose historical run is not loaded. */
  workerParents?: Record<string, string>;
  runCoordinators?: string[];
  revision?: string;
  runRevisions?: Record<string, string>;
  nativeDecisions?: NativeDecision[];
  services?: RuntimeService[];
  reports?: Record<string, TaskReport>;
  runs: OrchestrationRun[];
  tasks: OrchestrationTask[];
  batches?: AgentBatch[];
  attempts: OrchestrationAttempt[];
  gates: OrchestrationGate[];
  messages: OrchestrationMessage[];
  notifications?: OrchestrationNotification[];
  /** Absent from servers older than bridges. */
  bridges?: RunBridge[];
  /** Questions workers asked teammates, oldest first. Absent from servers
   *  older than peer help. */
  peerAsks?: PeerAsk[];
  /** Finished runs whose task specs and results, attempt summaries and
   *  message and notification bodies this read left out (`brief.rs`). The
   *  feed fills them in for a run the panel shows (`orchestrationFeed.detail`). */
  briefRuns?: string[];
};

/** One question to a teammate and the answer (orchestration/peer.rs). Advice:
 *  it hands nothing over and needs no gate. A worker's names its run, task
 *  and attempt. A lead's own chat has no attempt: its ask names the chat
 *  (`askerChatKey`) and, when the chat coordinates a live run, that run. */
export type PeerAsk = {
  id: string;
  runId?: string;
  taskId?: string;
  attemptId?: string;
  askerChatKey?: string;
  asker: { id: string; name: string };
  helper: { id: string; name: string };
  helperAgent: "claude" | "codex" | "pi" | "antigravity";
  helperModel: string;
  helperEffort?: string;
  question: string;
  contextPaths?: string[];
  status: "asking" | "answered" | "failed";
  answer?: string;
  truncated?: boolean;
  error?: string;
  usage?: { inputTokens: number; outputTokens: number };
  askedAt: number;
  answeredAt?: number;
};

/** A task's peer asks, oldest first. */
export function taskPeerAsks(snapshot: Pick<OrchestrationSnapshot, "peerAsks">, taskId: string): PeerAsk[] {
  return (snapshot.peerAsks ?? [])
    .filter((ask) => ask.taskId === taskId)
    .sort((a, b) => a.askedAt - b.askedAt || a.id.localeCompare(b.id));
}

export type NativeDecision = {
  id: string; runId: string; taskId: string; attemptId: string; chatKey: string;
  reason: string; blockedAction: string | null; status: string;
  continuation: string; recovery: string; observedAt: number;
  /** "outage": Claude's classifier gave no verdict. Absent from older
   * servers and older records, which are safety refusals. */
  kind?: "safety" | "outage";
  /** The outage card this refusal was grouped on. */
  groupId?: string | null;
  /** Who a pending one waits on, as the host says. Absent on a host that
   *  does not say (`lib/runWaits`). */
  awaits?: Awaits;
};

export type RuntimeService = {
  id: string; runId: string; taskId: string; attemptId: string; name: string;
  host: string; port: number; state: "unverified" | "listening" | "stopped";
  checkedAt: number | null; recovery: string;
};

export const EMPTY_ORCHESTRATION: OrchestrationSnapshot = {
  runs: [], tasks: [], attempts: [], gates: [], messages: [],
};

/** The ledger is authoritative, including completed and retried workers. */
export function workerChatParents(snapshot: OrchestrationSnapshot): ReadonlyMap<string, string> {
  const coordinators = new Map(snapshot.runs.map((run) => [run.id, run.coordinatorChatKey]));
  const parents = new Map<string, string>(Object.entries(snapshot.workerParents ?? {}));
  for (const attempt of snapshot.attempts) {
    const parent = coordinators.get(attempt.runId);
    if (!parent?.startsWith("chat:") || !attempt.workerChatKey.startsWith("chat:")) continue;
    const childId = attempt.workerChatKey.slice(5);
    const parentId = parent.slice(5);
    if (childId && parentId && childId !== parentId) parents.set(childId, parentId);
  }
  return parents;
}

/** `next` itself, or `prev` when it holds the same pairs. `workerChatParents`
 *  builds a new Map on every ledger object, and a worker's execution patches
 *  arrive many times a second, so everything keyed on the Map (the chat list's
 *  `ordinaryChats`, the tree, the pending badges) would be redone for a ledger
 *  whose parents did not move. Compared on the result, so it reads exactly
 *  what `workerChatParents` reads and cannot go stale when that grows. */
export function stableParents(prev: ReadonlyMap<string, string> | null, next: ReadonlyMap<string, string>): ReadonlyMap<string, string> {
  if (!prev || prev === next || prev.size !== next.size) return next;
  for (const [id, parent] of next) if (prev.get(id) !== parent) return next;
  return prev;
}

/** Reserved worker IDs stay read-only while the ledger loads or is unavailable. */
export function isWorkerChat(id: string | null, parents: ReadonlyMap<string, string>): boolean {
  return !!id && (id.startsWith("orch-") || parents.has(id));
}

/** The chats a person lists, searches and browses by project: every chat but
 *  a run's workers. A worker is reached through its run's Tasks view in the
 *  main chat, and its transcript is kept; listed on its own it was a
 *  "Worker: …" row nobody had started. Identity is the ledger's mapping plus
 *  the reserved `orch-` prefix, so a worker stays out while the ledger loads,
 *  after its parent is filtered away, and when it is the chat on screen. */
export function ordinaryChats<T extends { id: string }>(chats: readonly T[], parents: ReadonlyMap<string, string>): T[] {
  return chats.filter((chat) => !isWorkerChat(chat.id, parents));
}

export function mainChatId(id: string | null, parents: ReadonlyMap<string, string>): string | null {
  if (!id || !parents.has(id)) return null;
  const seen = new Set([id]);
  let parent = parents.get(id)!;
  while (parents.has(parent)) {
    if (seen.has(parent)) return null;
    seen.add(parent);
    parent = parents.get(parent)!;
  }
  return seen.has(parent) ? null : parent;
}
