// One turn delivered to one NAMED chat: what a send does once it knows which
// chat it is for and what that chat runs with. The composer's send and an
// answer given from the action drawer both come through here, so a chat is
// sent to, started or resumed in exactly one way, whether or not it is the one
// on screen. Nothing here reads or moves the page's pickers, draft or open chat.
import type { AccessLevel, Effort, ModelChoice } from "./agentProviders";
import { keyFor, type Workspace } from "./appHelpers";
import { addUserTurn, type ChatState } from "./chat";
import { chatSessionFor } from "./chatRecord";
import { leadThreadAgent } from "./leadThreads";
import { dropUnsentTurn, unconfirmedSend } from "./messageQueue";
import { modelHandoff } from "./modelHandoff";
import { cardRefusal } from "./safetyAnswer";
import { startOrSend } from "./startOrSend";
import { rewriteConversation, shortTitle, type Conversation } from "./store";
import type { LaunchPlan } from "./taskEnvironment";
import { rowSession } from "./rowSession";

export type TurnSettings = { model: ModelChoice; access: AccessLevel; effort: Effort | undefined; lite: boolean };

export type TurnTarget = {
  id: string;
  project: Workspace;
  /** What the chat on screen is set to by its pickers. Null for any other
   *  chat: the host says what it runs as (`chat_start_recorded`). */
  settings: TurnSettings | null;
  /** For a lead thread: false once the host's word on the lead has moved. */
  leadCurrent: (() => boolean) | null;
};

export type TurnMessage = {
  text: string;
  /** What the person typed, which is what names a new chat. */
  typed: string;
  images: string[];
  attached: { path: string; name: string; isImage: boolean }[];
  turnId: string;
  safetyBlock?: string;
};

/** A new chat's first send: where it runs, and what was planned. */
export type Preparation = { cwd?: string; launch?: LaunchPlan; error?: unknown };

export type ChatMetaEntry = { projectId: string; modelId: string; access: AccessLevel; effort?: Effort };

export type TurnHost = {
  invoke: (command: string, args: Record<string, unknown>) => Promise<unknown>;
  state: (id: string) => ChatState | undefined;
  conversation: (id: string) => Conversation | undefined;
  patch: (id: string, fn: (state: ChatState) => ChatState) => void;
  /** The chat this tab is showing, in the main pane or beside it. */
  onScreen: (id: string) => boolean;
  /** This page holds the chat's record from the beginning. */
  holds: (id: string) => boolean;
  own: (id: string) => void;
  catchUp: (id: string, seq?: number) => Promise<unknown>;
  remember: (id: string, meta: ChatMetaEntry) => void;
  switching: (id: string) => Promise<unknown> | undefined;
  handoffPending: (id: string) => boolean;
  handoffDone: (id: string) => void;
  /** Write the chat's row to the list and the host's index. */
  record: (activity: Conversation) => void;
  running: (id: string) => boolean;
  setRunning: (id: string, on: boolean) => void;
  sending: Set<string>;
  syncQueue: (id: string) => Promise<unknown>;
};

export type Delivery = { ok: true } | { ok: false; reason: string };

export const CHECKING_WITH_SERVER = "Checking with the server. Send again in a moment.";

const said = (error: unknown) => String((error as Error)?.message ?? error);

/** How the host ends a refusal the person can act on by opening the chat. */
const OPEN_IT = "Open the chat to answer";
/** A server from before this page: it has no such command, and recorded nothing. */
export const SERVER_TOO_OLD =
  "The server is older than this page and cannot send to a chat that is not open. Open the chat to answer, or update the server.";


export async function deliverTurn(
  host: TurnHost,
  target: TurnTarget,
  message: TurnMessage,
  prepare?: (held: Conversation | undefined, recordedCwd: string | undefined) => Promise<Preparation>,
): Promise<Delivery> {
  const { id, project, leadCurrent } = target;
  // Null for a chat this page is not showing. Its row can be any age (a level
  // lowered since, a folder moved, a session forgotten), so nothing of it is
  // sent or written: the page names the chat and the words.
  const settings = target.settings;
  const { text, images, turnId, safetyBlock } = message;
  const key = keyFor(id);

  // A model choice is immediate in the UI, but a provider process may still be
  // finishing its shutdown. A fast send must not fall through to that one.
  const switchTask = host.switching(id);
  if (switchTask) {
    try {
      await switchTask;
    } catch {
      return { ok: false, reason: "The model change did not finish. Nothing was sent." };
    }
  }
  const switchingModel = host.handoffPending(id);
  // The handoff is written from the chat's words; a page that no longer holds
  // them would start the new model with a partial account of the chat.
  if (switchingModel && (!settings || (!host.holds(id) && !host.onScreen(id)))) {
    return { ok: false, reason: "This chat's model was just changed. Open it to send." };
  }
  const handoff = switchingModel ? modelHandoff(host.state(id)?.messages ?? []) : undefined;
  if (settings) host.remember(id, { projectId: project.id, modelId: settings.model.id, access: settings.access, effort: settings.effort });
  host.patch(id, (s) => addUserTurn(s, text, message.attached, undefined, turnId));
  host.sending.add(turnId);
  const fail = (error: unknown, refused = false, live?: boolean): Delivery => {
    const running = live ?? host.running(id);
    // A safety card takes one turn. Refused as taken, these words were never a
    // message of the chat's.
    host.patch(id, (s) => safetyBlock && cardRefusal(error)
      ? dropUnsentTurn(s, turnId, running)
      : unconfirmedSend(s, turnId, error, running, refused));
    return { ok: false, reason: said(error) };
  };
  // Write the row and say how a chat at this page's settings is started. A
  // string is why it must not be started at all.
  const atPageSettings = async ({ model, access, effort, lite }: TurnSettings) => {
    const held = host.conversation(id);
    const recordedCwd = held?.cwd ?? host.state(id)?.cwd;
    // A selected project is prepared by OctiqFlow before the provider sees the
    // first turn. A failed preparation records no cwd, so retrying comes here
    // again instead of silently starting in the parent checkout.
    const prepared = prepare ? await prepare(held, recordedCwd) : {};
    const launchCwd = prepared.cwd ?? recordedCwd ?? project.primary_path ?? "";
    // A chat this page neither holds nor shows keeps the words its row already
    // has: what is in memory for it is only this turn.
    const stored = !!held && !host.holds(id) && !host.onScreen(id);

    // Put the chat in the index NOW, before the agent is even started. The
    // host deletes, at every start, any transcript no index entry points at.
    const startedAt = Date.now();
    const activity: Conversation = rewriteConversation(held, {
      ...(held ?? ({} as Conversation)),
      id,
      projectId: project.id,
      // A chat is named after the FIRST thing asked in it.
      title: held?.title ?? shortTitle(message.typed),
      latestResponse: held?.latestResponse,
      customTitle: held?.customTitle,
      sessionId: rowSession(switchingModel, model.id, host.state(id), held?.sessionId),
      cwd: prepared.error ? held?.cwd : launchCwd,
      messages: stored ? held.messages : host.state(id)?.messages ?? held?.messages ?? [],
      modelId: model.id,
      permission: access,
      effort,
      createdAt: held?.createdAt ?? startedAt,
      updatedAt: startedAt,
      pinned: held?.pinned ?? false,
      generation: held?.generation,
      launch: held?.launch ?? prepared.launch,
    });
    host.record(activity);

    return {
      failed: prepared.error,
      start: async () => {
        // The agent picks its own context back up.
        const resume = switchingModel ? null : chatSessionFor(host.state(id), held);
        // Speaking into a chat whose record this page does not hold. One on
        // screen is read first, so this turn's events do not fold onto a hole;
        // one that is not is left alone, and opening it reads the record. A
        // brand-new chat has no record, so it is simply ours.
        if (!host.holds(id) && !stored) {
          if (resume || held?.messages.length || held?.sessionId) await host.catchUp(id, held?.seq).catch(() => {});
          else host.own(id);
        }
        return () => host.invoke("chat_start", {
          key,
          cwd: launchCwd,
          // Where the host may continue this chat when `cwd` has been removed
          // and cannot be rebuilt (`chat_recover.rs`).
          fallbackCwd: project.primary_path ?? null,
          // The project's other folders, so the agent can reach all of it.
          extraDirs: project.paths ?? [],
          env: project.env ?? {},
          agent: model.agent,
          model: model.flag || null,
          access,
          effort,
          lite,
          images,
          prompt: text,
          handoff: handoff ?? null,
          turnId,
          safetyBlock,
          resume,
        });
      },
    };
  };

  try {
    const page = settings ? await atPageSettings(settings) : null;
    if (page?.failed) return fail(page.failed);

    // Already running: this is the next turn of a conversation in flight.
    if (!switchingModel && host.running(id)) {
      try {
        if (leadCurrent && !leadCurrent()) return fail(CHECKING_WITH_SERVER);
        await host.invoke("chat_send", { key, text, images, turnId, safetyBlock });
        return { ok: true };
      } catch (error) {
        if (!said(error).includes("no such chat")) return fail(error);
        // The process exited during the send. Resume below; if its reaper has
        // already replaced it, the collision path sends to that one.
      }
    }

    // No process yet: a new chat, or one being picked back up.
    const start = page
      ? await page.start()
      : () => host.invoke("chat_start_recorded", { key, prompt: text, turnId, safetyBlock });

    if (leadCurrent && !leadCurrent()) return fail(CHECKING_WITH_SERVER);
    // Only a turn that was there before this send may keep the composer busy
    // if the send fails.
    const wasRunning = host.running(id);
    host.setRunning(id, true);
    // Already running (another tab, a session that outlived a crash, or another
    // start still in progress): talk to it. A model switch never does.
    const outcome = await startOrSend({
      start,
      send: switchingModel ? undefined : () => host.invoke("chat_send", { key, text, images, turnId, safetyBlock }),
      current: leadCurrent ?? undefined,
    });
    if (outcome.ok) {
      if (switchingModel) host.handoffDone(id);
      return { ok: true };
    }
    const tooOld = !page && said(outcome.error).includes("not available on this backend");
    const error = tooOld ? SERVER_TOO_OLD : outcome.error;
    // A refusal is definite: the host has no session for this chat, so no live
    // turn exists whatever the page believed. The host's own words for a chat
    // it will not start from its records are definite too: nothing was sent.
    const refused = outcome.refused || (!page && said(error).includes(OPEN_IT));
    const failed = fail(error, refused, refused ? false : wasRunning);
    host.setRunning(id, safetyBlock && cardRefusal(error) ? wasRunning : false);
    return failed;
  } finally {
    host.sending.delete(turnId);
    void host.syncQueue(id).catch(() => {});
  }
}

export type TargetFacts = {
  conversation: Conversation | undefined;
  projects: readonly Workspace[];
  worker: boolean;
  completing: boolean;
  deleted: boolean;
  /** Set for the chat on screen: its pickers ARE its settings. */
  open: TurnSettings | null;
  leadToken: (agentId: string) => (() => boolean) | null;
};

/** Whether this page can send to chat `id`, and what it says about it. Only the
 *  chat on screen has settings here; for any other the host's records speak. */
export function turnTarget(id: string, facts: TargetFacts): { ok: true; target: TurnTarget } | { ok: false; reason: string } {
  const no = (reason: string) => ({ ok: false as const, reason });
  const held = facts.conversation;
  if (facts.deleted) return no("This chat was deleted, so it cannot be answered.");
  if (facts.worker) return no("This is a worker chat. It takes instructions through its main chat.");
  if (!held) return no("This chat is not in this browser's list, so it cannot be answered from here.");
  if (facts.completing) return no("This chat is being completed. Open it to answer.");
  const project = facts.projects.find((item) => item.id === held.projectId);
  if (!project) return no("This chat's project is not on this page. Open the chat to answer.");
  const agent = leadThreadAgent(held) ?? (id.startsWith("lead-") ? id.slice(5) : null);
  const leadCurrent = agent ? facts.leadToken(agent) : null;
  if (agent && !leadCurrent) return no(CHECKING_WITH_SERVER);
  return { ok: true, target: { id, project, settings: facts.open, leadCurrent } };
}
