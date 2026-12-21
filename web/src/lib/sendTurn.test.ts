import { describe, expect, it, vi } from "vitest";
import { modelFromId } from "./agentProviders";
import type { Workspace } from "./appHelpers";
import { emptyChat, reduceChat, type ChatState } from "./chat";
import type { Conversation } from "./store";
import { deliverTurn, SERVER_TOO_OLD, turnTarget, type TargetFacts, type TurnHost, type TurnTarget } from "./sendTurn";
import { STARTED_ELSEWHERE } from "./startOrSend";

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

/** A chat this page is not showing: nothing of it is set here. */
const ELSEWHERE: TurnTarget = { ...TARGET, settings: null };

const TURN = { text: "go on", typed: "go on", images: [], attached: [], turnId: "t1", safetyBlock: "card-1" };

function host(opts: { running?: boolean; onScreen?: boolean; holds?: boolean; held?: Conversation; fail?: Record<string, string> } = {}) {
  const held = "held" in opts ? opts.held : row();
  const states: Record<string, ChatState> = {};
  const running = new Set(opts.running ? ["other"] : []);
  const calls: [string, Record<string, unknown>][] = [];
  const recorded: Conversation[] = [];
  const remember = vi.fn();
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
    remember,
    switching: () => undefined,
    handoffPending: () => false,
    handoffDone: () => {},
    record: (activity) => { recorded.push(activity); },
    running: (id) => running.has(id),
    setRunning: (id, on) => { if (on) running.add(id); else running.delete(id); },
    sending: new Set(),
    syncQueue: touched.syncQueue,
  };
  return { it, calls, recorded, remember, states, running, ...touched };
}

describe("a turn for a named chat", () => {
  it("a send after a change of provider records no session the old agent reported late", async () => {
    const h = host({ holds: true, held: row({ sessionId: undefined, modelId: "codex:default" }) });
    h.states.other = reduceChat(emptyChat(), { type: "system", subtype: "init", session_id: "claude-late" });
    h.it.handoffPending = () => true;
    const codex = modelFromId("codex:default")!;
    await deliverTurn(h.it, { ...TARGET, settings: { ...TARGET.settings!, model: codex } }, TURN);
    expect(h.recorded[0]).toMatchObject({ modelId: "codex:default", sessionId: undefined });
  });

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

describe("a turn to a chat that is not on screen", () => {
  it("names the chat and the words, and writes nothing of its settings", async () => {
    const h = host();
    expect(await deliverTurn(h.it, ELSEWHERE, TURN)).toEqual({ ok: true });
    expect(h.calls).toEqual([["chat_start_recorded", {
      key: "chat:other", prompt: "go on", turnId: "t1", safetyBlock: "card-1",
    }]]);
    expect(h.recorded).toEqual([]);
    expect(h.remember).not.toHaveBeenCalled();
    expect(h.states.other.messages).toHaveLength(1);
    expect(h.running.has("other")).toBe(true);
  });

  it("a running one is sent to, still with no row written", async () => {
    const h = host({ running: true });
    expect(await deliverTurn(h.it, ELSEWHERE, TURN)).toEqual({ ok: true });
    expect(h.calls.map(([command]) => command)).toEqual(["chat_send"]);
    expect(h.recorded).toEqual([]);
  });

  it("an older server refuses, and the words are Not sent", async () => {
    const h = host({ fail: { chat_start_recorded: "'chat_start_recorded' is not available on this backend" } });
    expect(await deliverTurn(h.it, ELSEWHERE, TURN)).toEqual({ ok: false, reason: SERVER_TOO_OLD });
    expect(h.calls.map(([command]) => command)).toEqual(["chat_start_recorded"]);
    expect(h.states.other.messages[0]).toMatchObject({ delivery: "failed", hostFailed: true });
    expect(h.running.has("other")).toBe(false);
  });

  it("the host's refusal from its records is Not sent, in its own words", async () => {
    const why = "The server has no record of this chat's access level. Open the chat to answer.";
    const h = host({ fail: { chat_start_recorded: why } });
    expect(await deliverTurn(h.it, ELSEWHERE, TURN)).toEqual({ ok: false, reason: why });
    expect(h.states.other.messages[0]).toMatchObject({ delivery: "failed", queueError: why });
  });
});

describe("a turn for a safety card the host already has an answer for", () => {
  it.each([
    "This safety card was already answered, so nothing was sent.",
    "This safety card is already being answered, so nothing was sent.",
  ])("leaves no message to restore or send again: %s", async (why) => {
    const h = host({ fail: { chat_start_recorded: why } });
    expect(await deliverTurn(h.it, ELSEWHERE, TURN)).toEqual({ ok: false, reason: why });
    expect(h.states.other.messages).toEqual([]);
    expect(h.states.other.busy).toBe(false);
    expect(h.running.has("other")).toBe(false);
  });

  it("leaves a running chat running", async () => {
    const h = host({ running: true, fail: { chat_send: "This safety card was already answered, so nothing was sent." } });
    await deliverTurn(h.it, TARGET, TURN);
    expect(h.states.other.messages).toEqual([]);
    expect(h.states.other.busy).toBe(true);
    expect(h.running.has("other")).toBe(true);
  });
});

describe("a start the host keeps refusing", () => {
  it("ends as a restorable failure with nothing left busy", async () => {
    vi.useFakeTimers();
    try {
      const h = host({ fail: { chat_start: "the agent is already running", chat_send: "no such chat" } });
      const sent = deliverTurn(h.it, TARGET, TURN);
      await vi.runAllTimersAsync();
      expect(await sent).toEqual({ ok: false, reason: STARTED_ELSEWHERE });
      expect(h.states.other.messages[0]).toMatchObject({ delivery: "failed", queueLost: true, hostFailed: true });
      expect(h.states.other.busy).toBe(false);
      expect(h.running.has("other")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("whether this page can send to a named chat", () => {
  const facts = (extra: Partial<TargetFacts> = {}): TargetFacts => ({
    conversation: row(), projects: [PROJECT],
    worker: false, completing: false, deleted: false, open: null, leadToken: () => null, ...extra,
  });

  it("says nothing of what a chat not on screen runs as, however its row reads", () => {
    for (const held of [row({ permission: "full" }), row({ modelId: undefined, cwd: undefined })]) {
      expect(turnTarget("other", facts({ conversation: held })))
        .toMatchObject({ ok: true, target: { id: "other", project: PROJECT, settings: null } });
    }
  });

  it("carries the pickers for the chat on screen", () => {
    const open = { model: MODEL, access: "read" as const, effort: "low" as const, lite: false };
    expect(turnTarget("other", facts({ open }))).toMatchObject({ ok: true, target: { settings: open } });
  });

  it("refuses with a reason what it cannot send at all", () => {
    for (const gap of [
      facts({ conversation: undefined }),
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
