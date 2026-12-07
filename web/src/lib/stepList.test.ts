import { describe, expect, it } from "vitest";

import type { Block } from "./chat";
import { readCodexEvent } from "./codexEvents";
import { newestStepCall, stepsOf } from "./stepList";
import { groupRows, type Tool } from "./toolGroups";

const call = (id: string, name: string, args: unknown, state: Tool["state"] = "done"): Tool =>
  ({ kind: "tool", id, name, argsJson: "", args, state });

const todos = (id: string) => call(id, "TodoWrite", {
  todos: [{ content: "Read", status: "completed" }, { content: "Build", status: "in_progress" }, { content: "Ship", status: "pending" }],
});

const THREE = [{ title: "Read", state: "done" }, { title: "Build", state: "active" }, { title: "Ship", state: "pending" }];

describe("a call's step list", () => {
  it("reads Claude's TodoWrite", () => {
    expect(stepsOf(todos("a"))).toEqual(THREE);
  });

  it("reads OctiqFlow's task_status under any provider's name for it", () => {
    const args = { objective: "x", steps: [{ title: "Read", state: "done" }, { title: "Build", state: "active" }, { title: "Ship", state: "pending" }] };
    expect(stepsOf(call("a", "mcp__octiq__task_status", args))).toEqual(THREE);
    expect(stepsOf(call("b", "task_status", args))).toEqual(THREE);
  });

  it("reads Codex's todo_list, off the stream", () => {
    const read = readCodexEvent({ type: "item.completed", item: { type: "todo_list", id: "plan-1", items: [
      { text: "Read", status: "completed" }, { text: "Build", status: "in_progress" }, { text: "Ship", status: "pending" },
    ] } });
    expect(read).toMatchObject({ kind: "tool", name: "todo_list", state: "done" });
    expect(stepsOf({ ...(read as Tool), argsJson: "" })).toEqual(THREE);
    // `codex exec --json` says only whether each is completed.
    expect(stepsOf(call("c", "todo_list", { items: [{ text: "Read", completed: true }, { text: "Ship", completed: false }] })))
      .toEqual([{ title: "Read", state: "done" }, { title: "Ship", state: "pending" }]);
  });

  it("draws nothing for a refused update, an empty list or another call", () => {
    expect(stepsOf({ ...todos("a"), state: "error" })).toBeNull();
    expect(stepsOf(call("b", "TodoWrite", { todos: [] }))).toBeNull();
    expect(stepsOf(call("c", "Bash", { command: "ls" }))).toBeNull();
  });
});

describe("the newest step list of a turn", () => {
  it("is the last one, so earlier versions stay folded", () => {
    const blocks: Block[] = [todos("first"), call("x", "Bash", { command: "ls" }), todos("second"), call("y", "Bash", { command: "ls" })];
    expect(newestStepCall(blocks)).toBe("second");
    expect(newestStepCall([call("x", "Bash", { command: "ls" })])).toBeUndefined();
  });

  it("does not take the fence written after it into a call card", () => {
    const blocks: Block[] = [todos("a"), { kind: "text", text: "```\nnote\n```" }];
    expect(groupRows(blocks, (tool) => tool.id === "a").map((row) => row.kind)).toEqual(["block", "block"]);
  });
});
