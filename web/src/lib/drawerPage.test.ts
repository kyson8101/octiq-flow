import { describe, expect, it, vi } from "vitest";
import { modelFromId } from "./agentProviders";
import type { Workspace } from "./appHelpers";
import { emptyChat, type ChatState } from "./chat";
import { makeDrawerAbout, makeDrawerHandlers, type DrawerPage } from "./drawerPage";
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

function page(facts: Partial<TargetFacts> = {}) {
  const calls: [string, Record<string, unknown>][] = [];
  const states: Record<string, ChatState> = {};
  const host: TurnHost = {
    invoke: async (command, args) => { calls.push([command, args]); },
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
      conversation: ROW, meta: undefined, stateCwd: undefined, projects: [PROJECT], worker: false,
      completing: false, deleted: false, lite: false, open: null, leadToken: () => null, ...facts,
    }),
    setAsks: (update: (before: typeof lists.asks) => typeof lists.asks) => { lists.asks = update(lists.asks); },
  } as unknown as DrawerPage;
  return { handlers: makeDrawerHandlers({ current }), calls, lists };
}

describe("a turn a drawer card sends", () => {
  it("starts the card's own chat, never opened here, at that chat's settings", async () => {
    const h = page();
    await h.handlers.continueTurn("other", "go on", { safetyBlock: "card-1" });
    expect(h.calls).toHaveLength(1);
    const [command, args] = h.calls[0];
    expect(command).toBe("chat_start");
    expect(args).toMatchObject({
      key: "chat:other", cwd: "/second/tree", agent: THEIRS.agent, access: "auto", effort: "high",
      prompt: "go on", resume: "s-9", safetyBlock: "card-1",
    });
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
