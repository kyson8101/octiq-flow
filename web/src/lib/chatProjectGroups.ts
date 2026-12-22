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

export function chatProjectGroups(
  nodes: readonly ChatNode[],
  infoOf: (chat: ChatNode["chat"]) => ConversationProjectInfo,
  /** The registered projects, in the person's order. */
  projectIds: readonly string[],
): ChatProjectGroup[] {
  const registered = new Set(projectIds);
  const groups = new Map<string, ChatNode[]>();
  for (const node of nodes) {
    const key = conversationColorProjectId(infoOf(node.chat), (id) => registered.has(id)) ?? OTHER_CHATS;
    const group = groups.get(key);
    if (group) group.push(node);
    else groups.set(key, [node]);
  }
  return [...registered, OTHER_CHATS].flatMap((key) => {
    const members = groups.get(key);
    return members ? [{ key, nodes: members }] : [];
  });
}

/** Where this browser last saw each chat listed, so a page load groups the list
 *  at once. The project list and, seconds behind it, the task ledger say where
 *  a chat's work is; until they answer, the last answer stands. Never a source
 *  of truth: the real reading replaces it as soon as there is one. */
export type ChatPlaces = {
  /** In the person's order, with what a heading draws. No icon: it can be a
   *  whole image, and this shares a small store with everything else. */
  projects: { id: string; name: string; color?: string; initial?: string }[];
  /** Chat id → project id, or `OTHER_CHATS`. */
  places: Record<string, string>;
};

const PLACES_KEY = "octiq.chat.project-places";

export function savedChatPlaces(): ChatPlaces | null {
  try {
    const value = JSON.parse(recall(PLACES_KEY) ?? "null") as Partial<ChatPlaces> | null;
    if (!value || !Array.isArray(value.projects) || typeof value.places !== "object" || value.places === null) return null;
    const projects = value.projects.filter((project) => typeof project?.id === "string" && typeof project.name === "string");
    return projects.length > 0 ? { projects, places: value.places } : null;
  } catch {
    return null;
  }
}

export function rememberChatPlaces(value: ChatPlaces): void {
  remember(PLACES_KEY, JSON.stringify({
    projects: value.projects.map(({ id, name, color, initial }) => ({ id, name, color, initial })),
    places: value.places,
  }));
}

/** A chat's reading while the ledger has not answered: the project it was last
 *  listed under, if that is still a project; otherwise what is known now. */
export function placedInfo(
  info: ConversationProjectInfo,
  place: string | undefined,
  isRegistered: (projectId: string) => boolean,
): ConversationProjectInfo {
  if ((info.status !== "loading" && info.status !== "unknown") || !place || !isRegistered(place)) return info;
  return { status: "home", destinations: [], taskCount: 0, unknownTaskCount: 0, homeProjectId: place };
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
