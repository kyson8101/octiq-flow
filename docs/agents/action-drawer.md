# Action drawer

One place that lists every action waiting on the person, across all active chats
and projects, and answers it there. An entry at the end of the top bar
(`WaitingEntry`) opens a right-side drawer (`ActionDrawer`), full screen on a
phone. Finished runs and notices are not actions and are not listed.

## Rules

1. **One reading.** The drawer lists `pendingReading().actions`, in its order,
   and the entry's count is that list's length. Nothing else reads gates,
   decisions or card lists for it. What `pendingReading` leaves out stays out.
   Only active chats are listed and counted: `inactiveRows` (`lib/drawerPage`)
   drops actions whose row is ticked done (`isChatDone`) or deleted, a worker's
   with its main chat's. New activity makes the chat active and brings them
   back. Row badges, the turn clock and the run panel keep the whole list.
2. **One set of cards.** `DrawerCardBody` picks the chat's own component
   (`ChatRequests`, `WorkerRequests`, `LooseBatch`, `HandoverCards`,
   `ChatRunDecisionCards` with `only`). `lib/drawerCards` only finds the data
   for one action. Change a card where it lives, never a copy of it here.
3. **An answer goes to the card's own chat, and the host says what that chat
   runs as.** See *Sending a turn* below. A worker's safety card is followed up
   through its main chat. Nothing this page holds about a chat that is not on
   screen (level, model, effort, folder, session) is sent or saved: a row can
   be any age, and one did raise a chat whose level had been lowered.
4. **A send that fails keeps the card**, with the reason on it. A row leaves
   only when the reading drops it. A failure whose card has already left is
   said at the top of the drawer. A gate answered through the "chat" door stays
   until its coordinator resolves it, says that the answer was sent, and is
   still counted.
5. **A press never lands on the next card.** `lib/drawerGuard` drops a pointer
   press on a card that moved or appeared under 600ms before the press, judged
   by the event's own time stamp (a busy page handles presses late), then asks
   `lib/pressGuard`. A held key never answers.
6. **The same card mounted twice.** In the drawer, cards do not call
   `watchBlock` and handover cards skip the identity travel.
   `showPendingCard` ignores everything under `[data-action-drawer]`, so
   "open in chat" finds the transcript's copy. A safety card's send is held in
   `lib/inFlight` (`safetyFlight`), which covers one tab only. **An in-page
   in-flight mark covers one tab only; a card whose answer makes a new turn is
   made once-only by the host** (`docs/agents/access-and-safety-cards.md`).
7. **Nothing typed is lost.** Half-entered answers live in a drafts map
   (`lib/inDrawer`) for the life of the page, closed or open, and are pruned
   only when the drawer is open and the reading is whole. Rows are keyed by the
   action's key. When the list changes, the card being typed in or pointed at
   keeps its place on screen by moving the scroll position.
8. **Not read is not nothing.** While `whole` is not `read` the drawer says it
   is still checking, or that it could not check, with *Check again*; the entry
   shows `…` or `!`, never zero. A listed action with no card data is a row that
   says so, with *Check again* and *Open chat*.
9. **Closed, it costs nothing.** No card is mounted and no run detail is
   requested; the provenance lines are worked out only while open. The
   handlers are built once, outside App's render scope (`lib/drawerPage`), so
   no closure here retains a transcript.
10. **A chat this page does not know is still listed**, with what is known: its
    chat list may not be read yet, and an agent waits. Its heading says it
    cannot be opened, and a turn to it is refused with the reason.

## Sending a turn

`lib/sendTurn` is how a turn reaches a named chat; `send` in `App.tsx` uses the
same `deliverTurn` for the open one.

`turnTarget` refuses, with the reason, instead of guessing: a deleted chat, a
worker's chat, a chat not in this browser's list, a completing chat, a project
not on the page, or a lead chat whose token has not arrived. For a chat that is
not on screen it carries no settings at all (`settings: null`); for the chat on
screen, its pickers, as an ordinary send does. The open conversation, its draft
and its pickers are never changed.

`deliverTurn` shares every step an ordinary send has for an existing chat:
waiting for a runtime switch, a pending model handoff (refused when this page
does not hold the chat's words and it is not on screen), adding the person's
turn to the record, `chat_send` to a running chat (it carries no settings),
catch-up of a record the page does not hold, the start, and `unconfirmedSend`
on failure. Steps that belong to a new chat or to the composer (git
preparation, launch plan, attachments, `/clear`, selecting the new chat) stay in
`send`.

**The start of a chat that is not on screen is `chat_start_recorded`**
(`agent_chat/recorded.rs`): the page names the chat, the words, the turn and the
card. Inside the start's own hold the host reads level, model, effort, folder,
project and session from its records, then starts as `chat_start` does, so a
registered agent's runtime, a moved folder, a forgotten session and a lead's
checkout are handled once. A missing level, model, folder or project is refused
with "Open the chat to answer."; nothing is defaulted, not even to read. A
lowering whose write failed still holds (`chat_index::access_ceiling`): picking
that level again keeps it, and only a raise that took hold drops it. It is held
in memory, so it does not outlive a restart. The row can be trusted for level
and effort because no page save changes them. The model is as the last page save
left it, so a tab that has not heard of a newer model may have saved the earlier
one back: an accepted limit. See *Only a choice changes a chat's level* in
`docs/agents/access-and-safety-cards.md`.

**A start from the row never leaves the history behind.** It sends the new words
alone, so a plain chat with no usable session and no live process, whose own
record holds anything, is refused ("This chat's model changed since it last ran.
Open the chat to answer."). A record that cannot be read is refused too. A new
or cleared chat starts, and a registered or lead chat gets its handoff in the
start itself. The same words answer the rarer ways a session is lost: a server
restart before the row had it, or a Stop that overtook the first one.

**The opened chat keeps the history whatever page starts it.** The page hands
it over only while it remembers the pick, so a reload, another device or an
older page sends neither a session nor a handoff. The host's ordinary start
(`chat_start_with_user_turn`) then hands a plain chat its own record
(`owed_history`), without the turn being sent. A handoff the page brought is
used as it is. A record that cannot be read is refused in words; its size never
is ([provider failover](provider-failover.md), **The history handed over**).
Nothing said yet carries nothing. Starts that do not go through there (queued
turns, wakes, scheduled resumes) are not covered.

**A session only another provider announced is no session.** A reloaded page
reads the old provider's session out of the record and names it beside the new
model. When the chat's own record says only another provider announced that id
(`runtime_switch::foreign_session`), the host's start drops it, so the history
goes along, and a start from the row is refused as a changed model. An id the
record does not know, or a record that cannot be read, is passed on as named.

**A row never holds one provider's session beside another provider's model.**
An agent that finishes while its chat's model is being changed still reports its
session. Every row the page builds from live state goes through
`lib/rowSession`: while a switch is pending, a live session is taken only when
the picked model's provider reported it (`ChatState.sessionAgent`). The host also
drops such a pair from `chat_index_save` for sessions it started or a retarget
ended (`keep_session_pair`), which covers an older page; it keeps that in memory
only, so a restart forgets it.

The page saves no index row on this path, so a change another tab makes between
the host's read and the start cannot be written over by this one; the host's own
record of the turn only moves `updated_at`. It is a new command and not a new
argument, so an older server refuses it and nothing starts: the card stays and
says the server needs updating or the chat has to be opened.

## Look and keys

The top bar otherwise carries no actions. This entry is the one exception,
because it is about all chats and not about the page.

The page behind is `inert` while the drawer is open. Escape closes it and
returns focus to the entry; a menu or a viewer opened from a card takes Escape
first. Opening focuses the panel, never an answering control.

## Limits

- The "sent to the main chat" note on a gate is this page's memory; a reload
  forgets it.
- The chat's copy and the drawer's copy of a card do not share half-typed
  answers.
- A gate answered through the "chat" door is a message to its coordinator, which
  resolves it once. Two tabs can each send that message before it does.
- When the list is too short to scroll, a more urgent arrival still pushes a
  focused card down.
- A card above that changes height without arriving or leaving does not restart
  the 600ms guard.
- Permission, access and question cards keep their sending state per copy; the
  host settles each request once.

## Checking it

`scripts/test-action-drawer.mjs` runs the real app against a real server with
stub providers, at 1280 and 390 (`OCTIQ_WIDTHS`, `OCTIQ_EVIDENCE_DIR`,
`PLAYWRIGHT_MODULE`, `CHROME_PATH`).
