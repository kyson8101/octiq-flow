import { describe, expect, it } from "vitest";

import recorded from "./__fixtures__/task-list.jsonl?raw";
import { emptyChat, reduceChat, type Block, type ChatState, type Message } from "./chat";
import { readCodexEvent } from "./codexEvents";
import { stepsOf, taskLists, turnSteps } from "./stepList";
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
    expect(turnSteps(blocks)).toEqual({ id: "second", steps: THREE });
    expect(turnSteps([call("x", "Bash", { command: "ls" })])).toBeUndefined();
  });

  it("does not take the fence written after it into a call card", () => {
    const blocks: Block[] = [todos("a"), { kind: "text", text: "```\nnote\n```" }];
    expect(groupRows(blocks, (tool) => tool.id === "a").map((row) => row.kind)).toEqual(["block", "block"]);
  });
});

// Shapes as `claude -p` 2.1.337 sends them (`__fixtures__/task-list.jsonl`).
const create = (id: string, task: string, subject: string): Tool => ({
  ...call(id, "TaskCreate", { subject, description: subject }),
  result: `Task #${task} created successfully: ${subject}`,
});
const update = (id: string, taskId: string, status: string): Tool => call(id, "TaskUpdate", { taskId, status });
const turn = (id: string, ...blocks: Block[]): Message => ({ id, role: "assistant", blocks, streaming: false });

describe("Claude's task list", () => {
  it("reads the recorded stream: created, moved on, deleted, and an update of nothing", () => {
    const state = recorded.split("\n").filter(Boolean)
      .reduce<ChatState>((chat, line) => reduceChat(chat, JSON.parse(line)), emptyChat());
    const blocks = state.messages.flatMap((m) => m.blocks);
    const card = turnSteps(blocks, taskLists(state.messages));
    expect(card?.steps).toEqual([{ title: "Read the code", state: "done" }, { title: "Build the card", state: "active" }]);
    // The card stands at the delete: the update of #99 after it changed nothing.
    const updates = blocks.filter((b) => b.kind === "tool" && b.name === "TaskUpdate") as Tool[];
    expect(card?.id).toBe(updates[2].id);
  });

  it("lives across turns, and each turn draws the list as it left it", () => {
    const messages = [
      turn("m1", create("c1", "1", "Read"), create("c2", "2", "Build")),
      turn("m2", update("u1", "1", "completed"), update("u2", "2", "in_progress")),
    ];
    const lists = taskLists(messages);
    expect(turnSteps(messages[0].blocks, lists)).toEqual({ id: "c2", steps: [{ title: "Read", state: "pending" }, { title: "Build", state: "pending" }] });
    expect(turnSteps(messages[1].blocks, lists)).toEqual({ id: "u2", steps: [{ title: "Read", state: "done" }, { title: "Build", state: "active" }] });
  });

  it("ignores an update of an item it never saw made", () => {
    const messages = [turn("m1", update("u1", "4", "completed"))];
    expect(turnSteps(messages[0].blocks, taskLists(messages))).toBeUndefined();
  });

  it("draws no card once the last item is deleted", () => {
    const messages = [turn("m1", create("c1", "1", "Read"), update("u1", "1", "deleted"))];
    expect(turnSteps(messages[0].blocks, taskLists(messages))).toBeUndefined();
  });

  it("starts over when the ids do, and keeps a subagent's list out", () => {
    const messages = [
      turn("m1", create("c1", "1", "Old"), create("c2", "2", "Older")),
      { ...turn("m2", create("s1", "3", "Theirs")), parent: "toolu_agent" },
      turn("m3", create("c3", "1", "New")),
    ];
    expect(taskLists(messages).get("c3")).toEqual([{ title: "New", state: "pending" }]);
    expect(taskLists(messages).has("s1")).toBe(false);
  });

  it("keeps a fence written after the card out of the call", () => {
    const blocks: Block[] = [create("c1", "1", "Read"), { kind: "text", text: "```\nnote\n```" }];
    expect(groupRows(blocks, (tool) => tool.id === "c1").map((row) => row.kind)).toEqual(["block", "block"]);
  });
});
