// The one line a running turn ends with: a mark, what is being done, how long
// the turn has taken, and a way into the card it is about. It took over from
// the working line above the composer, which says nothing while this is on
// screen and takes over again when it is scrolled out of view.
import { useEffect, useState } from "react";

import type { ComposerStyle } from "../lib/agentProviders";
import type { BackgroundTask } from "../lib/background";
import type { Block, Message } from "../lib/chat";
import { findCall, liveDoing } from "../lib/liveRow";
import { turnElapsed, type TurnWaits } from "../lib/turnClock";
import { useReadingState } from "../lib/useReadingState";
import { elapsedLabel } from "../lib/working";
import { JobProgress, useJobCalls, useRunningJobs } from "./Background";
import { Mascot } from "./Mascot";
import { ToolCard } from "./ToolCard";

/** What a running turn knows about itself, held steady by the caller. */
export type LiveTurn = {
  since?: number;
  /** The waits of this turn, which its clock leaves out (`lib/turnClock`). */
  waits?: TurnWaits;
  activity?: string;
  thinking?: boolean;
  background: BackgroundTask[];
  jobChat?: string;
  robot: ComposerStyle;
};

export function LiveRow({ since, waits, activity, thinking, background, jobChat, robot, hasFace, blocks, messages, agentByTool, onOpenAgent, onSight }: LiveTurn & {
  /** A registered agent is already shown by face on its reply. */
  hasFace?: boolean;
  /** The running turn's blocks. */
  blocks: Block[];
  messages: readonly Message[];
  agentByTool?: ReadonlyMap<string, string>;
  onOpenAgent?: (id: string) => void;
  /** Told whether the row is on screen, as that changes. */
  onSight?: (seen: boolean) => void;
}) {
  // State rather than a ref: the row is a button or a plain line, and the
  // watch has to follow whichever element is there.
  const [row, setRow] = useState<Element | null>(null);
  useEffect(() => {
    if (!row || !onSight || typeof IntersectionObserver === "undefined") return;
    // Half of it or more: a sliver at the edge of the pane says nothing.
    const watch = new IntersectionObserver(
      (entries) => onSight(entries[entries.length - 1].intersectionRatio >= 0.5),
      { threshold: 0.5 },
    );
    watch.observe(row);
    return () => watch.disconnect();
  }, [row, onSight]);
  // A row that is gone hides nothing: the next one starts as seen.
  useEffect(() => () => onSight?.(true), [onSight]);
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(timer);
  }, []);
  const jobs = useRunningJobs(jobChat);
  const jobCalls = useJobCalls();
  const now = Date.now();
  const doing = liveDoing({ background, jobs, now, blocks, activity, thinking });
  const callId = doing.callId
    ?? (doing.jobId ? [...jobCalls].find(([, job]) => job === doing.jobId)?.[0] : undefined);
  const agentId = callId ? agentByTool?.get(callId) : undefined;
  const opensAgent = !!agentId && !!onOpenAgent;
  const call = callId && !opensAgent ? findCall(messages, callId) : undefined;
  // Which call was opened, so the next one does not arrive already open.
  const [opened, setOpened] = useReadingState<string>("live", "");
  const open = !!call && opened === call.id;

  const line = (
    <>
      <span className="live-mark" aria-hidden="true">
        {hasFace
          ? <span className="live-dots" />
          : <Mascot robot={robot} size={22} alert={background.length > 0 || jobs.length > 0} mood={thinking ? "think" : "work"} />}
      </span>
      <span className="live-label" title={doing.job?.title ?? doing.label}>{doing.label}</span>
      {doing.job && <JobProgress line={doing.job} elapsed={false} />}
      {/* Plain text, changed in place: a figure that moves every second needs
          no motion to be found. */}
      {since !== undefined && <span className="live-time">{elapsedLabel(turnElapsed(since, waits, now))}</span>}
    </>
  );

  return (
    <div className="live-turn enter-fade">
      {opensAgent || call ? (
        <button
          ref={setRow}
          type="button"
          className="live-row"
          aria-expanded={opensAgent ? undefined : open}
          title={opensAgent ? "Open this agent" : open ? "Hide this call" : "Show this call"}
          onClick={() => (opensAgent ? onOpenAgent!(agentId!) : setOpened(open ? "" : call!.id))}
        >
          {line}
          <svg className={`live-chevron${open ? " is-open" : ""}`} width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="m10 6 6 6-6 6" />
          </svg>
        </button>
      ) : (
        <div ref={setRow} className="live-row">{line}</div>
      )}
      {open && <ToolCard tool={call!} open />}
    </div>
  );
}
