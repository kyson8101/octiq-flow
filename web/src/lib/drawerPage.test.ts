import { describe, expect, it, vi } from "vitest";
import { modelFromId } from "./agentProviders";
import type { Workspace } from "./appHelpers";
import { emptyChat, type ChatState } from "./chat";
import { inactiveRows, makeDrawerAbout, makeDrawerHandlers, type DrawerPage } from "./drawerPage";
import type { PendingAction } from "./pendingActions";
import type { TargetFacts, TurnHost } from "./sendTurn";
import type { Conversation } from "./store";

// Importing the real one opens a socket.
vi.mock("./bridge", () => ({ bridge: { invoke: vi.fn(), on: () => () => {} } }));

const THEIRS = modelFromId("codex:gpt-5.5") ?? modelFromId("claude")!;
const PROJECT = { id: "p2", name: "Second", primary_path: "/second", paths: [], env: {} } as unknown as Workspace;
const ROW: Conversation = {
  id: "other", projectId: "p2", title: "The other chat", cwd: "/second/tree", sessionId: "s-9",
  messages: [], modelId: THEIRS.id, permission: "auto", effort: "high", createdAt: 1, updatedAt: 2, seq: 4,
};

function page(facts: Partial<TargetFacts> = {}, fail: Record<string, string> = {}) {
  const calls: [string, Record<string, unknown>][] = [];
  const states: Record<string, ChatState> = {};
  const host: TurnHost = {
    invoke: async (command, args) => {
      calls.push([command, args]);
      if (fail[command]) throw new Error(fail[command]);
    },
    state: (id) => states[id],
    conversation: () => ROW,
    patch: (id, fn) => { states[id] = fn(states[id] ?? emptyChat()); },
    onScreen: () => false,
    holds: () => false,
    own: () => {},
    catchUp: async () => {},
    remember: () => {},
    switching: () => undefined,
    handoffPending: () => false,
    handoffDone: () => {},
    record: () => {},
    running: () => false,
    setRunning: () => {},
    sending: new Set(),
    syncQueue: async () => {},
  };
  const lists = { asks: { worker: [{ id: "a1" }, { id: "a2" }] } as Record<string, { id: string }[]> };
  const current = {
    turnHost: () => host,
    turnId: () => "t1",
    facts: () => ({
      conversation: ROW, projects: [PROJECT], worker: false,
      completing: false, deleted: false, open: null, leadToken: () => null, ...facts,
    }),
    setAsks: (update: (before: typeof lists.asks) => typeof lists.asks) => { lists.asks = update(lists.asks); },
  } as unknown as DrawerPage;
  return { handlers: makeDrawerHandlers({ current }), calls, lists };
}

describe("a turn a drawer card sends", () => {
  it("names the card's own chat and leaves what it runs as to the host", async () => {
    const h = page();
    await h.handlers.continueTurn("other", "go on", { safetyBlock: "card-1" });
    expect(h.calls).toEqual([["chat_start_recorded", {
      key: "chat:other", prompt: "go on", turnId: "t1", safetyBlock: "card-1",
    }]]);
  });

  it("hands a refusal about the card back to the card", async () => {
    const h = page({}, { chat_start_recorded: "This safety card is already being answered, so nothing was sent." });
    await expect(h.handlers.continueTurn("other", "go on", { safetyBlock: "card-1" }))
      .rejects.toThrow("already being answered");
  });

  it("says why, and sends nothing, when that chat cannot take it", async () => {
    const h = page({ completing: true });
    await expect(h.handlers.continueTurn("other", "go on")).rejects.toThrow(/complet/i);
    expect(h.calls).toEqual([]);
  });
});

describe("a card answered in the drawer", () => {
  it("leaves the list of the chat that asked, and only that one request", () => {
    const h = page();
    h.handlers.permissionAnswered("worker", "a1");
    expect(h.lists.asks).toEqual({ worker: [{ id: "a2" }] });
  });
});

describe("where a listed action is from", () => {
  const about = makeDrawerAbout({
    conversations: [ROW, { ...ROW, id: "worker", title: "The reviewer" }],
    projects: [PROJECT],
    tasks: [{ id: "t1", title: "Review it" } as never],
    modelOf: () => undefined,
    deleted: (id) => id === "binned",
  });
  const action = (extra: Partial<PendingAction>): PendingAction => ({
    key: "permission:a1", kind: "permission", rowId: "r", openChatId: "other", surface: "chat", ...extra,
  });

  it("names the project, the chat, and a worker's task", () => {
    expect(about(action({ chatId: "worker", taskId: "t1" }))).toMatchObject({
      projectName: "Second", chatTitle: "The other chat", taskTitle: "Review it",
      workerTitle: "The reviewer", agent: THEIRS.agent, unreachable: undefined,
    });
    expect(about(action({})).workerTitle).toBeUndefined();
  });

  it("says when its chat cannot be opened", () => {
    expect(about(action({ openChatId: "binned" })).unreachable).toMatch(/deleted/);
    expect(about(action({ openChatId: "elsewhere" }))).toMatchObject({
      chatTitle: "Untitled chat", unreachable: expect.stringMatching(/not in this browser's list/),
    });
  });
});

describe("the chats the drawer leaves out", () => {
  const listed = (rowId: string, extra: Partial<PendingAction> = {}): PendingAction =>
    ({ key: `permission:${rowId}`, kind: "permission", rowId, openChatId: rowId, surface: "chat", ...extra });
  const rows = (over: Partial<Conversation>) => [{ ...ROW, id: "a", ...over }];

  it("are done until something happens in them again", () => {
    const actions = [listed("a", { chatId: "worker" })];
    expect(inactiveRows(actions, rows({ updatedAt: 5 }), () => false)).toEqual([]);
    expect(inactiveRows(actions, rows({ updatedAt: 5, doneAt: 5 }), () => false)).toEqual(["a"]);
    expect(inactiveRows(actions, rows({ updatedAt: 6, doneAt: 5 }), () => false)).toEqual([]);
  });

  it("are deleted ones, but never one this page has not heard of", () => {
    expect(inactiveRows([listed("trashed"), listed("unknown")], [], (id) => id === "trashed")).toEqual(["trashed"]);
  });
});
