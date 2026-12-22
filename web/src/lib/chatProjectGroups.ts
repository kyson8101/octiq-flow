// The chat list, gathered under the projects that have chats in it.
//
// A chat goes where its WORK is, by the same reading that colours its row
// (`conversationColorProjectId`): a coordinator homed in General whose tasks
// all run in one project is listed under that project. What belongs to no one
// project (work across several, a discussion with no tasks yet, a project
// since removed) shares one last-resort group instead of borrowing a project.
//
// Only projects with a listed chat get a group. The groups stand in the
// person's own project order, never by activity: a chat that answers moves up
// inside its project, and no project changes place because of it. Each group
// keeps the order its chats came in (newest first).
import type { ChatNode } from "./chatTree";
import { conversationColorProjectId, type ConversationProjectInfo } from "./conversationProjects";
import { recall, remember } from "./remember";

/** The key of the group for chats with no single known project. */
export const OTHER_CHATS = "";

export type ChatProjectGroup = {
  /** The project's id, or `OTHER_CHATS`. */
  key: string;
  nodes: ChatNode[];
};

/** The groups to draw, or null while a chat's project is still being read:
 *  grouping then would send that chat from one heading to another a moment
 *  later, so the list stays flat until it can be grouped once. */
export function chatProjectGroups(
  nodes: readonly ChatNode[],
  infoOf: (chat: ChatNode["chat"]) => ConversationProjectInfo,
  /** The registered projects, in the person's order. */
  projectIds: readonly string[],
): ChatProjectGroup[] | null {
  const registered = new Set(projectIds);
  const groups = new Map<string, ChatNode[]>();
  for (const node of nodes) {
    const info = infoOf(node.chat);
    if (info.status === "loading") return null;
    const key = conversationColorProjectId(info, (id) => registered.has(id)) ?? OTHER_CHATS;
    const group = groups.get(key);
    if (group) group.push(node);
    else groups.set(key, [node]);
  }
  return [...registered, OTHER_CHATS].flatMap((key) => {
    const members = groups.get(key);
    return members ? [{ key, nodes: members }] : [];
  });
}

const COLLAPSED_PROJECTS_KEY = "octiq.chat.collapsed-projects";

export function savedCollapsedProjects(): Set<string> {
  try {
    const value: unknown = JSON.parse(recall(COLLAPSED_PROJECTS_KEY) ?? "[]");
    return new Set(Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : []);
  } catch {
    return new Set();
  }
}

export function rememberCollapsedProjects(keys: ReadonlySet<string>): void {
  remember(COLLAPSED_PROJECTS_KEY, JSON.stringify([...keys]));
}
