// What a chat runs as (access level, model, effort) is the host's record, and
// only a choice by the person changes it: a page's save never does. So the
// page says each choice itself, together with what it showed when the choice
// was made. A raise or a change made against something that has since changed
// elsewhere is answered with what the host holds, and nothing is written.

import { accessFor, type AccessLevel, type Effort, type Provider } from "./agentProviders";
import { raiseNotRecorded } from "./accessRaise";

export type ChatSettings = {
  access?: AccessLevel;
  modelId?: string;
  effort?: Effort;
  /** Only in the answer to an outdated choice of model: the session the chat
   *  still holds, which the page had put aside for the new one. */
  sessionId?: string | null;
};

type Field = "access" | "modelId" | "effort";
type Invoke = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;

export function createChatSettings(invoke: Invoke) {
  /** What the host was last heard to hold, or has just been asked to. */
  const heard = new Map<string, ChatSettings>();
  const choosing = new Map<string, number>();
  const count = (id: string, fields: readonly Field[], by: number) => {
    for (const field of fields) choosing.set(`${id} ${field}`, (choosing.get(`${id} ${field}`) ?? 0) + by);
  };
  const keep = (id: string, settings: ChatSettings) => heard.set(id, { ...heard.get(id), ...settings });

  return {
    /** A row as the host said it. Answers what changed there since the page
     *  last heard, for the page to show; a field being chosen right now is
     *  left to the answer to that choice. */
    hear(id: string, row: ChatSettings): ChatSettings | null {
      const before = heard.get(id) ?? {};
      const changed: ChatSettings = {};
      const free = (field: Field) => !choosing.get(`${id} ${field}`);
      if (row.access && row.access !== before.access && free("access")) changed.access = row.access;
      if (row.modelId && row.modelId !== before.modelId && free("modelId")) changed.modelId = row.modelId;
      if (row.effort && row.effort !== before.effort && free("effort")) changed.effort = row.effort;
      if (Object.keys(changed).length === 0) return null;
      keep(id, changed);
      return changed;
    },

    /** Choose a level. `shown` is what the control showed. Answers the level
     *  the host holds when the choice was outdated, so not taken. */
    async chooseAccess(
      id: string, key: string, agent: Provider, shown: AccessLevel, level: AccessLevel,
    ): Promise<AccessLevel | null> {
      const before = heard.get(id)?.access;
      // A provider that offers no such level shows a narrower one for it.
      // Anything else the control showed is what the person had seen: a tab
      // that has not heard of a lowering says the higher level, and a raise
      // from it is refused.
      const seen = before && accessFor(agent, before) === shown ? before : shown;
      keep(id, { access: level });
      count(id, ["access"], 1);
      try {
        const answer = (await invoke("chat_set_access", { key, access: level, seen })) as
          { outdated?: AccessLevel } | null;
        if (!answer?.outdated) return null;
        keep(id, { access: answer.outdated });
        return answer.outdated;
      } catch (err) {
        if (raiseNotRecorded(String((err as Error)?.message ?? err))) keep(id, { access: before });
        throw err;
      } finally {
        count(id, ["access"], -1);
      }
    },

    /** Choose a model, an effort, or both. Answers what the host holds when
     *  the choice was outdated, so not taken. */
    async chooseRuntime(
      id: string, key: string,
      choice: { modelId?: string; effort?: Effort },
      shown: { modelId: string; effort: Effort },
    ): Promise<ChatSettings | null> {
      const before = heard.get(id) ?? {};
      const fields: Field[] = [];
      if (choice.modelId) fields.push("modelId");
      if (choice.effort) fields.push("effort");
      if (fields.length === 0) return null;
      keep(id, choice);
      count(id, fields, 1);
      try {
        const answer = (await invoke("chat_choose_runtime", {
          key,
          modelId: choice.modelId ?? null,
          seenModelId: choice.modelId ? before.modelId ?? shown.modelId : null,
          effort: choice.effort ?? null,
          seenEffort: choice.effort ? before.effort ?? shown.effort : null,
        })) as { outdated?: { modelId: string | null; effort: Effort | null; sessionId: string | null } } | null;
        if (!answer?.outdated) return null;
        const { modelId, effort, sessionId } = answer.outdated;
        const held: ChatSettings = { ...(modelId && { modelId }), ...(effort && { effort }) };
        keep(id, held);
        return { ...held, sessionId };
      } catch (err) {
        // A backend from before this command records the choice from the
        // chat's next save.
        if (String((err as Error)?.message ?? err).includes("is not available on this backend")) return null;
        keep(id, { modelId: before.modelId, effort: before.effort });
        throw err;
      } finally {
        count(id, fields, -1);
      }
    },
  };
}
