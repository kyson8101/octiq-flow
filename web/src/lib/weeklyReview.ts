// The weekly lead review: what Settings reads and sends. The host owns the
// clock, the roster and every fact in a review; the page only shows them and
// sends the three settings and "run this lead now".
import { bridge } from "./bridge";

export type ReviewSettings = { enabled: boolean; weekday: number; minute: number };
export type ReviewLead = {
  id: string; name: string; lastWeek: string | null; lastRunAt: number | null;
  chatId: string | null; skipped: string | null; pending: boolean;
};
export type ReviewState = {
  settings: ReviewSettings; leads: ReviewLead[]; rosterError: string | null; nextAt: number;
};
export type RunNow =
  | { status: "chat"; chatId: string; new: boolean }
  | { status: "skipped"; reason: string }
  | { status: "waiting" };

/** Monday first, matching the host's 0 = Monday. */
export const WEEKDAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"] as const;

export const loadWeeklyReview = () => bridge.invoke<ReviewState>("weekly_review_state");
export const saveWeeklyReview = (settings: ReviewSettings) =>
  bridge.invoke<ReviewSettings>("weekly_review_set", { settings });
export const runWeeklyReview = (leadId: string) =>
  bridge.invoke<RunNow>("weekly_review_run_now", { leadId });

/** 540 → "09:00". */
export function minuteToTime(minute: number): string {
  const clamped = Math.min(1439, Math.max(0, Math.trunc(minute)));
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(Math.floor(clamped / 60))}:${two(clamped % 60)}`;
}

/** "09:00" → 540; anything that is not a full HH:MM is null, never a guess. */
export function timeToMinute(time: string): number | null {
  const match = /^(\d{2}):(\d{2})$/.exec(time);
  if (!match) return null;
  const hours = Number(match[1]);
  const minutes = Number(match[2]);
  return hours < 24 && minutes < 60 ? hours * 60 + minutes : null;
}

/** What the person is told about a lead's last run: only host facts. */
export function lastRunText(lead: ReviewLead, now: Date = new Date()): string {
  if (lead.skipped) return `Skipped: ${lead.skipped}`;
  if (lead.pending) return "Starting…";
  if (lead.lastRunAt == null) return "Not run yet";
  const when = new Date(lead.lastRunAt);
  const sameDay = when.toDateString() === now.toDateString();
  const day = sameDay ? "Today" : when.toLocaleDateString(undefined, { month: "short", day: "numeric" });
  return `${day}, ${when.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}`;
}

/** The next slot, in the person's words. */
export function nextRunText(state: Pick<ReviewState, "settings" | "nextAt">): string {
  if (!state.settings.enabled) return "Off";
  const when = new Date(state.nextAt);
  return `${WEEKDAYS[(when.getDay() + 6) % 7]} ${when.toLocaleDateString(undefined, { month: "short", day: "numeric" })}, ${minuteToTime(when.getHours() * 60 + when.getMinutes())}`;
}
