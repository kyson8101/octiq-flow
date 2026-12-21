import { modelFromId } from "./agentProviders";
import type { ChatState } from "./chat";

/** The session to put on a chat's row beside `modelId`, from what the page holds
 * live and what the row kept. While a model switch is pending the old agent can
 * still report its session, so a live one is taken only when the picked model's
 * provider reported it. */
export function rowSession(
  switching: boolean,
  modelId: string | null | undefined,
  live: Pick<ChatState, "sessionId" | "sessionAgent"> | undefined,
  kept: string | undefined,
): string | undefined {
  const picked = modelFromId(modelId ?? null)?.agent;
  const own = !switching || (!!picked && live?.sessionAgent === picked);
  return (own ? live?.sessionId : undefined) ?? kept;
}
