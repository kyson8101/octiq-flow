import type { LeadRecord } from "./agentsDashboard";
import type { OrchestrationSnapshot, TaskDestination } from "./orchestration";
import type { Conversation } from "./store";

/**
 * The chats whose own project is only their conversation home: the head's
 * cross-project conversations. Every agents-mode chat has a lead record, but
 * a project agent's chat works in the project it was opened in, so it keeps
 * that label until it hands out tasks. Counting every lead record here put
 * "Discussion" on each project-agent chat that never made a run. A head chat
 * recorded before `crossProject` existed is known by its agent, and one the
 * person started for a single project says so (`projectOnly`).
 */
export function crossProjectChatKeys(
  leads: readonly Pick<LeadRecord, "chatKey" | "leadId" | "crossProject" | "projectOnly">[],
  headId: string | null | undefined,
): Set<string> {
  return new Set(leads
    .filter((record) => record.crossProject || (!record.projectOnly && !!headId && record.leadId === headId))
    .map((record) => record.chatKey));
}

export type ConversationProjectInfo = {
  status: "projects" | "discussion" | "unknown" | "loading" | "home";
  destinations: TaskDestination[];
  taskCount: number;
  unknownTaskCount: number;
  homeProjectId?: string;
};

export type ConversationProject = { id: string; name: string };

/** Plain-language project context for row labels and non-visual consumers. */
export function conversationProjectSummary(
  info: ConversationProjectInfo,
  projectName: (projectId: string, fallback?: string) => string,
): string {
  if (info.status === "loading") return "work projects loading";
  if (info.status === "discussion") return "discussion, no tasks yet";
  if (info.status === "unknown") return "work project unknown";
  if (info.status === "home") return projectName(info.homeProjectId ?? "", "Unknown project");
  const names = info.destinations.map((destination) => projectName(destination.projectId, destination.projectName));
  const unknown = info.unknownTaskCount
    ? `, ${info.unknownTaskCount} ${info.unknownTaskCount === 1 ? "task has" : "tasks have"} no confirmed project`
    : "";
  return `${names.join(", ")}${unknown}, ${info.taskCount} ${info.taskCount === 1 ? "task" : "tasks"}`;
}

/**
 * The registered project a conversation row takes its colour from, or null
 * for a neutral row.
 *
 * An ordinary chat keeps its own project. A coordinator takes the projects
 * resolved for its tasks: one destination colours
 * the row, several leave it neutral (each project badge carries its own
 * colour), and a ledger still loading, a discussion with no tasks yet,
 * projects nobody can identify and a project since removed all stay neutral
 * rather than borrow one. Tasks with no confirmed project already show as
 * "+?" beside the badge, so they do not stop the one known destination from
 * colouring the row.
 */
export function conversationColorProjectId(
  info: ConversationProjectInfo,
  isRegistered: (projectId: string) => boolean,
): string | null {
  const projectId = info.status === "home" ? info.homeProjectId
    : info.status === "projects" && info.destinations.length === 1 ? info.destinations[0].projectId
      : undefined;
  return projectId && isRegistered(projectId) ? projectId : null;
}

/**
 * The projects a conversation is actually doing work in.
 *
 * A coordinator chat may live in General, but that is its conversation home,
 * not necessarily a work destination. Use explicit task destinations across
 * every run (settled runs included). A task without one runs in its run's own
 * checkout: use that run's registered project, then the chat's if the run's
 * project is unavailable. A normal chat keeps its indexed project.
 */
export function conversationProjectInfo(
  chat: Pick<Conversation, "id" | "projectId">,
  snapshot: OrchestrationSnapshot | null,
  coordinatorChatKeys: ReadonlySet<string> | null,
  ledgerUnavailable = false,
  projects: readonly ConversationProject[] = [],
): ConversationProjectInfo {
  const chatKey = `chat:${chat.id}`;
  if (!snapshot) {
    // Once the lead records are known, ordinary chats can keep their indexed
    // project while the much larger orchestration ledger catches up. Before
    // that, do not briefly present General as a work destination for a CTO
    // conversation merely because it is the chat's stored home.
    if (coordinatorChatKeys && !coordinatorChatKeys.has(chatKey)) {
      return {
        status: "home",
        destinations: [],
        taskCount: 0,
        unknownTaskCount: 0,
        homeProjectId: chat.projectId,
      };
    }
    return {
      status: ledgerUnavailable ? "unknown" : "loading",
      destinations: [],
      taskCount: 0,
      unknownTaskCount: 0,
    };
  }

  const runs = snapshot.runs.filter((run) => run.coordinatorChatKey === chatKey);
  if (runs.length === 0 && coordinatorChatKeys === null) {
    return { status: ledgerUnavailable ? "unknown" : "loading", destinations: [], taskCount: 0, unknownTaskCount: 0 };
  }
  const coordinator = runs.length > 0 || !!coordinatorChatKeys?.has(chatKey);
  if (!coordinator) {
    return {
      status: "home",
      destinations: [],
      taskCount: 0,
      unknownTaskCount: 0,
      homeProjectId: chat.projectId,
    };
  }

  const runsById = new Map(runs.map((run) => [run.id, run]));
  const tasks = snapshot.tasks
    .filter((task) => runsById.has(task.runId))
    .sort((a, b) => b.updatedAt - a.updatedAt || a.id.localeCompare(b.id));
  if (tasks.length === 0) {
    return { status: "discussion", destinations: [], taskCount: 0, unknownTaskCount: 0 };
  }

  const destinations = new Map<string, TaskDestination>();
  const known = new Map(projects.map((project) => [project.id, project]));
  let unknownTaskCount = 0;
  for (const task of tasks) {
    const run = runsById.get(task.runId)!;
    const project = known.get(run.workspaceId) ?? known.get(chat.projectId);
    const destination = task.destination ?? (project ? {
      projectId: project.id, projectName: project.name, repository: run.rootPath,
    } : undefined);
    if (!destination) {
      unknownTaskCount += 1;
      continue;
    }
    // Tasks are newest first, so the first record also preserves the newest
    // stored name/repository when a project was renamed or moved later.
    if (!destinations.has(destination.projectId)) {
      destinations.set(destination.projectId, destination);
    }
  }

  if (destinations.size === 0) {
    return { status: "unknown", destinations: [], taskCount: tasks.length, unknownTaskCount };
  }
  return {
    status: "projects",
    destinations: [...destinations.values()],
    taskCount: tasks.length,
    unknownTaskCount,
  };
}

/** The canonical chat objects discoverable through one project. */
export function projectConversations(
  chats: readonly Conversation[],
  projectId: string,
  snapshot: OrchestrationSnapshot | null,
  coordinatorChatKeys: ReadonlySet<string> | null,
  projects: readonly ConversationProject[] = [],
): Conversation[] {
  return chats
    .filter((chat) => {
      const info = conversationProjectInfo(chat, snapshot, coordinatorChatKeys, false, projects);
      if (info.status === "home") return info.homeProjectId === projectId;
      return info.destinations.some((destination) => destination.projectId === projectId);
    })
    .sort((a, b) => b.updatedAt - a.updatedAt);
}

/** How many canonical conversations each project can discover. */
export function projectConversationCounts(
  chats: readonly Conversation[],
  snapshot: OrchestrationSnapshot | null,
  coordinatorChatKeys: ReadonlySet<string> | null,
  projects: readonly ConversationProject[] = [],
): Map<string, number> {
  const counts = new Map<string, number>();
  for (const chat of chats) {
    const info = conversationProjectInfo(chat, snapshot, coordinatorChatKeys, false, projects);
    const projectIds = info.status === "home"
      ? (info.homeProjectId ? [info.homeProjectId] : [])
      : info.destinations.map((destination) => destination.projectId);
    for (const projectId of new Set(projectIds)) {
      counts.set(projectId, (counts.get(projectId) ?? 0) + 1);
    }
  }
  return counts;
}
