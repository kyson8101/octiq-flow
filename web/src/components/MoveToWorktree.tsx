// The one move of a chat into a worktree of its own. The host decides whether
// there is anything to offer (`chat_move.rs`): a chat already in a worktree is
// offered nothing, so the action is gone for good once it has run.
//
// Two places draw it: the task panel (here) and the row above the composer
// (`WorktreeRow`). Both ask and send through `useWorktreeMove`.
import { useEffect, useState } from "react";
import { bridge } from "../lib/bridge";
import { once, useInFlight, worktreeMoveFlight } from "../lib/inFlight";
import { ActionIcon } from "./ActionIcon";

export type WorktreeOffer =
  | { state: "none" }
  | { state: "refused"; reason: string }
  | { state: "ready"; branch: string };

export function useWorktreeMove({ chatId, busy = false, running = busy, connected = true }: {
  chatId: string;
  /** A turn is under way: nothing is sent. */
  busy?: boolean;
  /** The agent has not reached its full stop, a stopped turn included. */
  running?: boolean;
  connected?: boolean;
}) {
  const [asked, setAsked] = useState<{ chatId: string; offer: WorktreeOffer }>();
  const [failure, setFailure] = useState<{ chatId: string; text: string }>();
  const moving = useInFlight(worktreeMoveFlight(chatId));

  // Asked again when a turn starts or ends, and when a move settles. Not while
  // one is out: the host would answer that the chat is busy with it.
  useEffect(() => {
    if (!connected || moving) return;
    let current = true;
    bridge
      .invoke<WorktreeOffer>("chat_worktree_offer", { chatId })
      .then((offer) => { if (current) setAsked({ chatId, offer }); })
      // A backend that does not know the command offers nothing.
      .catch(() => {});
    return () => { current = false; };
  }, [chatId, busy, running, connected, moving]);

  // Moved from here, the other control, or another page.
  useEffect(() => bridge.on<{ key: string; event?: { type?: unknown } }>("chat-event", (payload) => {
    if (payload?.key === `chat:${chatId}` && payload.event?.type === "octiq_chat_moved") {
      setAsked({ chatId, offer: { state: "none" } });
    }
  }), [chatId]);

  const move = () => {
    if (busy) return;
    // The move happens once: a press while one runs, from either control,
    // sends nothing.
    void once(worktreeMoveFlight(chatId), async () => {
      setFailure(undefined);
      try {
        await bridge.invoke("chat_move_to_worktree", { chatId });
        setAsked({ chatId, offer: { state: "none" } });
      } catch (error) {
        setFailure({ chatId, text: error instanceof Error ? error.message : String(error) });
      }
    });
  };

  return {
    offer: asked?.chatId === chatId ? asked.offer : undefined,
    failed: failure?.chatId === chatId ? failure.text : "",
    moving,
    move,
  };
}

export function MoveToWorktree({ chatId, busy = false }: { chatId: string; busy?: boolean }) {
  const { offer, failed, moving, move } = useWorktreeMove({ chatId, busy });
  if (!offer || offer.state === "none") return null;

  return (
    <section className="chat-task-move" aria-label="Worktree">
      {offer.state === "ready" ? (
        <>
          <button type="button" className="chat-task-move-button" disabled={moving || busy} onClick={move}>
            <ActionIcon name="git" />
            <span>{moving ? "Moving…" : "Move to a new worktree"}</span>
          </button>
          <span className="chat-task-note">
            Starts from {offer.branch}. Uncommitted changes stay in this folder. This can be done once.
          </span>
        </>
      ) : (
        <p className="chat-task-source">{offer.reason}</p>
      )}
      {failed && <p className="chat-task-move-error" role="alert">{failed}</p>}
    </section>
  );
}
