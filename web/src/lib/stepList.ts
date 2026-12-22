// The step list a call carried, whichever provider made the call.
//
// Three calls write a list whole: Claude's `TodoWrite`, OctiqFlow's own
// `task_status`, and Codex's `todo_list` item. Claude's `TaskCreate` and
// `TaskUpdate` build one list call by call, so that one is folded from the
// chat (`taskLists`). Only the newest list of a turn is drawn, as a checklist;
// every earlier one is an ordinary call and folds with the run around it.
//
// Where it is drawn: the chat's newest list is the last thing in the transcript
// while a step is left (`followingSteps`), and every other card stands at the
// call that wrote it, once that list is finished (`cardInTurn`).
import type { Block, Message } from "./chat";

export type Step = { title: string; state: "done" | "active" | "pending" };

type Tool = Extract<Block, { kind: "tool" }>;

const bag = (value: unknown): Record<string, unknown> =>
  value && typeof value === "object" ? (value as Record<string, unknown>) : {};

function stateOf(status: unknown, completed?: unknown): Step["state"] {
  if (status === "completed" || status === "done" || completed === true) return "done";
  if (status === "in_progress" || status === "inProgress" || status === "active") return "active";
  return "pending";
}

/** The list a call wrote, or `null` for any other call, an empty list, and a
 *  call that failed (its list was never taken). */
export function stepsOf(tool: Tool): Step[] | null {
  const steps = writtenList(tool);
  return steps?.length ? steps : null;
}

/** Like `stepsOf`, but a call that wrote an empty list says so (`[]`). */
function writtenList(tool: Tool): Step[] | null {
  if (tool.state === "error" || tool.state === "stopped") return null;
  const name = tool.name.toLowerCase();
  const args = bag(tool.args);
  const [list, label] =
    name === "todowrite" ? [args.todos, "content"]
      : /(^|__)task_status$/.test(name) ? [args.steps, "title"]
        : name === "todo_list" ? [args.items, "text"]
          : [null, ""];
  if (!Array.isArray(list)) return null;
  const steps = list.flatMap((entry): Step[] => {
    const step = bag(entry);
    const title = step[label];
    return typeof title === "string" && title.trim()
      ? [{ title: title.trim(), state: stateOf(step.status ?? step.state, step.completed) }]
      : [];
  });
  // Entries with no title are a list we cannot read, not a cleared one.
  return steps.length || !list.length ? steps : null;
}

export const isTaskCall = (tool: Tool): boolean => /^task(create|update)$/i.test(tool.name);

/** Take one settled call into the list. False when it changed no list: a
 *  create with no id yet, or an update of an item this chat does not hold (it
 *  was made before the messages that are loaded). */
function takeTask(items: Map<string, Step>, tool: Tool): boolean {
  const args = bag(tool.args);
  const said = typeof args.subject === "string" ? args.subject.trim() : "";
  if (tool.name.toLowerCase() === "taskcreate") {
    const id = bag(bag(tool.details).task).id ?? /^Task #(\S+) created/.exec(tool.result ?? "")?.[1];
    if (typeof id !== "string" || !said) return false;
    // Ids are never reused within one list. One seen again is a new session
    // counting from the start, and the old list is gone with the old session.
    if (items.has(id)) items.clear();
    items.set(id, { title: said, state: "pending" });
    return true;
  }
  const id = String(args.taskId);
  const item = items.get(id);
  // A refused update comes back as a result, not as an error.
  if (!item || bag(tool.details).success === false || tool.result === "Task not found") return false;
  if (args.status === "deleted") items.delete(id);
  else items.set(id, { title: said || item.title, state: args.status ? stateOf(args.status) : item.state });
  return true;
}

/** For every `TaskCreate` and `TaskUpdate`, what the list held right after it.
 *  Folded over the whole chat in arrival order, because the list outlives a
 *  turn. A subagent keeps its own, and so does each seat of a room. */
export function taskLists(messages: readonly Message[]): Map<string, Step[]> {
  const owners = new Map<string, Map<string, Step>>();
  const lists = new Map<string, Step[]>();
  for (const message of messages) {
    if (message.parent) continue;
    const owner = message.speaker?.name ?? "";
    for (const block of message.blocks) {
      if (block.kind !== "tool" || !isTaskCall(block) || block.state !== "done") continue;
      let items = owners.get(owner);
      if (!items) owners.set(owner, (items = new Map()));
      if (takeTask(items, block)) lists.set(block.id, [...items.values()]);
    }
  }
  return lists;
}

/** The checklist a turn draws, and the call it stands at: the last one that
 *  carried a list. None when that list has had its last item deleted. */
export function turnSteps(blocks: Block[], tasks?: ReadonlyMap<string, Step[]>): { id: string; steps: Step[] } | undefined {
  for (let i = blocks.length - 1; i >= 0; i--) {
    const block = blocks[i];
    if (block.kind !== "tool") continue;
    const steps = tasks?.get(block.id) ?? stepsOf(block);
    if (steps) return steps.length ? { id: block.id, steps } : undefined;
  }
  return undefined;
}

const finished = (steps: readonly Step[]): boolean => steps.every((step) => step.state === "done");

/** The card that follows the bottom of the chat: the newest list of the main
 *  conversation, while one of its steps is not done. A subagent's list and
 *  another seat's are not it. A newer list replaces it, and a list cleared or
 *  emptied leaves nothing: an older one never comes back. */
export function followingSteps(
  messages: readonly Message[],
  tasks: ReadonlyMap<string, Step[]>,
): { id: string; steps: Step[] } | undefined {
  for (let m = messages.length - 1; m >= 0; m--) {
    const { parent, speaker, blocks } = messages[m];
    if (parent || speaker) continue;
    for (let i = blocks.length - 1; i >= 0; i--) {
      const block = blocks[i];
      if (block.kind !== "tool") continue;
      const steps = tasks.get(block.id) ?? writtenList(block);
      if (steps) return finished(steps) ? undefined : { id: block.id, steps };
    }
  }
  return undefined;
}

/** The card a turn draws at its own call. An unfinished list of the main
 *  conversation is either following the bottom or was replaced by a newer one,
 *  so neither is drawn here. A room seat's turns are outside the rule and keep
 *  theirs, and so does every turn of a `past` window, which does not hold the
 *  end of the chat and cannot know which list is newest. */
export function cardInTurn(
  blocks: Block[],
  tasks: ReadonlyMap<string, Step[]> | undefined,
  speaker?: Message["speaker"],
  past = false,
): { id: string; steps: Step[] } | undefined {
  const card = turnSteps(blocks, tasks);
  return card && (past || speaker || finished(card.steps)) ? card : undefined;
}
