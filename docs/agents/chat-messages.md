# One chat managing the others of its project

`chats_list` and `chats_send` (`agent_chat/chat_messages.rs`, `/hook/chats`)
let the person run their other chats from one: see how each is, and tell
several of them something at once. Stopping or completing a chat from another
one is not built; the person does that in the chat itself.

## Who may, and what they reach

- The chat's own agent, of a listed chat. A worker is refused by durable
  identity (`is_worker_chat`), an added agent by its process key.
- Only chats of the **same project**. Never itself, a worker's chat (its
  coordinator instructs it) or a registered agent's own thread. A head chat on
  "All projects" lives in General, so it reaches General's chats only.
- `chats_list` reads what the host already holds: turn state, cards, queue,
  jobs, and the last git verification (`chat_task::remembered`). It runs no git
  command and needs no approval.

## Nothing is sent before the Allow

`chats_send` raises ONE card for the batch (`permission::ask`, `once`), with
every chat, its access level and the exact words. The person can untick chats:

- The card's `tool_input` carries `batch` (an id) and `chatMessages` (the
  rows). `lib/chatPicks` draws the rows only when every field is one it knows;
  otherwise the card shows the `change` text, which holds the same words.
- The page answers `permission_decide` with `chosen`, the ids left ticked.
  `permission::decide_chosen` keeps it before the answer goes, and the asking
  call takes it with `take_chosen`. No `chosen` means the whole card.
- After the Allow every chat is looked up again. One that was renamed, moved,
  deleted or given another level since stops the whole batch: what was allowed
  is what was on the card.
- The batch is one save (`scheduled_turns::Store::post`): all of it, or none.

## A message is a scheduled turn

There is no second delivery path. Each message is a `Turn` with
`between: message`, due at once, so everything in `scheduled-turns.md` holds:
it queues behind a busy chat, starts a closed one on its own recorded settings,
survives a restart, is sent once, and can be cancelled from its row. The limits
on what an agent schedules for itself (60 seconds ahead, five waiting) do not
apply to it, and it is not counted in them.

**It is never the person's word.** The line carries the schedule's origin mark,
the text opens with `[OctiqFlow message from another chat]` and says it
approves nothing, and history readers name the speaker "Message from another
chat". Cards and access in the target chat are unchanged.

**No loops.** A chat whose turn in hand carries such a message is refused
`chats_send` (`require_own_turn`, by the turn's id). What else is needed goes
in its closing words.

## The answers come back once

The batch's last turn, `between: replies`, belongs to the sending chat and is
due when every message has an answer, or after 60 minutes with what there is.
`collect_replies` runs on each sweep before `claim_due`:

- A message still scheduled, queued, held by a provider card or in hand is
  left alone. That check reads memory only.
- Otherwise the record says what became of it: the closing words
  (`Answered`), a turn that failed or was stopped (`CutShort`), or
  `NotDelivered`. The record can be large, so an answer that is not there yet
  is looked for again after 15 seconds, not at every sweep.
- An answer is kept in the schedule's file, so a restart loses none.

The turn that brings them back quotes each chat's words, cut at 3,000
characters, and says they are not the person's. An answer that comes after the
60 minutes is not brought back; the text says to use `read_conversation`.
