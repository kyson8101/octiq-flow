// One turn delivered to one NAMED chat: what a send does once it knows which
// chat it is for and what that chat runs with. The composer's send and an
// answer given from the action drawer both come through here, so a chat is
// sent to, started or resumed in exactly one way, whether or not it is the one
// on screen. Nothing here reads or moves the page's pickers, draft or open chat.
import { accessFor, effortFor, modelFromId, type AccessLevel, type Effort, type ModelChoice } from "./agentProviders";
import { keyFor, type Workspace } from "./appHelpers";
import { addUserTurn, type ChatState } from "./chat";
import { chatSessionFor } from "./chatRecord";
import { leadThreadAgent } from "./leadThreads";
import { unconfirmedSend } from "./messageQueue";
import { modelHandoff } from "./modelHandoff";
import { startOrSend } from "./startOrSend";
import { rewriteConversation, shortTitle, type Conversation } from "./store";
import type { LaunchPlan } from "./taskEnvironment";

export type TurnSettings = { model: ModelChoice; access: AccessLevel; effort: Effort | undefined; lite: boolean };

export type TurnTarget = {
  id: string;
  project: Workspace;
  settings: TurnSettings;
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

export async function deliverTurn(
  host: TurnHost,
  target: TurnTarget,
  message: TurnMessage,
  prepare?: (held: Conversation | undefined, recordedCwd: string | undefined) => Promise<Preparation>,
): Promise<Delivery> {
  const { id, project, leadCurrent } = target;
  const { model, access, effort, lite } = target.settings;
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
  if (switchingModel && !host.holds(id) && !host.onScreen(id)) {
    return { ok: false, reason: "This chat's model was just changed. Open it to send." };
  }
  const handoff = switchingModel ? modelHandoff(host.state(id)?.messages ?? []) : undefined;
  host.remember(id, { projectId: project.id, modelId: model.id, access, effort });
  host.patch(id, (s) => addUserTurn(s, text, message.attached, undefined, turnId));
  host.sending.add(turnId);
  const fail = (error: unknown, refused = false, live?: boolean): Delivery => {
    host.patch(id, (s) => unconfirmedSend(s, turnId, error, live ?? host.running(id), refused));
    return { ok: false, reason: said(error) };
  };
  try {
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
      sessionId: host.state(id)?.sessionId ?? held?.sessionId,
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

    if (prepared.error) return fail(prepared.error);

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
    const resume = switchingModel ? null : chatSessionFor(host.state(id), held);

    // Speaking into a chat whose record this page does not hold. One on screen
    // is read first, so this turn's events do not fold onto a hole; one that
    // is not is left alone, and opening it reads the record. A brand-new chat
    // has no record, so it is simply ours.
    if (!host.holds(id) && !stored) {
      if (resume || held?.messages.length || held?.sessionId) await host.catchUp(id, held?.seq).catch(() => {});
      else host.own(id);
    }

    if (leadCurrent && !leadCurrent()) return fail(CHECKING_WITH_SERVER);
    // Only a turn that was there before this send may keep the composer busy
    // if the send fails.
    const wasRunning = host.running(id);
    host.setRunning(id, true);
    // Already running (another tab, a session that outlived a crash, or another
    // start still in progress): talk to it. A model switch never does.
    const outcome = await startOrSend({
      start: () => host.invoke("chat_start", {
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
        // The agent picks its own context back up.
        resume,
      }),
      send: switchingModel ? undefined : () => host.invoke("chat_send", { key, text, images, turnId, safetyBlock }),
      current: leadCurrent ?? undefined,
    });
    if (outcome.ok) {
      if (switchingModel) host.handoffDone(id);
      return { ok: true };
    }
    // A refusal is definite: the host has no session for this chat, so no live
    // turn exists whatever the page believed.
    const failed = fail(outcome.error, outcome.refused, outcome.refused ? false : wasRunning);
    host.setRunning(id, false);
    return failed;
  } finally {
    host.sending.delete(turnId);
    void host.syncQueue(id).catch(() => {});
  }
}

export type TargetFacts = {
  conversation: Conversation | undefined;
  /** What this tab last ran the chat with. The stored row comes first. */
  meta: ChatMetaEntry | undefined;
  stateCwd: string | undefined;
  projects: readonly Workspace[];
  worker: boolean;
  completing: boolean;
  deleted: boolean;
  lite: boolean;
  /** Set for the chat on screen: its pickers ARE its settings. */
  open: TurnSettings | null;
  leadToken: (agentId: string) => (() => boolean) | null;
};

/** What chat `id` is sent with, from that chat's own records, or why this page
 *  cannot say. Derived the way opening the chat derives it; never guessed. */
export function turnTarget(id: string, facts: TargetFacts): { ok: true; target: TurnTarget } | { ok: false; reason: string } {
  const no = (reason: string) => ({ ok: false as const, reason });
  const held = facts.conversation;
  if (facts.deleted) return no("This chat was deleted, so it cannot be answered.");
  if (facts.worker) return no("This is a worker chat. It takes instructions through its main chat.");
  if (!held) return no("This chat is not in this browser's list, so its settings are not known here.");
  if (facts.completing) return no("This chat is being completed. Open it to answer.");
  const project = facts.projects.find((item) => item.id === held.projectId);
  if (!project) return no("This chat's project is not on this page. Open the chat to answer.");
  if (!held.cwd && !facts.stateCwd) return no("This chat has no recorded folder yet. Open it to answer.");
  let settings = facts.open;
  if (!settings) {
    const model = modelFromId(held.modelId ?? facts.meta?.modelId ?? null);
    if (!model) return no("This chat has no recorded model. Open it to answer.");
    const effort = (held.effort ?? facts.meta?.effort) as Effort | undefined;
    settings = {
      model,
      access: accessFor(model.agent, (held.permission ?? facts.meta?.access ?? "read") as AccessLevel),
      effort: effort ? effortFor(model.agent, effort) : undefined,
      lite: facts.lite,
    };
  }
  const agent = leadThreadAgent(held) ?? (id.startsWith("lead-") ? id.slice(5) : null);
  const leadCurrent = agent ? facts.leadToken(agent) : null;
  if (agent && !leadCurrent) return no(CHECKING_WITH_SERVER);
  return { ok: true, target: { id, project, settings, leadCurrent } };
}
