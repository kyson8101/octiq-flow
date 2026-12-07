import { describe, expect, it } from "vitest";

import type { BackgroundTask } from "./background";
import type { Block } from "./chat";
import { callLabel, liveDoing, workingSurface } from "./liveRow";
import type { Tool } from "./toolGroups";

const call = (id: string, name: string, args: unknown, state: Tool["state"] = "done"): Tool =>
  ({ kind: "tool", id, name, argsJson: "", args, state });
const agent: BackgroundTask = { id: "t", toolUseId: "toolu_agent", label: "Review the diff", kind: "local_agent", startedAt: 1000 };

const doing = (over: Partial<Parameters<typeof liveDoing>[0]> = {}) =>
  liveDoing({ background: [], jobs: [], now: 5000, blocks: [], ...over });

const ran = call("a", "Bash", { command: "pnpm test", description: "Run the web tests" });
const running = call("b", "Read", { file_path: "/repo/src/chat.ts" }, "running");

describe("what the live row says", () => {
  it("names work left running over the call in flight, and counts the rest", () => {
    expect(doing({ background: [agent], blocks: [running] }))
      .toMatchObject({ label: "Review the diff", callId: "toolu_agent" });
    expect(doing({ background: [agent, { ...agent, id: "u", label: "later", startedAt: 2000 }] }).label)
      .toBe("Review the diff +1");
  });

  it("names the call in flight even when a later one already answered", () => {
    expect(doing({ blocks: [running, ran] })).toMatchObject({ label: "read chat.ts", callId: "b" });
  });

  it("names the newest call until the agent says or thinks something after it", () => {
    expect(doing({ blocks: [ran] })).toMatchObject({ label: "Run the web tests", callId: "a" });
    expect(doing({ blocks: [ran, { kind: "text", text: "Done." } as Block] }).label).toBe("working…");
    expect(doing({ blocks: [ran], thinking: true })).toEqual({ label: "thinking…", job: null });
  });

  it("says a state the agent reported over a finished call", () => {
    expect(doing({ blocks: [ran], activity: "Retrying…" })).toEqual({ label: "Retrying…", job: null });
  });

  it("does not name the step list as an operation", () => {
    expect(doing({ blocks: [call("s", "TodoWrite", { todos: [{ content: "x", status: "pending" }] })] }))
      .toEqual({ label: "working…", job: null });
  });

  it("names a call by its first command line when the caller gave no words", () => {
    expect(callLabel(call("c", "Bash", { command: "git status\ngit diff" }))).toBe("git status");
  });
});

describe("the one place a running turn says so", () => {
  it("is its row while that is on screen, else the composer's line", () => {
    expect(workingSurface(true, true)).toBe("row");
    expect(workingSurface(true, false)).toBe("composer");
    // No row (waiting, compacting, an earlier window): the composer keeps it.
    expect(workingSurface(false, true)).toBe("composer");
  });
});
