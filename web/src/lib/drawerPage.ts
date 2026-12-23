// What the action drawer asks of the page: how a turn reaches a card's own
// chat, how a settled card leaves the page's lists, and what is known about
// where each action comes from.
//
// Made outside App's render scope, on purpose. The handlers are built once and
// read the page through a ref, so the drawer's cards are handed the same
// functions for the life of the page and no closure here keeps a render, and
// with it every transcript, alive (see `makePendingActionsView`).
import type { CardAbout, DrawerHandlers } from "../components/ActionDrawer";
import type { Ask } from "../components/PermissionAsk";
import type { SafetyBlockNotice } from "../components/SafetyBlock";
import { modelFromId } from "./agentProviders";
import type { OrchestrationTask } from "./orchestration";
import { isChatDone } from "./chatFilter";
import type { PendingAction } from "./pendingActions";
import type { Question } from "./question";
import { deliverTurn, turnTarget, type TargetFacts, type TurnHost } from "./sendTurn";
import type { Conversation } from "./store";
import type { Workspace } from "./appHelpers";

type Lists<T> = (update: (before: Record<string, T[]>) => Record<string, T[]>) => void;

export type DrawerPage = Pick<DrawerHandlers,
  "recheck" | "open" | "accessAnswer" | "cleanupAnswer" | "cleanupDismiss" | "decide"> & {
  turnHost: () => TurnHost;
  turnId: () => string;
  /** What chat `id` would be sent with, read now. */
  facts: (id: string) => TargetFacts;
  setAsks: Lists<Ask>;
  setSafetyBlocks: Lists<SafetyBlockNotice>;
  setQuestions: Lists<Question>;
};

const without = <T extends { id: string }>(chatId: string, ids: readonly string[]) =>
  (before: Record<string, T[]>) => ({
    ...before, [chatId]: (before[chatId] ?? []).filter((item) => !ids.includes(item.id)),
  });

export function makeDrawerHandlers(page: { readonly current: DrawerPage }): DrawerHandlers {
  return {
    recheck: () => page.current.recheck(),
    open: (action) => page.current.open(action),
    accessAnswer: (request, answer) => page.current.accessAnswer(request, answer),
    cleanupAnswer: (card, approve) => page.current.cleanupAnswer(card, approve),
    cleanupDismiss: (card) => page.current.cleanupDismiss(card),
    decide: (id, action) => page.current.decide(id, action),
    permissionAnswered: (chatId, requestId) => page.current.setAsks(without<Ask>(chatId, [requestId])),
    safetyAnswered: (chatId, blockId) => page.current.setSafetyBlocks(without<SafetyBlockNotice>(chatId, [blockId])),
    questionsDone: (chatId, ids) => page.current.setQuestions(without<Question>(chatId, ids)),
    // To the named chat at that chat's own settings, on screen or not. The
    // open conversation, its draft and its pickers are not touched.
    continueTurn: async (chatId, text, options) => {
      const now = page.current;
      const answer = turnTarget(chatId, now.facts(chatId));
      if (!answer.ok) throw new Error(answer.reason);
      const sent = await deliverTurn(now.turnHost(), answer.target, {
        text, typed: text, images: [], attached: [], turnId: now.turnId(), safetyBlock: options?.safetyBlock,
      });
      if (!sent.ok) throw new Error(sent.reason);
    },
  };
}

/** The listed rows that are not active chats: ticked done, or deleted. A row
 *  this page does not know is not one of them: its list may not have been read
 *  yet, and an agent is waiting. */
export function inactiveRows(
  actions: readonly PendingAction[],
  conversations: readonly Conversation[],
  deleted: (chatId: string) => boolean,
): string[] {
  const done = new Set(conversations.filter(isChatDone).map((chat) => chat.id));
  return [...new Set(actions.map((action) => action.rowId))].filter((id) => done.has(id) || deleted(id)).sort();
}

/** For a closed drawer, which asks nothing about any card. */
export const noCardAbout = (action: PendingAction): CardAbout => ({
  projectName: "", chatTitle: action.openChatId,
});

/** The only fields of a row a card's heading is made of. A row changes with
 *  every saved message; the drawer is redrawn only when one of these does. */
export type AboutRow = Pick<Conversation, "id" | "projectId" | "title" | "modelId">;

export const aboutRows = (conversations: readonly Conversation[]): string =>
  JSON.stringify(conversations.map(({ id, projectId, title, modelId }): AboutRow => ({ id, projectId, title, modelId })));

export function makeDrawerAbout(known: {
  conversations: readonly AboutRow[];
  projects: readonly Workspace[];
  tasks: readonly OrchestrationTask[];
  modelOf: (chatId: string) => string | null | undefined;
  deleted: (chatId: string) => boolean;
}): (action: PendingAction) => CardAbout {
  return (action) => {
    const row = known.conversations.find((chat) => chat.id === action.openChatId);
    const deleted = known.deleted(action.openChatId);
    const project = row && known.projects.find((item) => item.id === row.projectId);
    const chatId = action.chatId ?? action.openChatId;
    const chat = known.conversations.find((item) => item.id === chatId);
    return {
      project: project || undefined,
      projectName: project ? project.name : "Unknown project",
      chatTitle: row?.title || "Untitled chat",
      taskTitle: known.tasks.find((task) => task.id === action.taskId)?.title,
      workerTitle: chatId !== action.openChatId ? chat?.title ?? "agent" : undefined,
      agent: modelFromId(chat?.modelId ?? known.modelOf(chatId) ?? null)?.agent,
      unreachable: deleted ? "This chat was deleted."
        : row ? undefined : "This chat is not in this browser's list, so it cannot be opened here.",
    };
  };
}
