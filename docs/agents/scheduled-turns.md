# Scheduled turns

An agent in a chat can set one turn for its own chat at a later time. The host
owns the schedule, so it outlives the agent's process, the idle reaper and a
server restart. Claude's `CronCreate` does not, and `codex exec` has nothing of
the kind.

Decided by the person, not open: v1 is **one-shot only** (no recurring, no
cron), it **takes effect at once** with no approval card, and an agent
schedules **its own chat** only.

| Part | Where |
| --- | --- |
| Store (`<profile dir>/scheduled-turns.json`) | `scheduled_turns.rs` |
| Tool calls, sweep, delivery, cancel lines | `agent_chat/scheduled_delivery.rs` |
| Hook `POST /hook/schedule` | `web.rs` `schedule_handler` |
| Page commands `scheduled_turns_list`, `scheduled_turn_cancel`, the 2 s sweep | `dispatch.rs` |
| Tools `schedule_turn`, `schedule_list`, `schedule_cancel` | `scripts/mcp/octiq-ask.cjs` |
| Rows above the composer, host-turn label | `components/ScheduledRows.tsx`, `lib/scheduled.ts`, `lib/scheduledFeed.ts` |

## Tool shape and limits

- `schedule_turn {message, at | inMinutes}`: exactly one of `at` (ISO-8601 with
  an offset) or `inMinutes` (a whole number). Answers `{id, runAt}` in local
  time. `schedule_list` answers `{now, pending}`; `schedule_cancel {id}`.
- At least 60 s ahead, at most 30 days ahead, at most 5 pending per chat, a
  message of at most 4,000 characters.
- Refused, before anything is read or written: a worker (by durable identity,
  `is_worker_chat`), a room seat (`session_key != chat_key`) and a chat that is
  not in the chat list. Lead threads and normal chats may schedule.
- The three tools are in `permission::HOST_BOOKKEEPING`: no approval card at
  any access level.

## Rules

- **No settings are stored.** An entry is `{id, chatKey, runAt, createdAt,
  message, createdBy}`. Delivery reads the chat's model, access and folder as
  the host records them at that moment (`chat_start_recorded`'s resolution).
  Do not add a `StartContext` to the entry, as `auto_resume` has.
- A chat whose provider changed since its last turn gets the turn with its
  history handed over (`recorded::settings_handing_history`). A lead thread is
  refused instead, and the turn is tried again.
- Delivery goes through `send_turn` with the id `octiq-scheduled-<id>`: a busy
  chat queues it and is never interrupted. The text says it is the agent's own
  note and approves nothing.
- **Never read back as the person's.** The host marks the recorded turn
  `octiq_origin: "scheduled"` with `octiq_scheduled_by`; nothing in the agent's
  words sets either. A history reader that would call a user-role line the
  person's asks `scheduled_turns::is_scheduled_line` first (it also knows the
  provider's echo, by the turn id).
- **The mark follows the words, under every id.** The provider writes back a
  second user-role copy of them. The host stamps it with `octiq_origin`
  (`scheduled_turns::Store::mark_echo`, the one place a provider line is
  acknowledged). A provider switch sends the words under an id of its own, so
  it records that id against the turn first (`reissued`). Anything that mints
  another id for held words does the same. Readers, the page included, take the
  speaker from the host's mark, not from an id prefix.
- **The card that asks says so.** When the words a provider choice holds are a
  scheduled turn, the choice carries the note as `scheduled`
  (`scheduled_delivery::held_note`), and the card shows its first words with
  the full note behind a disclosure.
- **Never twice.** The entry is saved as `dispatching` before the send, and
  stays so until the chat has the turn. After a restart such an entry is sent
  again only if the chat's durable record has no receipt for its turn id.
- **The receipt is confirmed before the send**
  (`scheduled_delivery::keep_receipt`), on every door that hands words to a
  provider: a live process, the queue, a new process, a provider switch. If it
  cannot be confirmed nothing is sent and the turn is tried again. A line this
  process wrote and could not confirm is not yet a receipt (`hold_unsent`, in
  memory only). After a restart that line counts as one: the turn is reported
  not delivered and is never sent twice. A one-shot command carries the words
  on its launch line, so its receipt comes before the start, and a start that
  then fails is reported, not retried.
- A send that cannot go (the chat is completing, no recorded access, the start
  is refused) is tried again every 60 s; the row says why. There is no limit on
  tries.
- Missed while the server was down: sent once on the next sweep, and the text
  says how late.

## What cancels

The row's Cancel, `schedule_cancel`, completing the chat, deleting the chat and
its folder being gone. Each ends the turn and owes the chat one line saying
why. A cancel never waits on a save: a save that fails is owed
(`ChatManager::settle_owed`), and if the server stops before it lands the turn
is back.

That line, and the one for a turn that was not delivered, stays owed in the
store (`delivery: "over"` with its `notice`, not counted as pending) until the
chat's record confirms it. The sweep writes it, at most once a minute per turn,
also after a restart, and never twice. `/clear` and deleting the chat for good
drop what is owed. The sweep picks the chat's record (its transcript
generation) before it looks whether the line is still owed, and writes only to
that record, so a `/clear` in between cannot put an old line in the new history.

A new message from the person, Stop, `/clear` and the sidebar's manual "done"
tick do **not** cancel.
