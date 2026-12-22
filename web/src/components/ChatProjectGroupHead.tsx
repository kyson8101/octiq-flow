import type { CSSProperties } from "react";
import "./ChatProjectGroupHead.css";

/** What a folded group still has to say about the chats it hides. */
export type HiddenChats = { waiting: number; working: number; unread: number };

/** The heading of one project's chats: press it to fold them away. Folded, it
 *  speaks for what it hides; open, the rows say it themselves. */
export function ChatProjectGroupHead({ groupKey, name, color, count, open, listId, hidden, onToggle }: {
  groupKey: string;
  name: string;
  color?: string;
  count: number;
  open: boolean;
  listId: string;
  hidden: HiddenChats;
  onToggle: () => void;
}) {
  const facts = open ? [] : ([
    ["waiting", hidden.waiting], ["working", hidden.working], ["unread", hidden.unread],
  ] as const).filter(([, total]) => total > 0);
  const chats = `${count} ${count === 1 ? "chat" : "chats"}`;
  // `data-row` lets the heading travel with its rows (`lib/rowMotion`).
  return <h3 className="chat-group-head" data-row={`group:${groupKey}`}
    style={color ? ({ "--chat-project-color": color } as CSSProperties) : undefined}>
    <button type="button" className="chat-group-toggle" aria-expanded={open} aria-controls={listId}
      aria-label={[name, chats, ...facts.map(([word, total]) => `${total} ${word}`)].join(", ")} onClick={onToggle}>
      <svg className="chat-group-chevron" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor"
        strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m9 5 7 7-7 7" /></svg>
      <span className="chat-group-dot" aria-hidden="true" />
      <span className="chat-group-name" title={name}>{name}</span>
      {facts.map(([word, total]) => <span key={word} className={`chat-group-fact is-${word}`}>{total} {word}</span>)}
      <span className="chat-group-count">{count}</span>
    </button>
  </h3>;
}
