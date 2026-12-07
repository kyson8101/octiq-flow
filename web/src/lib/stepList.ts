// The step list a call carried, whichever provider made the call.
//
// Three vocabularies say the same thing: Claude's `TodoWrite`, OctiqFlow's own
// `task_status`, and Codex's `todo_list` item. Only the newest list of a turn
// is drawn, as a checklist where it was written; every earlier one is an
// ordinary call and folds with the run around it.
import type { Block } from "./chat";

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
  return steps.length ? steps : null;
}

/** The call whose list a turn draws: the last one that carried a list. */
export function newestStepCall(blocks: Block[]): string | undefined {
  for (let i = blocks.length - 1; i >= 0; i--) {
    const block = blocks[i];
    if (block.kind === "tool" && stepsOf(block)) return block.id;
  }
  return undefined;
}
