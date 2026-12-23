// One quiet row for each turn the agent scheduled for this chat, in the group
// above the composer (`ChatStatus`): when it fires, what it says, and Cancel.
// The host owns the schedule; a row leaves only when the host says so
// (`chat-scheduled`). See docs/agents/scheduled-turns.md.
import { useEffect, useId, useState, useSyncExternalStore } from "react";
import { bridge } from "../lib/bridge";
import { once, useInFlight } from "../lib/inFlight";
import { dropHeld, repeatsAnother } from "../lib/pressGuard";
import { scheduledWhen, type ScheduledTurn } from "../lib/scheduled";
import { scheduledOf, scheduledSubscribe } from "../lib/scheduledFeed";
import { StatusChevron } from "./ChatStatus";
import { ClockIcon } from "./TaskMeter";

export function ScheduledRows({ chatKey }: { chatKey: string }) {
  const turns = useSyncExternalStore(scheduledSubscribe, () => scheduledOf(chatKey));
  // "Tomorrow" stops being true at midnight with nothing else changing.
  const [, tick] = useState(0);
  const waiting = turns.length > 0;
  useEffect(() => {
    if (!waiting) return;
    const timer = window.setInterval(() => tick((n) => n + 1), 60_000);
    return () => window.clearInterval(timer);
  }, [waiting]);

  if (!waiting) return null;
  const now = Date.now();
  return (
    <div className="scheduled-rows" role="group" aria-label="Scheduled turns">
      {turns.map((turn) => <ScheduledRow key={turn.id} turn={turn} now={now} />)}
    </div>
  );
}

export function ScheduledRow({ turn, now }: { turn: ScheduledTurn; now: number }) {
  const [open, setOpen] = useState(false);
  const [refused, setRefused] = useState("");
  const panel = useId();
  const flight = `scheduled:${turn.id}`;
  const flying = useInFlight(flight);
  const when = turn.name ?? (turn.runAt <= now ? `Due ${scheduledWhen(turn.runAt, now)}` : scheduledWhen(turn.runAt, now));

  const cancel = () => {
    setRefused("");
    void once(flight, () => bridge.invoke("scheduled_turn_cancel", { key: turn.chatKey, id: turn.id }))
      .catch((problem) => setRefused(String((problem as { message?: unknown } | null)?.message ?? problem)));
  };

  return (
    <div className="scheduled-row">
      <div className="status-row">
        <button type="button" className="status-row-main" aria-expanded={open} aria-controls={panel}
          onClick={() => setOpen((value) => !value)}>
          <span className="status-row-icon" aria-hidden="true"><ClockIcon /></span>
          <span className="status-row-label">{when}</span>
          <span className="status-row-text">{turn.message}</span>
          <StatusChevron />
        </button>
        {turn.sending
          ? <span className="scheduled-row-state" role="status">Sending…</span>
          : <button type="button" className="scheduled-cancel" aria-label={turn.name ? `Cancel: ${turn.name}` : `Cancel the scheduled turn for ${when}`}
              aria-disabled={flying || undefined} onKeyDown={dropHeld}
              onClick={(event) => {
                // A row above that leaves moves this button under the same
                // finger: that second press cancels nothing.
                if (flying || repeatsAnother(event)) { event.preventDefault(); return; }
                cancel();
              }}>Cancel</button>}
      </div>
      {refused && <p className="scheduled-row-refusal" role="alert">{refused}</p>}
      {open && (
        <div className="status-row-panel scheduled-row-panel" id={panel}>
          <p>{turn.message}</p>
          {turn.lastError && <p>Not sent yet, trying again: {turn.lastError}</p>}
        </div>
      )}
    </div>
  );
}
