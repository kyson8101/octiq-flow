// What Codex sends, and what it means.
//
// The three agents that can sit in a room speak three different protocols, and
// the reducer only ever knew two of them:
//
//   a Claude seat   `assistant` + `stream_event`     — read
//   an on-demand    `assistant` + `result`           — read (we synthesise it)
//   CODEX           `thread.started` / `turn.started`
//                   / `item.started` / `item.completed`
//                   / `turn.completed`               — NOT READ AT ALL
//
// So Codex answered nine times in this project's own room and the screen showed
// nothing, once. Every event fell through the dispatch and was dropped. This
// module is the missing half: Codex's thread/item protocol, translated into the
// same handful of things the reducer already knows how to draw. The backend
// normalizes app-server's camelCase items to this stable shape, which also keeps
// old `codex exec --json` transcripts readable.
//
// Kept apart from `chat.ts` because it is the part that can be WRONG about a
// protocol nobody documented — the shapes here were read off a real captured
// turn (`__fixtures__/codex-seat.jsonl`), not guessed.

import type { ToolState } from "./chat";
import { obj, str } from "./jsonNarrow";
import { outcomeOfResult, type ToolOutcome } from "./toolOutcome";

export type CodexRead =
  /** Codex wrote something. It arrives whole — there are no deltas. */
  | { kind: "say"; text: string; phase?: "commentary" | "final_answer" }
  /** Codex ran something. `id` is stable across the started/completed pair. */
  | {
      kind: "tool";
      id: string;
      name: string;
      args: unknown;
      state: ToolState;
      result?: string;
      details?: { exit_code: number };
      /** A failed host MCP call's outcome, off its result's `_meta`. */
      outcome?: ToolOutcome;
    }
  /** The turn is over, so nothing may be left looking like it is still writing. */
  | { kind: "done" };

/** Codex reports MCP identity as separate `server` and `tool` fields. The rest
 *  of the chat uses the callable's qualified name, so join those fields before
 *  the event reaches the card instead of leaving it labelled `mcp_tool_call`.
 */
function mcpName(item: Record<string, unknown>): string {
  const server = str(item.server).trim();
  const tool = str(item.tool).trim();
  if (tool.toLowerCase().startsWith("mcp__")) return tool;
  if (server && tool) return `mcp__${server}__${tool}`;
  return tool || (server ? `mcp__${server}` : "mcp_tool_call");
}

/** Tool results are structured JSON in Codex's MCP event rather than the text
 *  carried by its command events. Keep the structure inspectable in the open
 *  card, and prefer the useful error message when the call failed. */
function mcpResult(item: Record<string, unknown>): string {
  const error = str(obj(item.error).message).trim();
  if (error) return error;
  if (item.result === undefined || item.result === null) return "";
  if (typeof item.result === "string") return item.result;
  try {
    return JSON.stringify(item.result, null, 2);
  } catch {
    return String(item.result);
  }
}

/** `in_progress` → running, `completed` → done, `failed` → error.
 *
 *  A `web_search` carries no status at all: it is started and then it is
 *  completed, and the event type is the only thing that says which. */
function runState(status: string, completed: boolean): ToolState {
  if (status === "failed") return "error";
  if (status === "completed") return "done";
  if (status === "in_progress") return "running";
  return completed ? "done" : "running";
}

/** Read one Codex content event, or `null` when it has no content to draw.
 *
 * `thread.started` names the session in the main reducer and `turn.started`
 * marks the optimistic user bubble as taken up there. Neither is a transcript
 * item, so neither becomes a `CodexRead` here. */
export function readCodexEvent(raw: unknown): CodexRead | null {
  const e = obj(raw);
  const type = str(e.type);

  if (type === "turn.completed") return { kind: "done" };
  if (type !== "item.started" && type !== "item.completed") return null;

  const item = obj(e.item);
  const id = str(item.id);
  if (!id) return null;
  const completed = type === "item.completed";
  const status = str(item.status);

  switch (str(item.type)) {
    // The reply itself. Only on `completed`: a started message has no text yet,
    // and drawing an empty one would put an blank bubble under the seat's name.
    case "agent_message": {
      const text = str(item.text).trim();
      const rawPhase = str(item.phase);
      const phase = rawPhase === "commentary" || rawPhase === "final_answer"
        ? rawPhase
        : undefined;
      return completed && text ? { kind: "say", text, ...(phase ? { phase } : {}) } : null;
    }

    // Keep the provider's own item type as the tool name. Tool names are
    // evidence: changing `command_execution` to a Claude-flavoured `Bash`
    // makes the transcript claim a different tool was called. `toolLook`
    // classifies it as a run for its icon and colour without renaming it.
    case "command_execution":
      return {
        kind: "tool",
        id,
        name: "command_execution",
        args: { command: str(item.command) },
        state: runState(status, completed),
        ...(completed ? { result: str(item.aggregated_output) } : {}),
        ...(completed && typeof item.exit_code === "number" && Number.isInteger(item.exit_code)
          ? { details: { exit_code: item.exit_code } } : {}),
      };

    // A write. `changes` is a list; the card shows the first path, which is
    // what the row has room for, and the rest are in the arguments. As above,
    // the name remains the one Codex emitted rather than being rewritten to
    // another provider's `Edit` tool.
    case "file_change": {
      const changes = Array.isArray(item.changes) ? item.changes : [];
      const first = obj(changes[0]);
      return {
        kind: "tool",
        id,
        name: "file_change",
        args: { file_path: str(first.path), changes },
        state: runState(status, completed),
      };
    }

    case "web_search":
      return {
        kind: "tool",
        id,
        name: "web_search",
        args: { query: str(item.query) },
        state: runState(status, completed),
      };

    // Feedback e780c2a2: a picture Codex made or looked at fell through to
    // `default` and drew nothing. Both are drawn by path: `image_generation`
    // also carries the whole PNG as base64 in `result` (megabytes), which is
    // left out of the block; `saved_path` is the same picture on disk.
    case "image_generation": {
      const path = str(item.saved_path);
      const prompt = str(item.revised_prompt);
      return {
        kind: "tool",
        id,
        name: "image_generation",
        args: { ...(path ? { file_path: path } : {}), ...(prompt ? { prompt } : {}) },
        state: runState(status, completed),
        ...(completed && str(obj(item.failure).message) ? { result: str(obj(item.failure).message) } : {}),
      };
    }

    case "image_view":
      return {
        kind: "tool",
        id,
        name: "image_view",
        args: { file_path: str(item.path) },
        state: runState(status, completed),
      };

    // Codex's step list, from `codex exec --json` or from app-server's
    // `turn/plan/updated` (`codex_app_server.rs`). It is a record of the plan,
    // not an operation, so it is never "running".
    case "todo_list":
      return {
        kind: "tool",
        id,
        name: "todo_list",
        args: { items: Array.isArray(item.items) ? item.items : [] },
        state: "done",
      };

    case "mcp_tool_call": {
      const result = completed ? mcpResult(item) : "";
      const state = runState(status, completed);
      const outcome = state === "error" ? outcomeOfResult(item.result) : undefined;
      return {
        kind: "tool",
        id,
        name: mcpName(item),
        args: item.arguments ?? {},
        state,
        ...(completed && result ? { result } : {}),
        ...(outcome ? { outcome } : {}),
      };
    }

    default:
      return null;
  }
}
