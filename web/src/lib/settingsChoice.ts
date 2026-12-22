// The access level a chat runs at is the host's record, and only a choice by
// the person changes it: a page's save never does. So the page says each
// choice itself, together with the level it showed when the choice was made. A
// raise made against a level that has since changed elsewhere is answered with
// what the host holds, and nothing is written.

import { accessFor, type AccessLevel, type Provider } from "./agentProviders";
import { raiseNotRecorded } from "./accessRaise";

type Invoke = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;

export function createChatSettings(invoke: Invoke) {
  /** The level the host was last heard to hold, or has just been asked to. */
  const heard = new Map<string, AccessLevel | undefined>();
  const choosing = new Map<string, number>();
  const count = (id: string, by: number) => choosing.set(id, (choosing.get(id) ?? 0) + by);

  return {
    /** A level as the host said it. Answers it when it changed there since the
     *  page last heard, for the page to show; while one is being chosen it is
     *  left to the answer to that choice. */
    hear(id: string, level: AccessLevel | undefined): AccessLevel | null {
      if (!level || level === heard.get(id) || choosing.get(id)) return null;
      heard.set(id, level);
      return level;
    },

    /** Choose a level. `shown` is what the control showed. Answers the level
     *  the host holds when the choice was outdated, so not taken. */
    async chooseAccess(
      id: string, key: string, agent: Provider, shown: AccessLevel, level: AccessLevel,
    ): Promise<AccessLevel | null> {
      const before = heard.get(id);
      // A provider that offers no such level shows a narrower one for it.
      // Anything else the control showed is what the person had seen: a tab
      // that has not heard of a lowering says the higher level, and a raise
      // from it is refused.
      const seen = before && accessFor(agent, before) === shown ? before : shown;
      heard.set(id, level);
      count(id, 1);
      try {
        const answer = (await invoke("chat_set_access", { key, access: level, seen })) as
          { outdated?: AccessLevel } | null;
        if (!answer?.outdated) return null;
        heard.set(id, answer.outdated);
        return answer.outdated;
      } catch (err) {
        if (raiseNotRecorded(String((err as Error)?.message ?? err))) heard.set(id, before);
        throw err;
      } finally {
        count(id, -1);
      }
    },
  };
}
