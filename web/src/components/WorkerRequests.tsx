// A worker chat's permission and safety cards, drawn where they are answered
// from: the main chat, and the action drawer. What the person says next goes
// to the main chat, which coordinates the worker.
import { isAutoModeRefusal } from "../lib/safetyToast";
import { ChatRequests } from "./ChatRequests";
import type { Ask } from "./PermissionAsk";
import type { Continue, SafetyBlockNotice } from "./SafetyBlock";

export function WorkerRequests({ id, title, agent, asks, cards, onPermissionAnswered, onSafetyAnswered, onContinue }: {
  /** The worker's chat. */
  id: string;
  title: string;
  agent?: string;
  asks: Ask[];
  cards: SafetyBlockNotice[];
  onPermissionAnswered: (requestId: string) => void;
  onSafetyAnswered: (blockId: string) => void;
  /** Sends a turn to the MAIN chat. */
  onContinue: Continue;
}) {
  if (asks.length + cards.length === 0) return null;
  const judged = cards.filter(isAutoModeRefusal);
  const other = cards.filter((card) => !isAutoModeRefusal(card));
  const requests = (safety: SafetyBlockNotice[], includeAsks = false) => (
    <ChatRequests
      asks={includeAsks ? asks : []}
      safetyBlocks={safety}
      safetyContext={title}
      agent={agent}
      onPermissionAnswered={onPermissionAnswered}
      onSafetyAnswered={onSafetyAnswered}
      onContinue={(message, options) => onContinue(`For your worker chat ${id}:\n\n${message}\n\nCoordinate any follow-up through the orchestration tools.`, options)}
    />
  );
  return (
    <section aria-label="Agent safety approvals">
      {asks.length + other.length > 0 && <>
        <p className="worker-approval-context">Approval for {title}. Follow-up instructions go through this main chat.</p>
        {requests(other, true)}
      </>}
      {judged.length > 0 && requests(judged)}
    </section>
  );
}
