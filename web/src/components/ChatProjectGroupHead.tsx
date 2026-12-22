// Styled by ChatList.css, with the rows it heads.
import type { CSSProperties } from "react";
import { ProjectAvatar, type ProjectAppearance } from "./ProjectAvatar";

export function BranchIcon() {
  return <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round"
    strokeLinejoin="round" aria-hidden="true"><circle cx="6" cy="5" r="2.5" /><circle cx="6" cy="19" r="2.5" /><circle cx="18" cy="8" r="2.5" /><path d="M6 7.5v9M18 10.5c0 4-6 3-11 5" /></svg>;
}

/** What a folded group still has to say about the chats it hides. */
export type HiddenChats = { waiting: number; working: number; unread: number };

/** The heading of one project's chats: press it to fold them away. Folded, it
 *  speaks for what it hides; open, the rows say it themselves. The groups stand
 *  in the person's own order, so it says nothing of how recent they are. */
export function ChatProjectGroupHead({ groupKey, name, project, color, branch, count, open, listId, hidden, onToggle }: {
  groupKey: string;
  name: string;
  /** Whose icon it wears, said here once for all its rows. */
  project?: ProjectAppearance;
  color?: string;
  /** The project's checked-out branch, said here once for all its rows. */
  branch?: string;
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
      aria-label={[name, ...(branch ? [`branch ${branch}`] : []), chats, ...facts.map(([word, total]) => `${total} ${word}`)].join(", ")} onClick={onToggle}>
      <svg className="chat-group-chevron" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor"
        strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m9 5 7 7-7 7" /></svg>
      {project && <ProjectAvatar project={project} size="small" />}
      <span className="chat-group-label">
        <span className="chat-group-name" title={name}>{name}</span>
        {branch && <span className="chat-group-branch" title={`Branch ${branch}`}>
          <BranchIcon />
          <span>{branch}</span>
        </span>}
      </span>
      <span className="chat-group-end">
        {/* What waits on the person keeps its word; the other two are the
            rows' own marks, a ring and a dot, with a number. */}
        {facts.map(([word, total]) => <span key={word} className={`chat-group-fact is-${word}`} title={`${total} ${word}`}>
          {word === "waiting" ? `${total} waiting` : <><i aria-hidden="true" />{total}</>}
        </span>)}
        <span className="chat-group-count">{count}</span>
      </span>
    </button>
  </h3>;
}
