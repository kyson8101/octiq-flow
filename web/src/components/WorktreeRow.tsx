// "Move to a new worktree", as one quiet row right above the composer, so it
// is found without opening the task panel. The host decides what it says
// (`chat_move.rs`): nothing to offer draws nothing, a refusal draws the
// host's sentence and no button.
import { ActionIcon } from "./ActionIcon";
import { Arrive } from "./Arrive";
import { useWorktreeMove } from "./MoveToWorktree";

export function WorktreeRow({ chatId, busy, running, connected }: {
  chatId: string;
  busy: boolean;
  running: boolean;
  connected: boolean;
}) {
  const { offer, failed, moving, move } = useWorktreeMove({ chatId, busy, running, connected });
  const shown = offer && offer.state !== "none" ? offer : undefined;

  return (
    <Arrive when={!!shown} scope={chatId}>
      {shown && (
        <>
          <div className="status-row worktree-row">
            {shown.state === "ready" ? (
              <button type="button" className="status-row-main worktree-row-move" disabled={moving || busy || !connected} onClick={move}
                title={`Moves this chat into its own worktree, starting from ${shown.branch}. Uncommitted changes stay in this folder. This can be done once.`}>
                <span className="status-row-icon" aria-hidden="true"><ActionIcon name="git" /></span>
                <span className="status-row-label">{moving ? "Moving…" : "Move to a new worktree"}</span>
              </button>
            ) : (
              <>
                <span className="status-row-icon" aria-hidden="true"><ActionIcon name="git" /></span>
                <span className="worktree-row-reason">{shown.reason}</span>
              </>
            )}
          </div>
          {failed && <p className="worktree-row-error" role="alert">{failed}</p>}
        </>
      )}
    </Arrive>
  );
}
