// A run of tool calls, folded into one row.
//
// A long reply is mostly tool calls. Twelve of them stacked between two
// paragraphs push the reasoning off the screen, and the reader who scrolls past
// them was never going to read all twelve — they wanted to know THAT the agent
// went and looked, and roughly at what.
//
// So a run of one or more consecutive calls becomes one row: what ran, how
// often, and the newest call still visible on the row so a live turn does not
// go quiet. Open it and the cards are exactly the cards that would have been
// there.
//
// The NEWEST call of a run never folds, and it rides INSIDE the same box: a
// group is two sections, the run so far on top and the newest call underneath.
// That is what stops the screen jumping. Each new call pushes the one before it
// into the summary above, so the box is exactly as tall with eleven calls in it
// as with three — nothing is added to the page and nothing is taken away, and a
// run that finishes leaves the box the height it already was.
//
// Four kinds of call never fold away:
//   - a subagent (Task), because its whole transcript hangs off its card;
//   - a skill, because it is a set of instructions the agent has just taken
//     on: everything after it reads by its rules, and its card carries those
//     rules. Folded into "Bash × 7" it would be the one call that explains the
//     other six, hidden among them;
//   - a question for the user, because it needs a visible, individual card at
//     the point where the agent is blocked.
//   - a stopped call, because it belongs at the exact point where the reader
//     interrupted it rather than inside a run that completed.
// They also BREAK a run, which is what makes `Bash x5, Task, Bash x3` read as a
// group, a subagent, and another group.
//
// Failed calls DO fold. A failed command used to split the activity chain, so
// a validation loop rendered as a wall of alternating `failed` cards and tiny
// success groups. The group carries the failure count on its collapsed row and
// keeps every failed card in its disclosure, so folding removes the wall
// without hiding that anything broke. A stopped call still stays out: it was
// interrupted rather than completed and should remain at the exact point the
// reader stopped it.
//
// An EDIT used to be on that list, and taking it off is what made grouping
// work at all. A turn is mostly read, edit, edit, read, edit — and an edit that
// stands alone AND breaks the run around it leaves every run at one or two
// calls, below the old threshold, so nothing ever folded and the reader got the
// wall of
// single cards this file exists to prevent. What the old rule was protecting is
// kept another way: the tally names the FILE an edit went to, in the edit's own
// colour, and `groupDiff` puts the run's whole `+adds −dels` on the folded row.
// A group can hide how many calls it took to change a file. It cannot hide that
// the file changed.
//
// THINKING is not drawn here at all — it is watched live above the composer
// while it happens (see Composer's thinking strip) and left out of the
// transcript afterwards. It does not break a run either: an agent with
// interleaved thinking thinks between its calls, so a run of eight calls used
// to arrive as eight lone cards with "thought for a moment" between each pair —
// the wall this whole file exists to prevent.
import type { Block } from "./chat";
import { isTaskCall, stepsOf } from "./stepList";
import { toolDetail, toolLook, toolPicture, type ToolKind } from "./toolKind";

export type Tool = Extract<Block, { kind: "tool" }>;

/** Every foldable call uses the activity-group UI from its first call onward. */
export const MIN_RUN = 1;

const NEVER_FOLD: ReadonlySet<ToolKind> = new Set<ToolKind>(["agent", "skill"]);
const QUESTION_TOOLS: ReadonlySet<string> = new Set(["ask_user", "ask_user_questions", "askuserquestion"]);
const QUESTION_TOOL_SUFFIXES = [...QUESTION_TOOLS].map((name) => `__${name}`);

/** One thing to draw: a block on its own, or a run of calls as a group.
 *
 *  `tools` is the run so far, summarised on the group's top half. `newest` is
 *  the call that has not folded yet, drawn whole on the bottom half. */
/** A fenced code block that belongs to the tool card above it (card 73). */
export type Note = { lang: string; body: string };

export type Row =
  | { kind: "block"; block: Block; index: number; note?: Note }
  | { kind: "group"; tools: Tool[]; newest: Tool; index: number; note?: Note };

/** The fence, when a text block is ENTIRELY one fenced code block.
 *
 *  "Entirely" is the whole test, and it is deliberately strict. A block that is
 *  nothing but a fence is a lump of output the reply is showing you, and it sits
 *  better inside the card that produced it than floating under it in a box of
 *  its own. A block with prose AROUND the fence is the agent TALKING, and moving
 *  that into a card would hide half a sentence.
 *
 *  The closing fence is required. A fence still being typed has no end yet, and
 *  swallowing it would make the card flicker into existence mid-stream. */
export function fenceOnly(text: string): Note | null {
  const match = /^```([\w+-]*)\n([\s\S]*?)\n?```$/.exec(text.trim());
  if (!match) return null;
  return { lang: match[1] ?? "", body: match[2] ?? "" };
}

/**
 * Fold consecutive tool calls into groups.
 *
 * `index` is where the row ENDS in the original block list — the caller uses it
 * to tell which row is the last one, which is the row still being typed.
 *
 * `keepOut` names calls the caller knows better about than their name does: a
 * card that has picked up a subagent transcript is a subagent card whatever it
 * is called.
 */
export function groupRows(blocks: Block[], keepOut?: (tool: Tool) => boolean): Row[] {
  const rows: Row[] = [];
  let run: { tool: Tool; index: number }[] = [];

  const flush = () => {
    if (run.length >= MIN_RUN) {
      // Everything but the newest is folded. The first call has an empty
      // folded section, but still uses the same activity-group UI.
      const folded = run.slice(0, -1);
      const newest = run[run.length - 1];
      rows.push({
        kind: "group",
        tools: folded.map((r) => r.tool),
        newest: newest.tool,
        // The row ENDS at the newest call, because that is what it draws last.
        index: newest.index,
      });
    } else {
      for (const r of run) rows.push({ kind: "block", block: r.tool, index: r.index });
    }
    run = [];
  };

  blocks.forEach((block, index) => {
    if (block.kind === "tool" && foldable(block, keepOut)) {
      run.push({ tool: block, index });
      return;
    }
    // Thinking draws nothing, so it decides nothing: it neither takes a row of
    // its own nor cuts the run it landed in the middle of.
    if (block.kind === "thinking") return;
    // Card 73 — a block that is ENTIRELY one code fence, landing straight after
    // a single tool card, becomes that card's body instead of a box of its own.
    //
    // Only after a SINGLE tool. A group holds several calls and there is no
    // honest answer to which of them the text belongs to, so it stays a row.
    // And only the first: a second fence is the reply talking again.
    // Anything else — prose, an edit, a subagent — ends the run where it
    // stands. Moving a call past it would put the reply in the wrong order.
    //
    // Flushed BEFORE the card-73 check below, because a single tool that has
    // not folded yet is still pending in `run` and is not a row at all until
    // this happens. Checking first found nothing above the text and attached
    // nothing, which is how this was first wrong.
    flush();

    // Card 73 — a block that is ENTIRELY one code fence, landing straight after
    // a single tool card, becomes that card's body instead of a box of its own.
    //
    // Only after a SINGLE tool: a group holds several calls and there is no
    // honest answer to which of them the text belongs to. And only the first,
    // because a second fence is the reply talking again.
    const last = rows[rows.length - 1];
    const singleTool =
      // A checklist has no card body to hold it, so a fence after one stays.
      (last?.kind === "block" && last.block.kind === "tool" && !last.note && !stepsOf(last.block) && !isTaskCall(last.block)) ||
      (last?.kind === "group" && last.tools.length === 0 && !last.note);
    if (block.kind === "text" && singleTool) {
      const note = fenceOnly(block.text);
      if (note) {
        rows[rows.length - 1] = { ...last!, note, index };
        return;
      }
    }
    rows.push({ kind: "block", block, index });
  });
  flush();
  return rows;
}

export function foldable(tool: Tool, keepOut?: (tool: Tool) => boolean): boolean {
  if (keepOut?.(tool)) return false;
  // A terminal stream failure uses a tool card, but must remain identifiable
  // rather than disappearing into a generic "Used tools" activity summary.
  if (tool.id.startsWith("agent-error-")) return false;
  const name = tool.name.toLowerCase();
  // Ask tools sometimes arrive as bare names and sometimes as an MCP-qualified
  // name such as `mcp__octiq__ask_user`. Both must stay visible on their own.
  if (QUESTION_TOOLS.has(name) || QUESTION_TOOL_SUFFIXES.some((suffix) => name.endsWith(suffix))) {
    return false;
  }
  // A stopped call did not finish and should remain at the point where the
  // reader interrupted it. Errors are foldable: the group reports their count
  // explicitly and preserves the full failed cards inside its disclosure.
  if (tool.state === "stopped") return false;
  // A picture the agent MADE is what the call was for, so it stays out and is
  // drawn full size (feedback e780c2a2). A picture it only looked at folds like
  // any other read: the group's row shows it as a thumbnail (`groupImages`).
  if (name === "image_generation" && toolPicture(tool.name, tool.args, tool.state)) return false;
  return !NEVER_FOLD.has(toolLook(tool.name, tool.args).kind);
}

/** How many pictures a folded row shows. */
export const MAX_THUMBS = 3;

/** A picture the browser can draw, read off the file's name. */
const PICTURE_FILE = /\.(png|jpe?g|gif|webp|svg)$/i;

/** The path arguments of a file call, in the order the providers use them. */
function pathArg(args: unknown): string {
  const bag = args as Record<string, unknown> | undefined;
  if (!bag || typeof bag !== "object") return "";
  for (const key of ["file_path", "path", "notebook_path"]) {
    const v = bag[key];
    if (typeof v === "string" && v.trim()) return v.trim();
  }
  return "";
}

/** The pictures a run read or wrote, for the thumbnails on its folded row.
 *
 *  Only calls that went through: a failed or running one has no file to show.
 *  The first `MAX_THUMBS` distinct paths, so a thumbnail already on screen is
 *  never swapped for another while the run grows. */
export function groupImages(tools: Tool[]): string[] {
  const found = new Set<string>();
  for (const tool of tools) {
    if (tool.state !== "done") continue;
    const kind = toolLook(tool.name, tool.args).kind;
    if (kind !== "read" && kind !== "edit") continue;
    // Codex's `file_change` names every file it touched; a deleted one is gone.
    const changes = (tool.args as { changes?: unknown } | undefined)?.changes;
    const paths = Array.isArray(changes)
      ? changes.map((change: { path?: unknown; kind?: unknown }) => {
          const how = typeof change?.kind === "string"
            ? change.kind
            : (change?.kind as { type?: unknown } | undefined)?.type;
          return how !== "delete" && typeof change?.path === "string" ? change.path : "";
        })
      : [pathArg(tool.args)];
    for (const path of paths) if (PICTURE_FILE.test(path)) found.add(path);
  }
  return [...found].slice(0, MAX_THUMBS);
}

/** What a group is worth on its collapsed row. */
export type GroupLook = {
  kind: ToolKind;
  /** How many calls are folded into it. Kept apart from the words after it
   *  because the count is the only part of the row that ever changes, and the
   *  row draws it as a rolling number rather than as text. */
  count: number;
  /** What follows the count: `× Bash` when the run was all one tool, `calls`
   *  when it was not. */
  noun: string;
  /** Running while any call is still active; otherwise failed when at least
   *  one call failed, and done only when every call completed successfully. */
  state: Tool["state"];
  /** How many calls completed successfully. Kept separate from the total so a
   *  still-running call is never presented as a success. */
  success: number;
  /** How many calls failed. Successful and failed counts are shown together
   *  so one failure does not make the whole folded run look unsuccessful. */
  failed: number;
  /** The newest call in the run, kept on the row: during a turn this is the
   *  command running right now, and afterwards it is where the run got to. */
  detail: string;
};

export function groupLook(tools: Tool[]): GroupLook {
  const looks = tools.map((t) => toolLook(t.name, t.args));
  const last = tools[tools.length - 1];
  const oneName = tools.every((t) => t.name === tools[0].name);
  const success = tools.filter((t) => t.state === "done").length;
  const failed = tools.filter((t) => t.state === "error").length;
  return {
    // A mixed run takes the kind of the call whose detail is on the row, so the
    // icon and the text beside it are talking about the same call.
    kind: oneName ? looks[0].kind : toolLook(last.name, last.args).kind,
    count: tools.length,
    noun: oneName ? `× ${looks[0].label}` : "calls",
    state: tools.some((t) => t.state === "running")
      ? "running"
      : failed
        ? "error"
        : "done",
    success,
    failed,
    detail: toolDetail(last.name, last.args),
  };
}

/** What the group actually did, counted: `python3 ×3`, `chat.ts ×4`.
 *
 *  A count of calls says how much happened; this says what happened. For a
 *  shell call that is the command, not the tool — a group of five `Bash` rows
 *  that says "Bash ×5" has told the reader nothing they could not see. For a
 *  read or an edit it is the file, for the same reason: "Read ×3 · Edit ×4"
 *  only repeats the row above it, and the file is the part that is nowhere
 *  else on screen.
 *
 *  `kind` is what colours the chip, and it is why one file is ONE chip however
 *  many ways it was touched: read, edit, read again is one file being worked
 *  on, not two things, and the chip takes the edit's colour the moment an edit
 *  lands in it. */
export type Tally = { label: string; count: number; kind: ToolKind };

/** A short, human sentence for the collapsed group row.
 *
 * The files in a summary are distinct files, not tool invocations: reading and
 * then editing `chat.ts` is one file being worked on. Commands, searches and
 * the rest still count calls, because each invocation is a separate action.
 * Keep the wording broad and limited to three clauses; the row is a status
 * line, while the disclosure holds the exact commands and paths. */
export type GroupSummary = { kind: ToolKind; label: string };

const SUMMARY_ORDER: readonly ToolKind[] = [
  // The eye needs to land on the consequence before the evidence that led to
  // it: a changed file, then what was inspected, then what was executed.
  "edit",
  "read",
  "run",
  "search",
  "web",
  "message",
  "mcp",
  "plan",
  "other",
];

const SUMMARY_WORDS: Record<ToolKind, { verb: string; singular: string; plural: string }> = {
  edit: { verb: "Edited", singular: "file", plural: "files" },
  run: { verb: "ran", singular: "command", plural: "commands" },
  read: { verb: "read", singular: "file", plural: "files" },
  search: { verb: "searched", singular: "time", plural: "times" },
  web: { verb: "browsed", singular: "page", plural: "pages" },
  agent: { verb: "started", singular: "agent", plural: "agents" },
  message: { verb: "sent", singular: "message", plural: "messages" },
  skill: { verb: "used", singular: "skill", plural: "skills" },
  mcp: { verb: "used", singular: "tool", plural: "tools" },
  plan: { verb: "updated", singular: "plan", plural: "plans" },
  other: { verb: "used", singular: "tool", plural: "tools" },
};

export function groupSummary(tools: Tool[]): GroupSummary {
  const calls = new Map<ToolKind, number>();
  const files = new Map<ToolKind, Set<string>>();

  for (const tool of tools) {
    const kind = toolLook(tool.name, tool.args).kind;
    calls.set(kind, (calls.get(kind) ?? 0) + 1);
    if (kind === "read" || kind === "edit") {
      const file = fileName(tool.args);
      if (file) {
        const seen = files.get(kind) ?? new Set<string>();
        seen.add(file);
        files.set(kind, seen);
      }
    }
  }

  const kinds = SUMMARY_ORDER.filter((kind) => calls.has(kind));
  const shown = kinds.slice(0, 3);
  const phrases = shown.map((kind) => {
    const count = files.get(kind)?.size || calls.get(kind) || 0;
    const words = SUMMARY_WORDS[kind];
    // One picture and nothing else read: the row can say which. With other
    // files beside it, naming one would hide the rest.
    const only = files.get(kind)?.size === 1 ? [...files.get(kind)!][0] : "";
    if (kind === "read" && PICTURE_FILE.test(only)) return `${words.verb} ${only}`;
    if (kind === "edit" || kind === "read") return `${words.verb} files`;
    const amount = count === 1 ? `a ${words.singular}` : `${count} ${words.plural}`;
    return `${words.verb} ${amount}`;
  });
  if (kinds.length > shown.length) phrases.push(`+${kinds.length - shown.length} more`);

  // `groupRows` only hands this function real tool runs. The fallback keeps the
  // renderer total if a caller ever supplies an otherwise unknown tool shape.
  return { kind: shown[0] ?? "other", label: phrases.join(", ") || "Used tools" };
}

/** The file a call went to, by the name a reader would say out loud.
 *
 *  The last segment, not the path: a tally is a strip of chips a few words
 *  wide, and the same absolute path repeated four times across it is the noise
 *  the fold was meant to remove. Two files sharing a name in different folders
 *  read as one chip, which is a far smaller lie than a path that eats the row —
 *  and the cards inside the group still carry the whole path. */
function fileName(args: unknown): string {
  const bag = args as Record<string, unknown> | undefined;
  if (!bag || typeof bag !== "object") return "";
  for (const key of ["file_path", "path", "notebook_path"]) {
    const v = bag[key];
    if (typeof v !== "string" || !v.trim()) continue;
    // A trailing slash would otherwise hand back an empty last segment.
    return v.trim().replace(/[/\\]+$/, "").split(/[/\\]/).pop() ?? "";
  }
  return "";
}

/** What a folded run CHANGED, added up.
 *
 *  The one thing a group must never swallow. An edit folds like any other call
 *  now, so the row it folds into has to answer "did anything change, and how
 *  much" without being opened — otherwise `9 calls` is a row that can quietly
 *  contain a rewrite of the file the reader is here about. Null when the run
 *  only looked at things. */
export type GroupDiff = { added: number; removed: number; files: number };

/** The name of the program a shell line runs.
 *
 *  `CI=true /usr/bin/python3 run.py` is `python3`: the environment in front of
 *  it is setup, and the path to it is where it lives, neither of which is what
 *  ran. `git`, `pnpm` and their kind carry their subcommand, because on their
 *  own they name a dozen different jobs. */
const SUBCOMMAND = new Set([
  "git",
  "gh",
  "pnpm",
  "npm",
  "npx",
  "yarn",
  "cargo",
  "docker",
  "brew",
  "go",
  "kubectl",
  "dotnet",
  "tauri",
]);

export function commandHead(command: string): string {
  const words = command.trim().split(/\s+/).filter(Boolean);
  // Skip the `NAME=value` pairs a line can be prefixed with.
  let i = 0;
  while (i < words.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(words[i])) i++;
  const head = (words[i] ?? "").split("/").pop() ?? "";
  if (!head) return command.trim().slice(0, 24);
  const next = words[i + 1];
  if (SUBCOMMAND.has(head) && next && !next.startsWith("-")) return `${head} ${next}`;
  return head;
}
