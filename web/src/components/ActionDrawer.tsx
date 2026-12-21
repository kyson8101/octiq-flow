// Every action waiting on the person, across all chats and projects, answered
// where it is listed (docs/agents/action-drawer.md).
//
// The list is `pendingReading`'s, in its order, and each card is the chat's
// own component. What is this file's own: the entry with its count, the
// drawer around the list, and keeping a press or a half-typed answer where
// the person put it while the list changes.
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { createPortal } from "react-dom";
import { drawerCard, staleDrafts, type CardSources, type DrawerCard } from "../lib/drawerCards";
import { settleGuard } from "../lib/drawerGuard";
import { chatIdOf, type HandoverAction } from "../lib/handover";
import { DrawerDrafts, type Drafts } from "../lib/inDrawer";
import type { PendingAction, PendingActionKind, Whole } from "../lib/pendingActions";
import { dropHeld, notePress } from "../lib/pressGuard";
import { cardRefusal } from "../lib/safetyAnswer";
import type { AnswerAccess } from "./AccessRequestCard";
import { ChatRequests } from "./ChatRequests";
import { ChatRunDecisionCards } from "./ChatRunDecisionCards";
import { HandoverCards } from "./HandoverCards";
import { LooseBatch } from "./InlineQuestions";
import { ProjectAvatar } from "./ProjectAvatar";
import type { Continue } from "./SafetyBlock";
import type { CleanupCard } from "../lib/workspaceCleanup";
import type { AnswerCleanup } from "./WorkspaceCleanupCard";
import { WorkerRequests } from "./WorkerRequests";
import "./ActionDrawer.css";

/** What the page knows about where one action comes from. */
export type CardAbout = {
  project?: Parameters<typeof ProjectAvatar>[0]["project"];
  projectName: string;
  chatTitle: string;
  /** The worker's task, or the run's. */
  taskTitle?: string;
  /** Provider of THIS card's chat. */
  agent?: string;
  /** The worker chat's own title, on a worker's card. */
  workerTitle?: string;
  /** Why this chat cannot be opened, when it cannot. */
  unreachable?: string;
};

export type DrawerHandlers = {
  /** Ask the host again for every list and the ledger. */
  recheck: () => void;
  /** Open the chat that holds this card and show it there. */
  open: (action: PendingAction) => void;
  permissionAnswered: (chatId: string, requestId: string) => void;
  safetyAnswered: (chatId: string, blockId: string) => void;
  /** A turn to the named chat. Rejects, with the reason, when it did not go. */
  continueTurn: (chatId: string, message: string, options?: Parameters<Continue>[1]) => Promise<unknown>;
  accessAnswer: AnswerAccess;
  cleanupAnswer: AnswerCleanup;
  cleanupDismiss: (card: CleanupCard) => void;
  questionsDone: (chatId: string, ids: string[]) => void;
  decide: (id: string, action: HandoverAction) => Promise<unknown>;
};

const LABEL: Record<PendingActionKind, string> = {
  permission: "Approval",
  safety: "Blocked action",
  outage: "Safety check outage",
  question: "Question",
  delivery: "Answer not delivered",
  gate: "Decision",
  failure: "Failed task",
  handover: "Handover",
  cleanup: "Workspace cleanup",
};

/** The entry at the end of the top bar. */
export function WaitingEntry({ count, whole, open, onOpen }: {
  count: number;
  whole: Whole;
  open: boolean;
  onOpen: () => void;
}) {
  const label = count > 0
    ? `${count} waiting on you${whole === "read" ? "" : ", still checking"}`
    : whole === "read" ? "Nothing is waiting on you"
      : whole === "unread" ? "Still checking what is waiting on you"
        : "Could not check what is waiting on you";
  // Never a zero while the reading is not whole.
  const badge = count > 0 ? String(count) : whole === "read" ? null : whole === "unread" ? "…" : "!";
  return (
    <button type="button" className={`waiting-entry${count > 0 ? " is-waiting" : ""}`}
      aria-haspopup="dialog" aria-expanded={open} aria-label={label} title={label}
      onKeyDown={dropHeld}
      onClick={(event) => {
        notePress(event);
        onOpen();
      }}>
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6"
        strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M4 13h4l1.5 3h5L16 13h4M4 13l3-8h10l3 8v6H4z" />
      </svg>
      {badge !== null && <span className="waiting-count">{badge}</span>}
    </button>
  );
}

/** One action's card: the chat's own component, wired to the card's own chat
 *  and never to the one on screen. */
export function DrawerCardBody({ action, card, about, handlers, onSent, onFailed, onOpen }: {
  action: PendingAction;
  card: DrawerCard;
  about: CardAbout;
  handlers: DrawerHandlers;
  /** A turn this card sent went, or did not. */
  onSent: () => void;
  onFailed: (reason: string) => void;
  /** Leave the drawer for this card's chat. */
  onOpen: () => void;
}) {
  // What the cards send as a turn. They keep themselves up on `false`.
  const sendTo = (chatId: string): Continue => (message, options) => handlers.continueTurn(chatId, message, options).then(
    () => { onSent(); return true; },
    (reason: unknown) => {
      // The card says this one itself, and leaves when it was answered elsewhere.
      if (cardRefusal(reason)) throw reason;
      onFailed(reasonText(reason));
      return false;
    },
  );
  switch (card.kind) {
    case "permission":
    case "safety": {
      const asks = card.kind === "permission" ? [card.ask] : [];
      const blocks = card.kind === "safety" ? [card.block] : [];
      const permissionAnswered = (id: string) => handlers.permissionAnswered(card.chatId, id);
      const safetyAnswered = (id: string) => handlers.safetyAnswered(card.chatId, id);
      // A worker's card is followed up through the chat that runs it.
      return card.chatId !== action.openChatId
        ? <WorkerRequests id={card.chatId} title={about.workerTitle ?? "agent"} agent={about.agent} asks={asks} cards={blocks}
            onPermissionAnswered={permissionAnswered} onSafetyAnswered={safetyAnswered} onContinue={sendTo(action.openChatId)} />
        : <ChatRequests scope={card.chatId} agent={about.agent} asks={asks} safetyBlocks={blocks}
            onPermissionAnswered={permissionAnswered} onSafetyAnswered={safetyAnswered} onContinue={sendTo(card.chatId)} />;
    }
    case "access":
      return <ChatRequests scope={card.chatId} agent={about.agent} asks={[]} safetyBlocks={[]}
        onPermissionAnswered={() => {}} onSafetyAnswered={() => {}} onContinue={sendTo(card.chatId)}
        accessRequests={[card.request]} onAccessAnswer={handlers.accessAnswer} />;
    case "cleanup":
      return <ChatRequests scope={card.chatId} agent={about.agent} asks={[]} safetyBlocks={[]}
        onPermissionAnswered={() => {}} onSafetyAnswered={() => {}} onContinue={sendTo(card.chatId)}
        cleanupRequests={[card.card]} onCleanupAnswer={handlers.cleanupAnswer} onCleanupDismiss={handlers.cleanupDismiss} />;
    case "questions":
      return <LooseBatch batch={card.batch} onDone={(ids) => handlers.questionsDone(card.chatId, ids)} />;
    case "handover":
      return <HandoverCards outgoing={[card.handover]} onDecide={handlers.decide} />;
    case "run":
      return <ChatRunDecisionCards snapshot={card.snapshot} chatKey={card.chatKey} only={action.key}
        onOpenChat={(key, message) => {
          // With no words it is the card's own "open the run".
          if (!message) return onOpen();
          // A refusal is left to the card, which says why and keeps itself.
          return handlers.continueTurn(chatIdOf(key), message).then(() => { onSent(); return true; });
        }} />;
  }
}

const reasonText = (reason: unknown) => String((reason as Error)?.message ?? reason);

/** One listed action: where it is from, and its card, or why there is none. */
export function DrawerRow({ action, card, about, failure, handlers, onClose, onSent, onFailed }: {
  action: PendingAction;
  card: DrawerCard | null;
  about: CardAbout;
  failure?: string;
  handlers: DrawerHandlers;
  onClose: (leaving: boolean) => void;
  onSent: () => void;
  onFailed: (reason: string) => void;
}) {
  const open = () => {
    onClose(true);
    handlers.open(action);
  };
  const label = LABEL[action.kind];
  const task = about.taskTitle ?? about.workerTitle;
  return (
    <li className="action-drawer-item" data-drawer-card={action.key}>
      <button type="button" className="action-drawer-source" onClick={open} onKeyDown={dropHeld}
        disabled={!!about.unreachable}
        title={about.unreachable ?? "Open in its chat"}
        aria-label={`Open ${label.toLocaleLowerCase()} in ${about.projectName}, ${about.chatTitle}${task ? `, ${task}` : ""}`}>
        {about.project && <ProjectAvatar project={about.project} size="tiny" />}
        <span className="action-drawer-from">
          <span className="action-drawer-where">{about.projectName} · {about.chatTitle}</span>
          {task && <span className="action-drawer-task">{task}</span>}
          {about.unreachable && <span className="action-drawer-task">{about.unreachable}</span>}
        </span>
        {!about.unreachable && <span className="action-drawer-go" aria-hidden="true">›</span>}
      </button>
      {card
        ? <DrawerCardBody action={action} card={card} about={about} handlers={handlers}
            onSent={onSent} onFailed={onFailed} onOpen={open} />
        : <div className="action-drawer-missing">
            <p>{label}: this request's card has not loaded.</p>
            <div>
              <button type="button" onClick={handlers.recheck} onKeyDown={dropHeld}>Check again</button>
              {!about.unreachable && <button type="button" onClick={open} onKeyDown={dropHeld}>Open chat</button>}
            </div>
          </div>}
      {failure && <p className="action-drawer-error" role="alert">{failure}</p>}
    </li>
  );
}

type Failure = { reason: string; action: PendingAction; title: string };

type Props = {
  actions: readonly PendingAction[];
  whole: Whole;
  sources: CardSources;
  about: (action: PendingAction) => CardAbout;
  handlers: DrawerHandlers;
};

/** How long the drawer takes to leave; its cards unmount after. */
const CLOSE_MS = 160;

export function ActionDrawer({ open, onClose, ...props }: Props & { open: boolean; onClose: () => void }) {
  // Kept while closed: what was typed, and what did not go.
  const [drafts] = useState<Drafts>(() => new Map());
  const [failures, setFailures] = useState<ReadonlyMap<string, Failure>>(() => new Map());
  const [mounted, setMounted] = useState(open);
  if (open && !mounted) setMounted(true);
  const panel = useRef<HTMLElement>(null);
  /** Closed to go to a card: the focus follows it, not back to the entry. */
  const leaving = useRef(false);

  useEffect(() => {
    if (open || !mounted) return;
    const timer = window.setTimeout(() => setMounted(false), CLOSE_MS);
    return () => window.clearTimeout(timer);
  }, [open, mounted]);

  useEffect(() => {
    if (!open) return;
    leaving.current = false;
    // The page behind stays as it is, and out of reach.
    const app = document.querySelector<HTMLElement>(".app");
    if (app) app.inert = true;
    panel.current?.focus({ preventScroll: true });
    return () => {
      if (app) app.inert = false;
      if (!leaving.current) document.querySelector<HTMLElement>(".waiting-entry")?.focus({ preventScroll: true });
    };
  }, [open]);

  useEffect(() => {
    if (!open || props.whole !== "read") return;
    for (const key of staleDrafts(drafts.keys(), props.actions)) drafts.delete(key);
  }, [open, props.whole, props.actions, drafts]);

  const fail = useCallback((action: PendingAction, failure: Failure | null) => setFailures((before) => {
    if (!failure && !before.has(action.key)) return before;
    const next = new Map(before);
    if (failure) next.set(action.key, failure);
    else next.delete(action.key);
    return next;
  }), []);
  const close = useCallback((toCard: boolean) => {
    leaving.current = toCard;
    onClose();
  }, [onClose]);
  if (!mounted) return null;
  return createPortal(
    <DrawerDrafts.Provider value={drafts}>
      <DrawerPanel {...props} open={open} panel={panel} failures={failures} fail={fail} onClose={close} />
    </DrawerDrafts.Provider>,
    document.body,
  );
}

type Ghost = { key: string; after: string | null; height: number };

const FOCUSABLE = "button:not([disabled]), input:not([disabled]), textarea:not([disabled]), select:not([disabled]), summary, a[href], [tabindex]:not([tabindex='-1'])";

/** Drawn again only when something it shows changed: the page renders on every
 *  stream delta, and each of those would rebuild every card and measure every
 *  row. */
const DrawerPanel = memo(function DrawerPanel({ open, panel, actions, whole, sources, about, handlers, failures, fail, onClose }: Props & {
  open: boolean;
  panel: RefObject<HTMLElement | null>;
  failures: ReadonlyMap<string, Failure>;
  fail: (action: PendingAction, failure: Failure | null) => void;
  onClose: (toCard: boolean) => void;
}) {
  const [guard] = useState(() => settleGuard());
  const list = useRef<HTMLUListElement>(null);
  const [ghosts, setGhosts] = useState<readonly Ghost[]>([]);
  const places = useRef<{ keys: string[]; top: Map<string, number>; height: Map<string, number> }>(
    { keys: [], top: new Map(), height: new Map() });
  const hovered = useRef<string | null>(null);
  const cards = actions.map((action) => drawerCard(action, sources));
  const timers = useRef(new Set<number>());
  useEffect(() => () => { for (const timer of timers.current) window.clearTimeout(timer); }, []);

  const measure = useCallback(() => {
    const rows = [...list.current?.querySelectorAll<HTMLElement>(":scope > [data-drawer-card]") ?? []];
    places.current = {
      keys: rows.map((row) => row.dataset.drawerCard!),
      top: new Map(rows.map((row) => [row.dataset.drawerCard!, row.offsetTop])),
      height: new Map(rows.map((row) => [row.dataset.drawerCard!, row.offsetHeight])),
    };
  }, []);
  // A card also changes size on its own (unfolded, typed in) with no drawing
  // of this panel, and the anchor is measured from where it last stood.
  const [sizes] = useState(() => typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure));
  useEffect(() => () => sizes?.disconnect(), [sizes]);

  // Where the cards stand after each drawing. The one being typed in or
  // pointed at stays where it is when others arrive or leave above it.
  useLayoutEffect(() => {
    const box = list.current;
    if (!box) return;
    guard.drawn(actions.map((action, at) => ({ key: action.key, ready: !!cards[at] })));
    const rows = new Map([...box.querySelectorAll<HTMLElement>(":scope > [data-drawer-card]")]
      .map((row) => [row.dataset.drawerCard!, row] as const));
    const before = places.current;
    const focused = document.activeElement?.closest<HTMLElement>("[data-drawer-card]")?.dataset.drawerCard;
    const anchor = [focused, hovered.current].find((key) => !!key && rows.has(key) && before.top.has(key));
    const gone = before.keys.filter((key) => !rows.has(key));
    const still = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    if (anchor) box.scrollTop += rows.get(anchor)!.offsetTop - before.top.get(anchor)!;
    else if (gone.length && !still) {
      const added = gone.map((key) => ({
        key,
        after: before.keys.slice(0, before.keys.indexOf(key)).reverse().find((other) => rows.has(other)) ?? null,
        height: before.height.get(key) ?? 0,
      }));
      setGhosts((now) => [...now.filter((ghost) => !gone.includes(ghost.key)), ...added]);
      const timer = window.setTimeout(() => {
        timers.current.delete(timer);
        setGhosts((now) => now.filter((ghost) => !added.includes(ghost)));
      }, 260);
      timers.current.add(timer);
    }
    measure();
    sizes?.disconnect();
    for (const row of box.children) sizes?.observe(row);
  });

  // A control that left with its card drops the focus on the page: take it back.
  // A card redraws itself too, so the panel is watched, not only drawn.
  useEffect(() => {
    if (!open) return;
    const takeBack = () => {
      if (document.activeElement === document.body) panel.current?.focus({ preventScroll: true });
    };
    takeBack();
    if (!panel.current || typeof MutationObserver === "undefined") return;
    const watch = new MutationObserver(takeBack);
    watch.observe(panel.current, { childList: true, subtree: true });
    return () => watch.disconnect();
  });

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === "Escape") {
      // A menu or a viewer opened from a card takes Escape first.
      if (event.defaultPrevented || event.nativeEvent.isComposing) return;
      if (document.querySelector(".viewer") || panel.current?.querySelector("[role=menu], [role=listbox]")) return;
      event.preventDefault();
      event.stopPropagation();
      onClose(false);
      return;
    }
    if (event.key !== "Tab" || !panel.current) return;
    const controls = [...panel.current.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((item) => item.getClientRects().length > 0);
    const first = controls[0];
    const last = controls[controls.length - 1];
    const at = document.activeElement;
    if (!first || !last) return;
    if (event.shiftKey ? at === first || at === panel.current : at === last) {
      event.preventDefault();
      (event.shiftKey ? last : first).focus();
    }
  };

  const ghostsAfter = (key: string | null) => ghosts.filter((ghost) => ghost.after === key).map((ghost) => (
    <li key={`gone:${ghost.key}`} className="action-drawer-gone" aria-hidden="true" style={{ height: ghost.height }} />
  ));
  // What did not go from a card that has since left is still said.
  const departed = [...failures].filter(([key]) => !actions.some((action) => action.key === key));
  const titleOf = (from: CardAbout) => `${from.projectName} · ${from.chatTitle}`;

  return (
    <div className={`action-drawer-layer${open ? "" : " is-closing"}`} data-action-drawer>
      <div className="action-drawer-scrim" aria-hidden="true" onClick={(event) => { notePress(event); onClose(false); }} />
      <aside ref={panel} className="action-drawer" role="dialog" aria-modal="true" aria-labelledby="action-drawer-title"
        tabIndex={-1} onKeyDown={onKeyDown}>
        <header className="action-drawer-head">
          <h2 id="action-drawer-title">Waiting on you</h2>
          {actions.length > 0 && <span className="action-drawer-total">{actions.length}</span>}
          <button type="button" className="action-drawer-close" aria-label="Close" title="Close"
            onKeyDown={dropHeld} onClick={(event) => { notePress(event); onClose(false); }}>×</button>
        </header>
        {whole !== "read" && <div className="action-drawer-reading" role="status">
          <span>{whole === "unread" ? "Still checking…" : "Could not check every source."}</span>
          {whole === "gaveUp" && <button type="button" onClick={handlers.recheck} onKeyDown={dropHeld}>Check again</button>}
        </div>}
        {departed.map(([key, failure]) => (
          <div key={key} className="action-drawer-departed" role="alert">
            <p>{failure.title}: {failure.reason}</p>
            <div>
              <button type="button" onClick={() => { onClose(true); handlers.open(failure.action); }} onKeyDown={dropHeld}>Open chat</button>
              <button type="button" onClick={() => fail(failure.action, null)} onKeyDown={dropHeld}>Dismiss</button>
            </div>
          </div>
        ))}
        <ul ref={list} className="action-drawer-list"
          onClickCapture={guard.click} onKeyDownCapture={guard.key}
          onPointerOver={(event) => {
            hovered.current = (event.target as Element).closest<HTMLElement>("[data-drawer-card]")?.dataset.drawerCard ?? null;
          }}
          onPointerLeave={() => { hovered.current = null; }}>
          {ghostsAfter(null)}
          {actions.flatMap((action, at) => {
            const from = about(action);
            return [
              <DrawerRow key={action.key} action={action} card={cards[at]} about={from} handlers={handlers}
                failure={failures.get(action.key)?.reason} onClose={onClose}
                onSent={() => fail(action, null)}
                onFailed={(reason) => fail(action, { reason, action, title: titleOf(from) })} />,
              ...ghostsAfter(action.key),
            ];
          })}
        </ul>
        {actions.length === 0 && whole === "read" && <p className="action-drawer-empty">Nothing is waiting on you.</p>}
      </aside>
    </div>
  );
});
