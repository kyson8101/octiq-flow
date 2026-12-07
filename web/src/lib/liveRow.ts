// What the live row at the end of a running turn says it is doing.
import { backgroundSummary, type BackgroundTask } from "./background";
import type { Block, Message } from "./chat";
import type { HeldJob, JobLine } from "./jobs";
import { isTaskCall, stepsOf } from "./stepList";
import type { Tool } from "./toolGroups";
import { toolDetail, toolLook } from "./toolKind";
import { workingLine } from "./working";

export type LiveDoing = {
  label: string;
  /** The call the row's chevron opens, when the label is about one. */
  callId?: string;
  /** A registered job, whose call is looked up by the job. */
  jobId?: string;
  /** The job's own phase and percent. */
  job: JobLine | null;
};

const AGENT_TOOLS = new Set(["task", "agent"]);

/** A call in a few words: what the caller called it, else the tool and its
 *  file's name, else the first line of what it was given. */
export function callLabel(tool: Tool): string {
  const args = tool.args && typeof tool.args === "object" ? (tool.args as Record<string, unknown>) : {};
  const said = typeof args.description === "string" ? args.description.trim() : "";
  if (said) return said;
  const look = toolLook(tool.name, tool.args);
  const detail = toolDetail(tool.name, tool.args, AGENT_TOOLS.has(tool.name.toLowerCase())).trim().split("\n")[0];
  if (!detail) return look.label;
  if (detail === args.file_path || detail === args.path) {
    // `read(...src/chat.ts)` is the card's name for it; the row is shorter.
    return `${look.label.split("(")[0]} ${detail.split(/[/\\]/).filter(Boolean).pop() ?? detail}`;
  }
  return detail;
}

/** Work left running (a subagent, workflow, command or job) is named first,
 *  then a state the agent reported, then the call in flight, then the newest
 *  call when nothing has been said since it. */
export function liveDoing({ background, jobs, now, blocks, activity, thinking }: {
  background: BackgroundTask[];
  jobs: readonly HeldJob[];
  now: number;
  /** The running turn's blocks. */
  blocks: Block[];
  activity?: string;
  thinking?: boolean;
}): LiveDoing {
  const behind = backgroundSummary(background, now, jobs);
  if (behind) {
    return {
      label: behind.count === 1 ? behind.label : `${behind.label} +${behind.count - 1}`,
      callId: behind.toolUseId,
      jobId: behind.jobId,
      job: behind.job,
    };
  }
  const plain: LiveDoing = { label: workingLine({ activity, thinking }), job: null };
  if (activity) return plain;
  let call: Tool | undefined;
  for (let i = blocks.length - 1; i >= 0 && !call; i--) {
    const block = blocks[i];
    if (block.kind === "tool" && block.state === "running") call = block;
  }
  const last = blocks[blocks.length - 1];
  if (!call && !thinking && last?.kind === "tool") call = last;
  // A step list is already on screen as its card, not an operation to name.
  if (!call || stepsOf(call) || isTaskCall(call)) return plain;
  return { label: callLabel(call), callId: call.id, job: null };
}

/** Where a running turn says it is working: its own row while that row is on
 *  screen, else the line above the composer. Never both, never neither. */
export function workingSurface(live: boolean, rowSeen: boolean): "row" | "composer" {
  return live && rowSeen ? "row" : "composer";
}

/** A call anywhere in the transcript, newest first: work left running may have
 *  been started turns ago. */
export function findCall(messages: readonly Message[], id: string): Tool | undefined {
  for (let i = messages.length - 1; i >= 0; i--) {
    for (const block of messages[i].blocks) {
      if (block.kind === "tool" && block.id === id) return block;
    }
  }
  return undefined;
}
