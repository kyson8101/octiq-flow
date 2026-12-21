# Action drawer

One place that lists every action waiting on the person, across all chats and
projects, and answers it there. An entry at the end of the top bar
(`WaitingEntry`) opens a right-side drawer (`ActionDrawer`), full screen on a
phone. Finished runs and notices are not actions and are not listed.

## Rules

1. **One reading.** The drawer lists `pendingReading().actions`, in its order,
   and the entry's count is that list's length. Nothing else reads gates,
   decisions or card lists for it. What `pendingReading` leaves out stays out.
2. **One set of cards.** `DrawerCardBody` picks the chat's own component
   (`ChatRequests`, `WorkerRequests`, `LooseBatch`, `HandoverCards`,
   `ChatRunDecisionCards` with `only`). `lib/drawerCards` only finds the data
   for one action. Change a card where it lives, never a copy of it here.
3. **An answer goes to the card's own chat.** See *Sending a turn* below. A
   worker's safety card is followed up through its main chat.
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
   `lib/inFlight` (`safetyFlight`): the host takes a second turn for a card
   already closed, so two copies must share one send.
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
10. **A chat that is gone is still listed**, with what is known. Its heading
    says it cannot be opened, and a turn to it is refused with the reason.

## Sending a turn

`lib/sendTurn` is how a turn reaches a named chat; `send` in `App.tsx` uses the
same `deliverTurn` for the open one.

`turnTarget` refuses, with the reason, instead of guessing: a deleted chat, a
worker's chat, a chat not in this browser's list, a completing chat, a project
not on the page, no recorded folder or model, or a lead chat whose token has not
arrived. Otherwise the target's own project, folder, agent, model, access,
effort and resume session are used. The open conversation, its draft and its
pickers are never changed.

`deliverTurn` shares every step an ordinary send has for an existing chat:
waiting for a runtime switch, a pending model handoff (refused when this page
does not hold the chat's words and it is not on screen), adding the person's
turn to the record, the index row, `chat_send` to a running chat, catch-up of a
record the page does not hold, `chat_start` with resume, and `unconfirmedSend`
on failure. Steps that belong to a new chat or to the composer (git
preparation, launch plan, attachments, `/clear`, selecting the new chat) stay in
`send`.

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
