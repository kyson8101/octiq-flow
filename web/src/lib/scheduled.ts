// Scheduled turns: what the page holds of the host's schedule and how it
// words it. The host owns the schedule (`scheduled_turns.rs`); the page only
// shows it and asks for a cancel. Pure: `lib/scheduledFeed` talks to the host.
// See docs/agents/scheduled-turns.md.
import { readTaskBrief } from "./taskBrief";

/** One turn waiting for its time, as `Turn::view` sends it. */
export type ScheduledTurn = {
  id: string;
  chatKey: string;
  /** Epoch milliseconds. */
  runAt: number;
  message: string;
  /** Its send has begun: no longer cancellable. */
  sending: boolean;
  /** Why the last try to send it did not go, when one did not. */
  lastError?: string;
  /** Words between two chats (`docs/agents/chat-messages.md`), not a note the
   *  chat left itself: what the row is called in place of its time. */
  name?: string;
};

export type ScheduledState = {
  byChat: Record<string, ScheduledTurn[]>;
  /** Counts events, so a list read cannot undo what arrived while it was out. */
  rev: number;
  touched: Record<string, number>;
};

export const NO_SCHEDULED: ScheduledState = { byChat: {}, rev: 0, touched: {} };

function readTurn(raw: unknown): ScheduledTurn | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.id !== "string" || typeof r.chatKey !== "string" || typeof r.runAt !== "number") return null;
  return {
    id: r.id,
    chatKey: r.chatKey,
    runAt: r.runAt,
    message: typeof r.message === "string" ? r.message : "",
    sending: r.sending === true,
    lastError: typeof r.lastError === "string" && r.lastError ? r.lastError : undefined,
    name: betweenName(r.between),
  };
}

function betweenName(raw: unknown): string | undefined {
  const between = raw as { kind?: unknown; fromTitle?: unknown } | null | undefined;
  if (between?.kind === "message") return `From ${typeof between.fromTitle === "string" ? between.fromTitle : "another chat"}`;
  return between?.kind === "replies" ? "Other chats" : undefined;
}

function readTurns(raw: unknown): ScheduledTurn[] {
  return Array.isArray(raw) ? raw.map(readTurn).filter((turn): turn is ScheduledTurn => !!turn) : [];
}

/** `chat-scheduled`: every turn one chat has waiting now. */
export function applyScheduledEvent(state: ScheduledState, payload: unknown): ScheduledState {
  const chatKey = (payload as { chatKey?: unknown } | null)?.chatKey;
  if (typeof chatKey !== "string") return state;
  const rev = state.rev + 1;
  const byChat = { ...state.byChat };
  const turns = readTurns((payload as { turns?: unknown }).turns);
  if (turns.length) byChat[chatKey] = turns;
  else delete byChat[chatKey];
  return { byChat, rev, touched: { ...state.touched, [chatKey]: rev } };
}

/** `scheduled_turns_list`, asked when `rev` was `asked`: every chat's. */
export function applyScheduledRead(state: ScheduledState, raw: unknown, asked: number): ScheduledState {
  const newer = (chatKey: string) => (state.touched[chatKey] ?? 0) > asked;
  const byChat: ScheduledState["byChat"] = {};
  for (const turn of readTurns(raw)) {
    if (!newer(turn.chatKey)) (byChat[turn.chatKey] ??= []).push(turn);
  }
  for (const [chatKey, turns] of Object.entries(state.byChat)) {
    if (newer(chatKey)) byChat[chatKey] = turns;
  }
  return { ...state, byChat };
}

/** `09:00` today, `Tomorrow 09:00`, `Tue 09:00` this week, else `3 Jan 09:00`. */
export function scheduledWhen(atMs: number, nowMs: number, locale?: string): string {
  const at = new Date(atMs);
  const now = new Date(nowMs);
  const clock = at.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
  const day = (date: Date) => Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / 86_400_000;
  const ahead = day(at) - day(now);
  if (ahead === 0) return clock;
  if (ahead === 1) return `Tomorrow ${clock}`;
  if (ahead > 1 && ahead < 7) return `${at.toLocaleDateString(locale, { weekday: "short" })} ${clock}`;
  return `${at.toLocaleDateString(locale, { day: "numeric", month: "short" })} ${clock}`;
}

// ---- The delivered turn ----------------------------------------------------

/** The host's turn that delivers a scheduled message. No person's turn id
 *  starts with it (`scheduled_turns::TURN_PREFIX`). */
export const SCHEDULED_TURN_PREFIX = "octiq-scheduled-";
/** The tag its text opens with (`scheduled_delivery.rs`). */
export const SCHEDULED_TAG = "[OctiqFlow scheduled turn]";

/** What a turn the schedule delivers is called, by the tag its text opens
 *  with. The last two carry words between chats (`chat_messages.rs`). */
const TURN_NAMES: [tag: string, name: string][] = [
  [SCHEDULED_TAG, "Scheduled turn"],
  ["[OctiqFlow message from another chat]", "Message from another chat"],
  ["[OctiqFlow answers from other chats]", "Answers from other chats"],
];

export function scheduledTurnName(text: string): string {
  const said = readTaskBrief(text)?.task ?? text;
  return TURN_NAMES.find(([tag]) => said.startsWith(tag))?.[1] ?? "Scheduled turn";
}

export function isScheduledTurn(turnId?: string | null): boolean {
  return typeof turnId === "string" && turnId.startsWith(SCHEDULED_TURN_PREFIX);
}

/** What a host line says about who wrote it, as the message keeps it. */
export function scheduledMark(event: { octiq_origin?: unknown }): { scheduled?: true } {
  return event.octiq_origin === "scheduled" ? { scheduled: true } : {};
}

/** Whether a user message is a turn the agent scheduled. The host's mark says
 *  it, under any id; the id covers a bubble drawn before the mark arrived. */
export function isScheduledMessage(message: { scheduled?: boolean; turnId?: string }): boolean {
  return message.scheduled === true || isScheduledTurn(message.turnId);
}

/** What the delivered turn's host line says: when it was due and how late it
 *  is, from the turn's own first line, and the words the agent got. A lead's
 *  brief and the machine line are left out of those words. */
export function scheduledTurnBubble(text: string, nowMs: number, locale?: string): { label: string; detail: string; text: string } {
  const said = readTaskBrief(text)?.task ?? text;
  const end = said.indexOf("\n");
  const first = end < 0 ? said : said.slice(0, end);
  type Head = { dueAt?: unknown; lateSeconds?: unknown; fromTitle?: unknown; answered?: unknown; chats?: unknown };
  let head = null as Head | null;
  const tag = TURN_NAMES.find(([opens]) => first.startsWith(`${opens} {`))?.[0];
  if (tag) {
    try {
      head = JSON.parse(first.slice(tag.length + 1)) as Head;
    } catch {
      head = null;
    }
  }
  const due = typeof head?.dueAt === "string" ? Date.parse(head.dueAt) : Number.NaN;
  const late = typeof head?.lateSeconds === "number" ? head.lateSeconds : 0;
  return {
    label: scheduledTurnName(said),
    detail: [
      Number.isFinite(due) ? `due ${scheduledWhen(due, nowMs, locale)}` : "",
      late >= 60 ? `${lateWords(late)} late` : "",
      typeof head?.fromTitle === "string" ? head.fromTitle : "",
      typeof head?.answered === "number" && typeof head.chats === "number" ? `${head.answered} of ${head.chats} answered` : "",
    ].filter(Boolean).join(" · "),
    text: head && end >= 0 ? said.slice(end + 1) : said,
  };
}

function lateWords(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  if (minutes < 1440) return `${Math.floor(minutes / 60)} h`;
  return `${Math.floor(minutes / 1440)} d`;
}
