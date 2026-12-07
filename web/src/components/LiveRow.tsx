// The one line a running turn ends with: a mark, what is being done, how long
// the turn has taken, and a way into the card it is about. It took over from
// the working line above the composer, which says nothing while this is up.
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

export function LiveRow({ since, waits, activity, thinking, background, jobChat, robot, hasFace, blocks, messages, agentByTool, onOpenAgent }: LiveTurn & {
  /** A registered agent is already shown by face on its reply. */
  hasFace?: boolean;
  /** The running turn's blocks. */
  blocks: Block[];
  messages: readonly Message[];
  agentByTool?: ReadonlyMap<string, string>;
  onOpenAgent?: (id: string) => void;
}) {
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
        <div className="live-row">{line}</div>
      )}
      {open && <ToolCard tool={call!} open />}
    </div>
  );
}
