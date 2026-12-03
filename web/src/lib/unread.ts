// Whether a chat has activity nobody has acknowledged.
//
// `readAt` lives on the server's index (`chat_index::mark_read`), so it is one
// fact shared by every device — a chat read on the phone is not still flagged
// unread on the laptop. It says how far the activity has been SEEN: it is an
// `updatedAt` this page showed, never this device's own clock. `updatedAt`
// moves on a user SEND too (see the field's own doc comment in store.ts), and
// the chat is on screen for that, so the send is marked read as it shows.
//
// The one case this cannot settle by itself is the chat CURRENTLY on screen.
// Its `updatedAt` can outrun `readAt` in the gap between an agent's reply
// landing and this device's own mark-read call actually reaching the server
// (queued, retried — see `lib/chatIndex`). So the caller always says which
// chat is open right now, in THIS tab, and that one reads as read regardless
// of the race.
import type { Conversation } from "./store";

/** How far showing a chat reads it: to the activity shown, and no further.
 *  The host stamps a turn's end with its own clock. A mark taken from a device
 *  running ahead would sit over turns nobody has seen; one from a device
 *  running behind would leave the chat unread, written again every render. */
export function readStamp(updatedAt: number): number {
  return updatedAt;
}

/** A chat with activity since it was last opened, on any device.
 *  `currentId` is whichever chat is on screen in this tab right now. */
export function isUnread(conversation: Conversation, currentId: string | null): boolean {
  if (conversation.id === currentId) return false;
  const since = conversation.readAt ?? conversation.createdAt;
  return conversation.updatedAt > since;
}
