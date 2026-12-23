// The rows of a `chats_send` card: which chats an agent wants to message and
// the exact words for each, which the person can untick one by one. The host
// builds them (`agent_chat/chat_messages.rs`); the page only draws them and
// says which are left. See docs/agents/chat-messages.md.
import { accessLabel, PROVIDERS, type AccessLevel, type Provider } from "./agentProviders";

export type ChatPick = {
  chat: string;
  title: string;
  /** Where the chat is and what its agent may do, in the card's words. */
  facts: string;
  message: string;
};

const KEYS = ["chat", "title", "agent", "access", "state", "message"];

/** The rows, or null when any of them is not exactly what the card draws:
 *  they replace the card's text, so nothing in them may go unseen. */
export function chatPicks(input: Record<string, unknown> | null | undefined): ChatPick[] | null {
  const raw = input?.chatMessages;
  if (typeof input?.batch !== "string" || !Array.isArray(raw) || raw.length === 0) return null;
  const picks: ChatPick[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object") return null;
    const row = item as Record<string, unknown>;
    if (Object.keys(row).some((key) => !KEYS.includes(key))) return null;
    const { chat, title, agent, access, state, message } = row;
    if (typeof chat !== "string" || typeof title !== "string" || typeof state !== "string" || typeof message !== "string") return null;
    const known = PROVIDERS.some((provider) => provider.id === agent);
    const level = typeof access !== "string" ? "access not set"
      : known ? accessLabel(agent as Provider, access as AccessLevel) : access;
    picks.push({ chat, title, facts: `${state} · ${level}`, message });
  }
  return new Set(picks.map((pick) => pick.chat)).size === picks.length ? picks : null;
}
