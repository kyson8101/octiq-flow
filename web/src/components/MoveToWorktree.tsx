// The one move of a chat into a worktree of its own. The host decides whether
// there is anything to offer (`chat_move.rs`): a chat already in a worktree is
// offered nothing, so the action is gone for good once it has run.
import { useEffect, useState } from "react";
import { bridge } from "../lib/bridge";
import { ActionIcon } from "./ActionIcon";

export type WorktreeOffer =
  | { state: "none" }
  | { state: "refused"; reason: string }
  | { state: "ready"; branch: string };

export function MoveToWorktree({ chatId, busy = false, onMoved }: { chatId: string; busy?: boolean; onMoved?: () => void }) {
  const [asked, setAsked] = useState<{ chatId: string; offer: WorktreeOffer }>();
  const [moving, setMoving] = useState(false);
  const [failed, setFailed] = useState("");

  // Asked again when a turn starts or ends: a busy chat is not moved.
  useEffect(() => {
    let current = true;
    bridge
      .invoke<WorktreeOffer>("chat_worktree_offer", { chatId })
      .then((offer) => { if (current) setAsked({ chatId, offer }); })
      // A backend that does not know the command offers nothing.
      .catch(() => {});
    return () => { current = false; };
  }, [chatId, busy]);

  const offer = asked?.chatId === chatId ? asked.offer : undefined;
  if (!offer || offer.state === "none") return null;

  const move = () => {
    // The move happens once: a press while one runs, or during a turn, sends
    // nothing.
    if (moving || busy) return;
    setMoving(true);
    setFailed("");
    bridge
      .invoke("chat_move_to_worktree", { chatId })
      .then(() => {
        setAsked({ chatId, offer: { state: "none" } });
        onMoved?.();
      })
      .catch((error: unknown) => setFailed(error instanceof Error ? error.message : String(error)))
      .finally(() => setMoving(false));
  };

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
