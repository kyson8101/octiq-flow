// One tool call, as a card: what the agent ran, and what came back.
//
// Collapsed by default. A conversation is mostly reading — the interesting part
// is the agent's reasoning, with the tool calls as evidence you can open when
// you doubt it.
//
// So a collapsed row has to be readable at a glance, and it is built to be
// read in that order: an icon that says what KIND of thing this was, the name
// of the thing that actually ran, then the one detail worth carrying — the
// file, the pattern, the command. State sits at the far end, where the eye
// goes only when it is looking for it.
//
// A subagent's card is the exception. What it ran is another agent, and that
// agent's whole transcript hangs off this one card, so there is something to
// watch rather than something to check.
import { ReadingScope, useReadingState } from "../lib/useReadingState";
import { lazy, Suspense } from "react";
import type React from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import type { Block } from "../lib/chat";
import { changedPaths, fileDiff } from "../lib/diff";
import { parseSkillBrief } from "../lib/skillRun";
import { askAnswer } from "../lib/askAnswer";
import { commandTool, toolDetail, toolLook, toolPicture } from "../lib/toolKind";
// Loaded only by a card that has a picture: ProseShot reaches the live socket
// (`bridge`), which every other card, and every test of one, can do without.
const ProseShot = lazy(() => import("./ProseShot").then((m) => ({ default: m.ProseShot })));
import { DiffStat, DiffView } from "./DiffView";
import { GitChangeDiff } from "./GitChangeDiff";
import { baseOf, dirOf } from "../lib/folderHead";
import { ToolIcon, ToolState } from "./ToolIcon";
import { useCallJob, useStillRunning } from "./Background";
import { backgroundChip } from "../lib/jobs";
import { ProseLink } from "./ProseLink";

type Tool = Extract<Block, { kind: "tool" }>;

import type { Note } from "../lib/toolGroups";

/** A subagent's own working, when this card started one. */
export type AgentRun = {
  /** How many messages it has written so far. On the collapsed row, so a folded
   *  card still shows that something is going on inside it. */
  steps: number;
  body: React.ReactNode;
};

/** The tools that run another agent.
 *
 *  The card would rather know a subagent by whether it HAS a transcript, but
 *  that only arrives with the subagent's first message — and the card has to
 *  decide whether to open itself before then. The name is what exists at that
 *  moment. */
const AGENT_TOOLS = new Set(["task", "agent"]);

function argsText(tool: Tool): string {
  if (tool.args !== undefined) {
    try {
      return JSON.stringify(tool.args, null, 2);
    } catch {
      /* fall through to the raw stream */
    }
  }
  return tool.argsJson || "";
}

/** The disclosure arrow. Drawn rather than typed: the ▸ character renders at
 *  the mercy of whatever font has it, and at this size that came out as a
 *  speck. */
function Chevron() {
  return (
    <svg
      width="11"
      height="11"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2.6"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M9 5l7 7-7 7" />
    </svg>
  );
}

export function ToolCard({
  tool,
  agent,
  onOpenAgent,
  note,
  folder,
  open: openFrom,
  quietFailure = false,
}: {
  tool: Tool;
  quietFailure?: boolean;
  agent?: AgentRun;
  /** Opens the run's read-only agent chat instead of expanding an inline
   * transcript. Absent only for old/untracked task cards. */
  onOpenAgent?: () => void;
  /** The folder a header above this card has already named. When the card's
   *  detail is a file inside it, the card shows the file's NAME — the path is
   *  said once, above the run, instead of once per card. */
  folder?: string;
  /** Card 73 — a fenced block the reply wrote straight after this call.
   *
   *  The AGENT'S prose, not the tool's output. It is drawn under its own label
   *  for exactly that reason: a code block after a Bash call can be a snippet
   *  being proposed or an unrelated example, and calling it `result` would make
   *  the card claim the command produced it. */
  note?: Note;
  /** Start the card open, as the live row's disclosure does; the card decides
   *  for itself otherwise. */
  open?: boolean;
}) {
  const isAgent = !!agent || AGENT_TOOLS.has(tool.name.toLowerCase());
  const opensAgent = isAgent && !!onOpenAgent;
  const look = toolLook(tool.name, tool.args);
  // `/bin/zsh -lc "gh …"` is only the launcher. Name the CLI it called on the
  // folded row; the complete command remains available under `arguments`.
  const calledTool = commandTool(tool.name, tool.args);
  const isSkill = look.kind === "skill";
  const isMcp = look.kind === "mcp";
  // Edit, Write and MultiEdit are the calls a reader actually wants to SEE, and
  // the only ones whose arguments are unreadable as arguments: two long
  // strings, one of which is the other with something changed. The card draws
  // them as the change they are, and stops quoting the JSON they arrived in.
  //
  // Read here rather than further down because the open state below needs it.
  const diff = fileDiff(tool.name, tool.args, tool.details);
  const gitPaths = diff || tool.state === "running" ? [] : changedPaths(tool.name, tool.args);
  // A card holding a change opens itself. What the agent CHANGED is the one
  // thing on a turn worth reading without having to ask for it, and a diff
  // behind a fold is a diff nobody reads — the group only says a file changed.
  // It costs less page than it sounds: `.diff-body` caps
  // its own height and scrolls, so a 3000-line write is still one card tall.
  //
  // Decided once, at mount, like every other reason a card starts open — an
  // edit carries its change in its ARGUMENTS, so the diff is there from the
  // first frame and there is nothing to wait for. A card that popped open later,
  // when a result landed, would move the page under whoever was reading it.
  //
  // An untracked legacy subagent still falls back to the old inline card, so it
  // opens while running. Tracked agents open the dedicated read-only view.
  const [open, setOpen] = useReadingState<boolean>(`tool:${tool.id}`,
    () => openFrom ?? (!!diff || (isAgent && !opensAgent && tool.state === "running")),
  );
  // A skill's card is the skill, not the call. The prompt it put in front of
  // the agent arrives a moment after the call answers (see `brief` on the
  // block); once it has, the row says what the skill is FOR in its own words,
  // and what it was called with moves into a chip beside the name.
  const brief = isSkill && tool.brief ? parseSkillBrief(tool.brief) : null;
  // Card 79 — one or several questions put to the person. The live card that
  // asked is long gone by the time anyone reads this, so the question stays on
  // the call that made it. The MCP return does not: it is provider transport
  // data, and the agent's next message carries the useful conversational
  // outcome.
  const ask = askAnswer(tool.name, tool.args, tool.result);
  const hasAsk = !!ask && ask.length > 0;
  const called = toolDetail(tool.name, tool.args, isAgent);
  const namesFile = (look.kind === "read" || look.kind === "edit") && look.label.includes("(");
  // A question takes no share of the row. `tool-detail` ellipsises from the
  // LEFT so a long path keeps its useful end — and a question's useful end is
  // its start, so half a question would be the half nobody needs. It gets a line
  // of its own below instead.
  const full = isSkill ? (brief?.summary ?? "") : hasAsk || calledTool || namesFile ? "" : called;
  // A header above this card has already named the folder, so the card names
  // the file. `dirOf` on both sides rather than a prefix test: it is exact —
  // a file in a SUBFOLDER of the named one keeps its path, which is what a
  // reader needs, and it costs nothing to be separator-agnostic. `toolDetail`
  // also hands back commands and patterns, and clipping `rg -n foo src/` at its
  // last slash would produce a fragment that reads like a path and is not one.
  const detail = folder && dirOf(full) === folder ? baseOf(full) : full;
  const skillArgs = isSkill ? called : "";
  // Only for a call that has already ANSWERED. While the call itself is in
  // flight the card is running for its own reasons and says so; and once the
  // ending has landed the card has a real word for how it went.
  //
  // A job the call registered with the host (`octiq-job`, `lib/jobs`) is the
  // same news with a number on it: the job's own percent, when it gave one.
  // Only the one card the job was matched to says it (`jobs.jobCalls`).
  const job = useCallJob(tool.id);
  const stillRunning = (useStillRunning(tool.id) || !!job) && tool.state === "done" && !tool.finish;
  const picture = toolPicture(tool.name, tool.args, tool.state);

  return (
    <div
      className={[
        "tool",
        `tool-${tool.state}`,
        tool.state === "error" && tool.outcome?.severity === "warning" ? "is-warning" : "",
        isSkill ? "tool-skill" : "",
        quietFailure && tool.state === "error" ? "is-recovered" : "",
      ]
        .filter(Boolean)
        .join(" ")}
    >
      {/* The row and its fold are two controls, not one, wherever the row does
          something other than fold — a tracked agent's row opens that agent's
          own screen, and a caret that navigates instead of folding is a promise
          the card cannot keep. With nothing else on the row the wrapper holds
          the head alone and changes nothing. */}
      <div className="tool-head-row">
      <button
        className="tool-head"
        onClick={() => (opensAgent ? onOpenAgent!() : setOpen((v) => !v))}
        type="button"
        // The provider's raw name remains in the title when the visible label
        // names the underlying CLI, and a long name stays inspectable here.
        title={opensAgent ? "Open read-only agent chat" : tool.name}
        aria-label={opensAgent ? "Open read-only agent chat" : undefined}
      >
        <span className="tool-icon" data-kind={look.kind} aria-hidden="true">
          <ToolIcon kind={look.kind} />
        </span>
        {/* Keep identity and detail on separate lines. Tool names are evidence,
            so they remain fully visible; the potentially unbounded command or
            path is the part that yields to an ellipsis. */}
        <span className="tool-copy">
          <span className="tool-identity">
            <span className="tool-name">{look.label}</span>
            {look.scope && <span className="tool-scope">{look.scope}</span>}
            {skillArgs && <span className="tool-args">{skillArgs}</span>}
          </span>
          {detail && (
            <span className="tool-detail" title={detail}>
              {/* The span reads right-to-left so a long path keeps its useful
                  end; the <bdi> keeps the characters themselves in order. */}
              <bdi>{detail}</bdi>
            </span>
          )}
        </span>
        <span className="tool-head-actions">
          {diff && <DiffStat diff={diff} />}
          {/* Beside the state, and not instead of it, because the two answer
              different questions: the tick says the call went through, this says
              how the work it started actually ended. */}
          {tool.finish?.status && (
            <span className="tool-finish" data-status={tool.finish.status}>
              {tool.finish.status}
            </span>
          )}
          {/* The call answered; the work it started has not. A tick here would be
              the card's own small share of a screen that reads as finished, so
              the tick waits and this quiet label takes its place. */}
          {stillRunning ? (
            <span className="tool-state is-background" title={job ? job.job.label : undefined}>
              {job ? backgroundChip(job.job) : "in background"}
            </span>
          ) : (
            <ToolState state={tool.state} outcome={tool.outcome} />
          )}
          {!opensAgent && (
            <span className={`tool-caret ${open ? "is-open" : ""}`} aria-hidden="true">
              <Chevron />
            </span>
          )}
        </span>
      </button>
      {opensAgent && (
        <button
          className="tool-fold"
          onClick={() => setOpen((v) => !v)}
          type="button"
          aria-expanded={open}
          aria-label={open ? "Collapse this call" : "Expand this call"}
          title={open ? "Collapse" : "Expand"}
        >
          <span className={`tool-caret ${open ? "is-open" : ""}`} aria-hidden="true">
            <Chevron />
          </span>
        </button>
      )}
      </div>

      {/* A picture the agent made or looked at is the point of the call, so it
          is shown, not folded away. */}
      {picture && (
        <div className="tool-picture">
          <Suspense fallback={null}>
            <ProseShot path={picture} />
          </Suspense>
        </div>
      )}

      {/* Outside the fold, on purpose. Everything else on a card is detail you
          go looking for; the question explains why the agent stopped here and
          remains useful after the live question control has gone away. */}
      {ask && ask.length > 0 && (
        <div className="tool-answer">
          {ask.map((item, index) => (
            <div className="tool-answer-item" key={index}>
              <div className="tool-answer-q">
                {/* Numbered only once there is more than one — a single
                    question does not need to say "1." of itself. */}
                {ask.length > 1 ? `${index + 1}. ${item.question}` : item.question}
              </div>
              {/* MCP return envelopes are transport data, not conversation
                  content. Keep the question in the transcript, but leave its
                  successful return off the card; the agent's next message is
                  where the useful outcome belongs. */}
              {!isMcp && (item.answer || item.unanswered) && (
                <div className="tool-answer-row">
                  <span className="tool-answer-mark" aria-hidden="true">
                    &#8627;
                  </span>
                  {item.answer ? (
                    <span className="tool-answer-said">{item.answer}</span>
                  ) : (
                    // Never the machine's own sentence. "The question timed out"
                    // put on this line reads as a decision to time out.
                    <span className="tool-answer-none">{item.unanswered}</span>
                  )}
                </div>
              )}
            </div>
          ))}
        </div>
      )}

      {open && (
        <div className="tool-expand">
          <div className="tool-body">
            {/* First, because it is what the card was opened for. The briefing
              that started it and the report that ended it are both fixed text;
              this is the part that moves. */}
            {agent && (
              <>
                <div className="tool-label">working</div>
                {agent.body}
              </>
            )}
            {diff && (
              <>
                {/* A call still in flight has not changed anything yet, so it is
                  not shown as a change that happened. And a diff worked out
                  from the arguments says what was asked for, which is not
                  quite the same claim as what the file now holds. */}
                <div className="tool-label">
                  {tool.state === "running" ? "writing" : diff.kind === "create" ? "new file" : "changes"}
                  {tool.state !== "running" && !diff.numbered && (
                    <span className="tool-note">from the arguments</span>
                  )}
                </div>
                <ReadingScope id={tool.id}><DiffView diff={diff} /></ReadingScope>
              </>
            )}
            {/* What the skill asked of the agent, as the markdown it was written
              in. This is the card's whole reason to open: the arguments are
              one word (the skill's name, already on the row) and the result is
              one line ("Launching skill: …"), so neither is shown beside it. */}
            {brief && (
              <>
                <div className="tool-label">
                  instructions
                  {/* Absent for a skill bundled with the agent: there is no
                    folder it was read from to name. */}
                  {brief.dir && <span className="tool-note">{brief.dir}</span>}
                </div>
                <div className="tool-brief prose">
                  <Markdown remarkPlugins={[remarkGfm]} components={{ a: ProseLink }}>
                    {brief.body}
                  </Markdown>
                </div>
              </>
            )}
            {/* Codex names the files it changed and nothing more; git is
              asked what is in them now. See GitChangeDiff. */}
            {gitPaths.map((path) => (
              <div key={path}>
                <div className="tool-label">
                  {gitPaths.length > 1 ? path.split(/[\\/]/).pop() : "changes"}
                  <span className="tool-note">uncommitted, against HEAD</span>
                </div>
                <GitChangeDiff path={path} />
              </div>
            ))}
            {/* The arguments of a file edit ARE the diff above, said twice as
              long, so they go only when there is no diff to say it better. */}
            {!diff && !gitPaths.length && !brief && argsText(tool) && (
              <>
                <div className="tool-label">arguments</div>
                <pre className="tool-pre">{argsText(tool)}</pre>
              </>
            )}
            {/* "The file has been updated successfully" under a drawing of the
              update is noise. A FAILED edit is the opposite: the reason it
              failed is the only thing on the card worth reading. A skill's
              "Launching skill: x" is the same noise, and kept the same way:
              only when the launch failed. */}
            {tool.result !== undefined && (!diff || tool.state === "error") && (!isSkill || tool.state === "error") && (!isMcp || tool.state === "error") && (!hasAsk || tool.state === "error") && (
              <>
                <div className="tool-label">{isAgent ? "report" : "result"}</div>
                <pre className="tool-pre">{tool.result}</pre>
              </>
            )}
            {/* The reply's own words, kept with the call they followed. Its own
              label, never "result": see the `note` prop. */}
            {note && (
              <>
                <div className="tool-label">note</div>
                <pre className="tool-pre tool-note-body">{note.body}</pre>
              </>
            )}
            {/* Last, because it is what happened last. The result above is the
              answer the call gave the moment it started — "running in
              background", an id — and this is the same work minutes later,
              reported by the task itself. */}
            {tool.finish && (
              <>
                <div className="tool-label">
                  finished
                  {tool.finish.outputFile && (
                    <span className="tool-note">{tool.finish.outputFile}</span>
                  )}
                </div>
                <pre className="tool-pre">{tool.finish.summary}</pre>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
