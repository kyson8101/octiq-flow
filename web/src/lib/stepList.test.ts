import { describe, expect, it } from "vitest";

import recorded from "./__fixtures__/task-list.jsonl?raw";
import { emptyChat, reduceChat, type Block, type ChatState, type Message } from "./chat";
import { readCodexEvent } from "./codexEvents";
import { cardInTurn, followingSteps, stepsOf, taskLists, turnSteps } from "./stepList";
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

describe("the card that follows the bottom", () => {
  const list = (id: string, ...states: string[]) => call(id, "TodoWrite", {
    todos: states.map((status, i) => ({ content: `Step ${i + 1}`, status })),
  });
  const open = (id: string) => list(id, "completed", "in_progress");
  const closed = (id: string) => list(id, "completed", "completed");
  const follows = (messages: Message[]) => followingSteps(messages, taskLists(messages))?.id;
  const inTurn = (messages: Message[], at: number) =>
    cardInTurn(messages[at].blocks, taskLists(messages), messages[at].speaker)?.id;
  const later = turn("later", { kind: "text", text: "A worker reported." });

  it("is the newest unfinished list, whatever follows it, and is not drawn at its call", () => {
    const messages = [turn("m1", open("a")), { ...later, id: "u", role: "user" as const }, later];
    expect(follows(messages)).toBe("a");
    expect(inTurn(messages, 0)).toBeUndefined();
  });

  it("is replaced by a newer list, and the older unfinished one is not drawn", () => {
    const messages = [turn("m1", open("a")), turn("m2", open("b")), later];
    expect(follows(messages)).toBe("b");
    expect(inTurn(messages, 0)).toBeUndefined();
    expect(inTurn(messages, 1)).toBeUndefined();
  });

  it("stands at the turn that finished it, and an older list never comes back", () => {
    const messages = [turn("m1", open("a")), turn("m2", closed("b")), later];
    expect(follows(messages)).toBeUndefined();
    expect(inTurn(messages, 0)).toBeUndefined();
    expect(inTurn(messages, 1)).toBe("b");
  });

  it("follows again when a later list reopens the work, leaving the finished card where it was", () => {
    const messages = [turn("m1", closed("a")), turn("m2", open("b"))];
    expect(follows(messages)).toBe("b");
    expect(inTurn(messages, 0)).toBe("a");
  });

  it("is gone when its last item is deleted or the list is written empty", () => {
    const deleted = [turn("m1", create("c1", "1", "Read")), turn("m2", update("u1", "1", "deleted"))];
    expect(follows(deleted)).toBeUndefined();
    expect(inTurn(deleted, 0)).toBeUndefined();
    const emptied = [turn("m1", open("a")), turn("m2", list("b"))];
    expect(follows(emptied)).toBeUndefined();
    expect(inTurn(emptied, 0)).toBeUndefined();
  });

  it("keeps its place over a call that wrote no list", () => {
    const messages = [
      turn("m1", open("a")),
      turn("m2", call("s", "mcp__octiq__task_status", { objective: "x" }), call("x", "TodoWrite", { todos: [{}] }),
        { ...list("e"), state: "error" }, call("y", "Bash", { command: "ls" })),
    ];
    expect(follows(messages)).toBe("a");
  });

  it("is the main conversation's, not a subagent's or another seat's", () => {
    const messages = [
      turn("m1", open("a")),
      { ...turn("m2", open("sub")), parent: "toolu_agent" },
      { ...turn("m3", open("seat")), speaker: { id: "s", name: "Seat", agent: "claude" } },
    ];
    expect(follows(messages)).toBe("a");
    // A seat's own turn is outside the rule.
    expect(inTurn(messages, 2)).toBe("seat");
  });

  it("leaves every card at its call in a past window", () => {
    const messages = [turn("m1", open("a"))];
    expect(cardInTurn(messages[0].blocks, taskLists(messages), undefined, true)?.id).toBe("a");
  });
});
