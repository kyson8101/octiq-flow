import { useState } from "react";
import { ActionIcon } from "./ActionIcon";
import { once, useInFlight } from "../lib/inFlight";
import { dropHeld, repeatsAnother } from "../lib/pressGuard";
import { cleanupAsk, cleanupFlight, cleanupOutcome, cleanupRequest, cleanupResult, type CleanupAsked, type CleanupCard, type ItemResult } from "../lib/workspaceCleanup";
import { FoldBody, FoldLine, FoldToggle, useFold } from "./CardFold";
import { StatusDismiss } from "./ChatStatus";
import "./WorkspaceCleanupCard.css";

export type AnswerCleanup = (card: CleanupCard, approve: boolean) => Promise<void>;

export function WorkspaceCleanupCard({ card, onAnswer, onDismiss, startOpen = false }: {
  card: CleanupCard; onAnswer: AnswerCleanup; onDismiss?: (card: CleanupCard) => void; startOpen?: boolean;
}) {
  const [localAnswer, setLocalAnswer] = useState<{ id: string; approved: boolean } | null>(null);
  const original = cleanupRequest(card);
  const request = original && localAnswer?.id === card.id && !original.processing
    ? { ...original, processing: true, approved: localAnswer.approved } : original;
  const result = cleanupResult(card);
  const processing = !result && !!request?.processing;
  // Settlement is a new, quiet line, even if its proposal was open.
  const fold = useFold(`${card.id}:${result ? "settled" : processing ? "processing" : "asked"}`, { startOpen });
  const flight = useInFlight(cleanupFlight(card.id));
  const busy = flight || !!request?.processing;
  const [error, setError] = useState("");
  const answer = async (approve: boolean) => {
    if (busy || result) return;
    setError("");
    try {
      await once(cleanupFlight(card.id), () => {
        setLocalAnswer({ id: card.id, approved: approve });
        return onAnswer(card, approve);
      });
    } catch (problem) {
      setLocalAnswer(null);
      setError(String((problem as Error)?.message ?? problem));
    }
  };
  const originals = new Map(request?.items.map((item) => [item.id, item]));
  const results = new Map(request?.results?.map((item) => [item.id, item]));
  const count = result?.items.length ?? request?.items.length ?? 0;
  const completed = request?.items.filter((item) => results.has(item.id)).length ?? 0;
  const kept = request?.items.filter((item) => results.get(item.id)?.status === "kept") ?? [];
  const removed = result?.items.filter((item) => item.status === "removed").length ?? 0;
  const waiting = request?.approved === undefined ? "Waiting…" : request.approved === false ? "Keeping…" : "Removing…";
  return (
    <div className={`ask-card workspace-cleanup-card${result ? " is-settled" : processing ? " is-processing" : ""}`}
      role={result || processing ? "group" : "alertdialog"} aria-label={result ? "Workspace cleanup result" : processing ? "Workspace cleanup progress" : "Remove finished worktrees"}
      onKeyDown={dropHeld}>
      <div className="ask-card-head" role={processing ? "status" : undefined}>
        {!result && <span className={processing ? "cleanup-progress-dot" : "ask-card-dot"} aria-hidden="true" />}
        <span className="ask-card-title">{result ? cleanupOutcome(result) : request && cleanupAsk(request)}</span>
        {result && <FoldToggle fold={fold} what="cleanup results" />}
        {result && onDismiss && <StatusDismiss label="Dismiss cleanup result" visible onClick={(event) => { if (!repeatsAnother(event)) onDismiss(card); }} />}
        {processing && <span className="cleanup-progress-count" aria-label={`${completed}/${count} items completed`}>{completed}/{count}</span>}
      </div>
      {processing && request && <>
        <div className="cleanup-bar" aria-hidden="true">
          <span style={{ width: `${count ? (completed / count) * 100 : 0}%` }} />
        </div>
        {kept.length > 0 && <ul className="cleanup-rows">
          {kept.map((item) => <CleanupRow key={item.id} title={item.title} done={results.get(item.id)} waiting={waiting} />)}
        </ul>}
      </>}
      {!result && <FoldLine fold={fold} what={processing ? "all worktrees" : "worktrees to remove"}
        labels={[processing ? `Show all ${count}` : `${count} ${count === 1 ? "item" : "items"}`]} />}
      <FoldBody fold={fold}>
        {processing ? <ul className="cleanup-rows">
          {request?.items.map((item) => <CleanupRow key={item.id} title={item.title} done={results.get(item.id)} waiting={waiting} />)}
        </ul> : result ? <>
          {removed > 0 && <p className="cleanup-item cleanup-removed">{removed} removed</p>}
          {result.items.filter((item) => item.status !== "removed").map((item) => (
            <div className="cleanup-item" key={item.id}>
              <strong>{originals.get(item.id)?.title ?? item.id}</strong>
              <p className="cleanup-item-status">Kept · {item.reason}</p>
              {originals.has(item.id) && <CleanupDetails item={originals.get(item.id)!} />}
            </div>
          ))}
        </> : request?.items.map((item) => (
          <div className="cleanup-item" key={item.id}>
            <strong>{item.title}</strong>
            <CleanupDetails item={item} />
          </div>
        ))}
      </FoldBody>
      {!result && <>
        {error && <p className="cleanup-error" role="alert">{error}</p>}
        <div className="ask-card-foot">
          {busy && !processing && <span className="ask-card-wait" role="status">Waiting for the host…</span>}
          <div className="ask-card-actions">
            <button type="button" className="ask-btn" disabled={busy} onClick={(event) => { if (!repeatsAnother(event)) void answer(false); }} data-icon-action title="Keep them" aria-label="Keep them">
              <ActionIcon name="keep" label="Keep them" />
            </button>
            <button type="button" className="ask-btn is-primary" disabled={busy} onClick={(event) => { if (!repeatsAnother(event)) void answer(true); }} data-icon-action title="Remove all" aria-label="Remove all">
              <ActionIcon name="delete" label="Remove all" />
            </button>
          </div>
        </div>
      </>}
    </div>
  );
}

/** One item's progress: its title and one status word that never wraps. A
 *  kept item's reason has its own line, where it can. */
function CleanupRow({ title, done, waiting }: { title: string; done?: ItemResult; waiting: string }) {
  return (
    <li className={`cleanup-row${done ? ` is-${done.status}` : ""}`}>
      <span className="cleanup-row-title" title={title}>{title}</span>
      <span className="cleanup-row-status">{done ? done.status === "removed" ? "Removed" : "Kept" : waiting}</span>
      {done && done.status !== "removed" && <p className="cleanup-row-reason">{done.reason}</p>}
    </li>
  );
}

function CleanupDetails({ item }: { item: CleanupAsked["items"][number] }) {
  if (!item.worktrees.length) return <p className="cleanup-root-meta">No worktrees · close the mission record only</p>;
  return (
    <ul className="cleanup-roots">
      {item.kind === "mission" && <li className="cleanup-root-meta">Closes the mission</li>}
      {item.worktrees.map((worktree, index) => (
        <li className="cleanup-root" key={index}>
          <span className="cleanup-root-branch">{worktree.branch} → {worktree.baseBranch} · <span title={worktree.headCommit}>{worktree.headCommit.slice(0, 7)}</span></span>
          <span className="cleanup-root-meta">{worktree.path}</span>
          {worktree.ignoredFileCount !== 0 && (
            <span className="cleanup-root-warn">{worktree.ignoredFileCount === null
              ? "Ignored files unknown"
              : `${worktree.ignoredFileCount} ignored ${worktree.ignoredFileCount === 1 ? "file" : "files"} at stake`}</span>
          )}
        </li>
      ))}
    </ul>
  );
}
