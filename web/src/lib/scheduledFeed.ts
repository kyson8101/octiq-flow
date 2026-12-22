// The scheduled turns one tab holds (`lib/scheduled`), kept in step with the
// host: `scheduled_turns_list` on every connect and the `chat-scheduled` event
// on every create, cancel and send. Nothing polls.
import { bridge } from "./bridge";
import { applyScheduledEvent, applyScheduledRead, NO_SCHEDULED, type ScheduledState, type ScheduledTurn } from "./scheduled";

let state: ScheduledState = NO_SCHEDULED;
let started = false;
const listeners = new Set<() => void>();
const NONE: ScheduledTurn[] = [];

function set(next: ScheduledState) {
  if (next === state) return;
  state = next;
  for (const listener of listeners) listener();
}

function read() {
  const asked = state.rev;
  bridge.invoke<unknown>("scheduled_turns_list").then(
    (answer) => set(applyScheduledRead(state, answer, asked)),
    (problem) => {
      // An older backend has no schedule, which is nothing waiting. Any
      // other failure keeps what is held until the next connect.
      const said = String((problem as { message?: unknown } | null)?.message ?? problem);
      if (!said.includes("not available on this backend")) console.warn("scheduled_turns_list failed", problem);
    },
  );
}

function start() {
  if (started) return;
  started = true;
  bridge.on("chat-scheduled", (payload) => set(applyScheduledEvent(state, payload)));
  bridge.onState((connection) => {
    if (connection === "open") read();
  });
}

export function scheduledSubscribe(listener: () => void): () => void {
  start();
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** One chat's waiting turns: the same array until they change. */
export function scheduledOf(chatKey: string): ScheduledTurn[] {
  start();
  return state.byChat[chatKey] ?? NONE;
}
