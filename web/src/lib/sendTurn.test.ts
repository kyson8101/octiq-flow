import { describe, expect, it, vi } from "vitest";
import { modelFromId } from "./agentProviders";
import type { Workspace } from "./appHelpers";
import { emptyChat, type ChatState } from "./chat";
import type { Conversation } from "./store";
import { deliverTurn, turnTarget, type TargetFacts, type TurnHost, type TurnTarget } from "./sendTurn";

// Importing the real one opens a socket.
vi.mock("./bridge", () => ({ bridge: { invoke: vi.fn(), on: () => () => {} } }));

const MODEL = modelFromId("codex:gpt-5.5") ?? modelFromId("claude")!;

const PROJECT = {
  id: "p2", name: "Second", primary_path: "/second", paths: ["/second/lib"], env: { A: "1" },
} as unknown as Workspace;

const row = (extra: Partial<Conversation> = {}): Conversation => ({
  id: "other", projectId: "p2", title: "The other chat", cwd: "/second/tree", sessionId: "s-9",
  messages: [{ role: "assistant", blocks: [] } as never], modelId: MODEL.id, permission: "auto",
  effort: "high", createdAt: 1, updatedAt: 2, seq: 40, ...extra,
});

const TARGET: TurnTarget = {
  id: "other", project: PROJECT, leadCurrent: null,
  settings: { model: MODEL, access: "auto", effort: "high", lite: false },
};

const TURN = { text: "go on", typed: "go on", images: [], attached: [], turnId: "t1", safetyBlock: "card-1" };

function host(opts: { running?: boolean; onScreen?: boolean; holds?: boolean; held?: Conversation; fail?: Record<string, string> } = {}) {
  const held = "held" in opts ? opts.held : row();
  const states: Record<string, ChatState> = {};
  const running = new Set(opts.running ? ["other"] : []);
  const calls: [string, Record<string, unknown>][] = [];
  const recorded: Conversation[] = [];
  const touched = { own: vi.fn(), catchUp: vi.fn(async () => {}), syncQueue: vi.fn(async () => {}) };
  const it: TurnHost = {
    invoke: async (command, args) => {
      calls.push([command, args]);
      if (opts.fail?.[command]) throw new Error(opts.fail[command]);
    },
    state: (id) => states[id],
    conversation: () => held,
    patch: (id, fn) => { states[id] = fn(states[id] ?? emptyChat()); },
    onScreen: () => !!opts.onScreen,
    holds: () => !!opts.holds,
    own: touched.own,
    catchUp: touched.catchUp,
    remember: () => {},
    switching: () => undefined,
    handoffPending: () => false,
    handoffDone: () => {},
    record: (activity) => { recorded.push(activity); },
    running: (id) => running.has(id),
    setRunning: (id, on) => { if (on) running.add(id); else running.delete(id); },
    sending: new Set(),
    syncQueue: touched.syncQueue,
  };
  return { it, calls, recorded, states, running, ...touched };
}

describe("a turn for a named chat", () => {
  it("a running chat is sent to under its own key, with the card it answers", async () => {
    const h = host({ running: true });
    expect(await deliverTurn(h.it, TARGET, TURN)).toEqual({ ok: true });
    expect(h.calls).toEqual([["chat_send", { key: "chat:other", text: "go on", images: [], turnId: "t1", safetyBlock: "card-1" }]]);
    expect(h.states.other.messages).toHaveLength(1);
    expect(h.syncQueue).toHaveBeenCalledWith("other");
  });

  it("an idle chat this tab never opened is resumed with that chat's settings", async () => {
    const h = host();
    expect(await deliverTurn(h.it, TARGET, TURN)).toEqual({ ok: true });
    expect(h.calls).toEqual([["chat_start", {
      key: "chat:other", cwd: "/second/tree", fallbackCwd: "/second", extraDirs: ["/second/lib"], env: { A: "1" },
      agent: MODEL.agent, model: MODEL.flag || null, access: "auto", effort: "high", lite: false,
      images: [], prompt: "go on", handoff: null, turnId: "t1", safetyBlock: "card-1", resume: "s-9",
    }]]);
    // Its record is left for opening it to read: nothing claims to hold it,
    // and its row keeps the words it had, not this one turn.
    expect(h.own).not.toHaveBeenCalled();
    expect(h.catchUp).not.toHaveBeenCalled();
    expect(h.recorded[0].messages).toEqual(row().messages);
    expect(h.recorded[0]).toMatchObject({ id: "other", projectId: "p2", title: "The other chat", cwd: "/second/tree", seq: 40 });
  });

  it("a chat on screen that is not held is read before the turn", async () => {
    const h = host({ onScreen: true });
    await deliverTurn(h.it, TARGET, TURN);
    expect(h.catchUp).toHaveBeenCalledWith("other", 40);
    expect(h.own).not.toHaveBeenCalled();
  });

  it("a brand-new chat is ours from here, and its row carries the turn", async () => {
    const h = host({ held: undefined });
    await deliverTurn(h.it, TARGET, TURN);
    expect(h.own).toHaveBeenCalledWith("other");
    expect(h.recorded[0].messages).toHaveLength(1);
    expect(h.recorded[0].title).toBe("go on");
  });

  it("a refused send says why, marks the turn and leaves the chat not running", async () => {
    const h = host({ fail: { chat_start: "the folder was removed" } });
    expect(await deliverTurn(h.it, TARGET, TURN)).toEqual({ ok: false, reason: "the folder was removed" });
    expect(h.states.other.messages[0]).toMatchObject({ delivery: "unknown", queueError: "the folder was removed" });
    expect(h.running.has("other")).toBe(false);
    expect(h.syncQueue).toHaveBeenCalled();
  });

  it("a failed send to a running chat does not start a second one", async () => {
    const h = host({ running: true, fail: { chat_send: "connection closed" } });
    expect(await deliverTurn(h.it, TARGET, TURN)).toEqual({ ok: false, reason: "connection closed" });
    expect(h.calls.map(([command]) => command)).toEqual(["chat_send"]);
    expect(h.running.has("other")).toBe(true);
  });

  it("a lead thread whose lead has moved is not sent to", async () => {
    const h = host();
    const result = await deliverTurn(h.it, { ...TARGET, leadCurrent: () => false }, TURN);
    expect(result.ok).toBe(false);
    expect(h.calls).toEqual([]);
  });
});

describe("the settings a named chat is sent with", () => {
  const facts = (extra: Partial<TargetFacts> = {}): TargetFacts => ({
    conversation: row(), meta: undefined, stateCwd: undefined, projects: [PROJECT],
    worker: false, completing: false, deleted: false, lite: true, open: null, leadToken: () => null, ...extra,
  });

  it("are the chat's own record", () => {
    const answer = turnTarget("other", facts());
    expect(answer).toMatchObject({ ok: true, target: { id: "other", project: PROJECT, settings: { model: MODEL, access: "auto", effort: "high", lite: true } } });
  });

  it("are the pickers for the chat on screen", () => {
    const open = { model: MODEL, access: "read" as const, effort: "low" as const, lite: false };
    expect(turnTarget("other", facts({ open }))).toMatchObject({ ok: true, target: { settings: open } });
  });

  it("are never guessed: each gap refuses with a reason", () => {
    for (const gap of [
      facts({ conversation: undefined }),
      facts({ conversation: row({ modelId: undefined }) }),
      facts({ conversation: row({ cwd: undefined }) }),
      facts({ projects: [] }),
      facts({ worker: true }),
      facts({ completing: true }),
      facts({ deleted: true }),
      facts({ conversation: row({ leadOf: "agent-1" } as Partial<Conversation>) }),
    ]) {
      const answer = turnTarget("other", gap);
      expect(answer.ok).toBe(false);
      if (!answer.ok) expect(answer.reason).not.toBe("");
    }
  });
});
