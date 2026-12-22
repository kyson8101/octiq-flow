// Which card answers each action in the drawer, out of the page's own lists.
//
// The list of actions is `pendingReading`'s and nothing here adds to it,
// drops from it or reorders it: this only finds what draws one. An action
// whose card the page does not hold is `null`, and the drawer says so rather
// than drawing a shorter list.
import type { Ask } from "../components/PermissionAsk";
import type { SafetyBlockNotice } from "../components/SafetyBlock";
import type { AccessRequest } from "./accessRequest";
import { keyFor } from "./appHelpers";
import type { Handover } from "./handover";
import type { OrchestrationSnapshot } from "./orchestration";
import type { PendingAction } from "./pendingActions";
import type { Question } from "./question";
import { batchesOf, type Batch } from "./questionBlock";
import { runWaits } from "./runWaits";
import type { CleanupCard } from "./workspaceCleanup";

export type CardSources = {
  orchestration: OrchestrationSnapshot;
  asks: Readonly<Record<string, readonly Ask[] | undefined>>;
  safetyBlocks: Readonly<Record<string, readonly SafetyBlockNotice[] | undefined>>;
  accessRequests: Readonly<Record<string, readonly AccessRequest[] | undefined>>;
  cleanupRequests: Readonly<Record<string, readonly CleanupCard[] | undefined>>;
  questions: Readonly<Record<string, readonly Question[] | undefined>>;
  handovers: readonly Handover[];
};

export type DrawerCard =
  | { kind: "permission"; chatId: string; ask: Ask }
  | { kind: "access"; chatId: string; request: AccessRequest }
  | { kind: "safety"; chatId: string; block: SafetyBlockNotice }
  | { kind: "cleanup"; chatId: string; card: CleanupCard }
  | { kind: "questions"; chatId: string; batch: Batch }
  | { kind: "handover"; chatId: string; handover: Handover }
  /** A gate or a failure the ledger alone holds, drawn by its wait key. */
  | { kind: "run"; chatId: string; chatKey: string; snapshot: OrchestrationSnapshot };

export function drawerCard(action: PendingAction, sources: CardSources): DrawerCard | null {
  const chatId = action.chatId ?? action.openChatId;
  if (action.surface === "run") {
    const chatKey = keyFor(action.openChatId);
    const run = sources.orchestration.runs.find((item) => item.id === action.runId && item.coordinatorChatKey === chatKey);
    const drawn = run && runWaits(sources.orchestration, run).person.some((wait) => wait.key === action.key);
    return drawn ? { kind: "run", chatId, chatKey, snapshot: sources.orchestration } : null;
  }
  if (action.cardMissing) return null;
  const at = action.key.indexOf(":");
  const prefix = action.key.slice(0, at);
  const identity = action.key.slice(at + 1);
  const held = <T extends { id: string }>(list: readonly T[] | undefined) => list?.find((item) => item.id === identity);
  switch (prefix) {
    case "permission": {
      const ask = held(sources.asks[chatId]);
      return ask ? { kind: "permission", chatId, ask } : null;
    }
    case "access": {
      const request = held(sources.accessRequests[chatId]);
      return request ? { kind: "access", chatId, request } : null;
    }
    case "safety": {
      const block = held(sources.safetyBlocks[chatId]);
      return block ? { kind: "safety", chatId, block } : null;
    }
    case "cleanup": {
      const card = held(sources.cleanupRequests[chatId]);
      return card ? { kind: "cleanup", chatId, card } : null;
    }
    case "question":
    case "delivery": {
      const batch = batchesOf(sources.questions[chatId] ?? []).find((item) => item.key === identity);
      return batch ? { kind: "questions", chatId, batch } : null;
    }
    case "handover": {
      const handover = sources.handovers.find((item) => item.id === identity);
      return handover ? { kind: "handover", chatId, handover } : null;
    }
    default:
      return null;
  }
}

/** The kept drafts whose action is no longer listed (`lib/inDrawer`). */
export function staleDrafts(kept: Iterable<string>, actions: readonly PendingAction[]): string[] {
  const listed = new Set(actions.flatMap((action) => [
    `value:${action.key}`, `reopening:${action.key}`,
    ...(action.taskId ? [`spec:${action.taskId}`] : []),
    `questions:${action.key.slice(action.key.indexOf(":") + 1)}`,
  ]));
  return [...kept].filter((key) => !listed.has(key));
}

/** The cards that are not where they were: new in the list, or with other
 *  cards above them than before. A press that lands on one of these a moment
 *  after it moved was aimed at something else. */
export function shifted(before: readonly string[], after: readonly string[]): string[] {
  return after.filter((key, index) => {
    const was = before.indexOf(key);
    return was !== index || before.slice(0, was).some((above, i) => after[i] !== above);
  });
}
