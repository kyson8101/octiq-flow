// Task-first navigation: one list of chats, gathered under the projects that
// have chats in it (`lib/chatProjectGroups`).
import { StatusDismiss } from "./ChatStatus";
import { useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type React from "react";
import { modelFromId } from "../lib/agentProviders";
import { buildChatTree, type ChatNode } from "../lib/chatTree";
import { recall, remember } from "../lib/remember";
import { latestResponse, plainSnippet } from "../lib/chatPreview";
import { conversationColorProjectId, conversationProjectInfo, conversationProjectSummary, type ConversationProjectInfo } from "../lib/conversationProjects";
import {
  chatProjectGroups, OTHER_CHATS, placedInfo, rememberChatPlaces, rememberCollapsedProjects, savedChatPlaces, savedCollapsedProjects,
  type ChatProjectGroup,
} from "../lib/chatProjectGroups";
import { projectColor } from "../lib/projectColor";
import { ChatProjectGroupHead, type HiddenChats } from "./ChatProjectGroupHead";
import { isWorkerChat, ordinaryChats, EMPTY_ORCHESTRATION, type OrchestrationSnapshot } from "../lib/orchestration";
import { chatRunLine, chatSnapshot, rowRun, stableWorkflowFacts, workerLine, workflowChatList, type WorkflowFacts } from "../lib/chatWorkflow";
import { workingTaskCount } from "../lib/agentsDashboard";
import {
  CHAT_FILTER_LABELS, chatFilterList, chatFilterOptions, isChatDone, isChatFilter, type ChatFilter,
} from "../lib/chatFilter";
import { workerArchiveChatList, workerArchiveDisabledReason } from "../lib/workerArchive";
import "./ChatWorkflowBar.css";
import type { Conversation } from "../lib/store";
import type { ChatHold } from "../lib/chatWait";
import { leadThreadAgent, type LeadThread, type LeadThreadsReading } from "../lib/leadThreads";
import { LeadList } from "./LeadList";
import { isUnread } from "../lib/unread";
import { AgentLogo } from "./AgentLogo";
import { AgentAvatar } from "./AgentAvatar";
import { ChatPersonaContext } from "../lib/agentRoster";
import { DeleteCountdownIcon } from "./ChatDeleteButton";
import { ChatPreviewButton, type ChatPreviewSource } from "./ChatPreviewButton";
import { ConversationProjectAvatar, ConversationProjects, conversationTintStyle } from "./ConversationProjects";
import type { ProjectAppearance } from "./ProjectAvatar";
import { SidebarMenu } from "./SidebarMenu";
import { useHoverLabel } from "./HoverLabel";
import { PendingActionBadge, usePendingActions } from "./PendingActionBadge";
import { pendingLabel } from "../lib/pendingActions";
import { entryClass, useEntry } from "../lib/useArrival";
import { useRowMotion } from "../lib/rowMotion";
import { useDonePush, useKeptRows, type PushPhase } from "../lib/donePush";
import { DonePushRobot } from "./DonePushRobot";
import { Arrive } from "./Arrive";
import "./MobileSidebar.css";
import "./ChatList.css";
import { AppearanceToggle } from "./AppearanceToggle";
import "./SidebarArchive.css";

export type Project = ProjectAppearance & {
  primary_path?: string;
  sibling_ids?: string[];
  env?: Record<string, string>;
};

export type SidebarView = "search" | "settings" | "agents" | "projects" | "pulls" | "disk";

const NONE: ReadonlySet<string> = new Set();
const NO_WAITS: ReadonlyMap<string, ChatHold> = new Map();
const NO_PARENTS: ReadonlyMap<string, string> = new Map();
const NOTHING_HIDDEN: HiddenChats = { waiting: 0, working: 0, unread: 0 };
const COLLAPSED_KEY = "octiq.chat.collapsed-agents";
const FILTER_KEY = "octiq.chat.filter";

/** Which chats the list is showing, remembered per browser. Deliberately NOT
 *  on the server: a phone catching up on what happened overnight and a laptop
 *  working through the day want different answers to the same list. A saved
 *  view this build no longer offers (the old `pinned`) reads as `active`. */
function savedFilter(): ChatFilter {
  const value = recall(FILTER_KEY);
  return isChatFilter(value) ? value : "active";
}

function savedCollapsed(): Set<string> {
  try {
    const value: unknown = JSON.parse(recall(COLLAPSED_KEY) ?? "[]");
    return new Set(Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : []);
  } catch {
    return new Set();
  }
}

export function Sidebar({
  orchestration = EMPTY_ORCHESTRATION,
  ledgerSnapshot,
  ledgerUnavailable = false,
  coordinatorChatKeys = NONE,
  projects, shelved, deletedCount = 0, onShowDeleted,
  conversations: everyChat, currentConversation, running, busy, waiting = NO_WAITS, completing = NONE, deleting = NONE,
  leaving = NONE, deleteMs = 2000, onPickConversation, getPreviewMessages,
  loadPreview, onNewChat, newLabel = "New task", allowEmptyCreate = true, onDelete, onPin, onToggleDone, onRename, onArchiveWorker,
  branches = {}, chatParents = NO_PARENTS, onResize, onCollapse,
  onSearch, onSettings, onAgents, onProjects, onPullRequests, onDisk, activeView = null,
  projectsReady = true, chatsReady = true,
  leadsOnly = false, leadReading = { threads: null, error: null, freshness: "cached" }, onOpenLead, openingLead, leadOpenError, navigationReady = true,
}: {
  /** Whether the project list has been answered. Until it has, a row's
   *  project is not unknown, only not known yet: its name and logo hold their
   *  place and come in together once (`lib/arrival`). */
  leadsOnly?: boolean;
  leadReading?: LeadThreadsReading;
  onOpenLead?: (lead: LeadThread) => void;
  openingLead?: string | null;
  leadOpenError?: string | null;
  navigationReady?: boolean;
  projectsReady?: boolean;
  /** Whether the chat list has been answered. A browser with nothing cached
   *  has no rows until then, which is not the same as having no chats. */
  chatsReady?: boolean;
  orchestration?: OrchestrationSnapshot;
  /** Null while the first authoritative ledger read is pending. Undefined
   *  keeps the supplied orchestration snapshot for static callers/tests. */
  ledgerSnapshot?: OrchestrationSnapshot | null;
  ledgerUnavailable?: boolean;
  /** Null while lead records are loading; a Set once coordinator identities
   *  are known. */
  coordinatorChatKeys?: ReadonlySet<string> | null;
  projects: Project[];
  /** Only read to name a shelved project's chats; the shelf itself lives on
   *  the Projects page. */
  shelved: Project[];
  /** The deleted chats, offered from the Recent menu beside the other views
   *  of the chat list. */
  deletedCount?: number;
  onShowDeleted?: () => void;
  conversations: Conversation[];
  currentConversation: string | null;
  running: Set<string>;
  busy: Set<string>;
  /** The chats parked on a card for the person (`lib/chatWait`). Their rows
   *  draw no working mark; `busy` still says a turn is on record. */
  waiting?: ReadonlyMap<string, ChatHold>;
  /** Chats wrapping up to be marked done (`lib/chatComplete`). */
  completing?: ReadonlySet<string>;
  deleting?: ReadonlySet<string>;
  leaving?: ReadonlySet<string>;
  deleteMs?: number;
  onPickConversation: (chat: Conversation) => void;
  onNewChat: () => void;
  /** The one CTO conversation entry in agents mode. */
  newLabel?: string;
  /** Agents mode uses the one primary CTO entry above, not a second empty CTA. */
  allowEmptyCreate?: boolean;
  onDelete: (id: string) => void;
  onPin: (id: string) => void;
  /** Tick a chat off by hand, or take the tick back. */
  onToggleDone: (id: string) => void;
  onRename: (id: string, title: string) => void;
  onArchiveWorker?: (attemptId: string, archived: boolean) => Promise<void>;
  branches?: Readonly<Record<string, string>>;
  chatParents?: ReadonlyMap<string, string>;
  onResize?: (event: React.PointerEvent<HTMLElement>) => void;
  /** Put the column away. Only given where the sidebar is a column. */
  onCollapse?: () => void;
  /** The app-level places, listed straight under the primary entry. Each is drawn only
   *  when it is given: Agents exists in agents mode alone. */
  onSearch?: () => void;
  onSettings?: () => void;
  onAgents?: () => void;
  onDisk?: () => void;
  onProjects?: () => void;
  /** The pull request desk, the last place before Settings. */
  onPullRequests?: () => void;
  /** Which of those places the main area is showing, for `aria-current`. */
  activeView?: SidebarView | null;
} & ChatPreviewSource) {
  // Run workers are never rows here — not pinned, not in any Recent view, not
  // archived, not even while one is the chat on screen. The main chat's row
  // leads to them through its run (see lib/orchestration `ordinaryChats`).
  const conversations = useMemo(() => ordinaryChats(everyChat, chatParents), [everyChat, chatParents]);
  const [collapsed, setCollapsed] = useState(savedCollapsed);
  const [filter, setFilter] = useState<ChatFilter>(savedFilter);
  const [keptMarked, setKeptMarked] = useState<ReadonlySet<string>>(() => new Set());
  const [filterOpen, setFilterOpen] = useState(false);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [actionsId, setActionsId] = useState<string | null>(null);
  const [showArchived, setShowArchived] = useState(false);
  const [archiving, setArchiving] = useState(false);
  const [archiveError, setArchiveError] = useState<string | null>(null);
  const [foldedProjects, setFoldedProjects] = useState(savedCollapsedProjects);
  const personaOf = useContext(ChatPersonaContext);
  const pendingView = usePendingActions();
  const headLabel = useHoverLabel();
  const hold = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const holdStart = useRef({ x: 0, y: 0 });
  const held = useRef(false);
  const badgeTap = useRef<{ chatId: string; at: number } | null>(null);
  const seenChatIds = useRef<ReadonlySet<string>>(new Set(conversations.map((chat) => chat.id)));
  const identity = useEntry(projectsReady);
  // The list as a whole arrives once, as one thing. Only after that is a row
  // that turns up a new row, with an entry of its own: forty rows each opening
  // their own height at the same moment is a stampede, not an arrival.
  const listed = useEntry(chatsReady || everyChat.length > 0);
  // Where this browser last listed each chat: what the list is grouped by until
  // the project list and the ledger answer (`lib/chatProjectGroups`).
  const [placesAtLoad] = useState(savedChatPlaces);
  const placed = useRef(placesAtLoad);
  const knownProjects: Project[] = projectsReady ? [...projects, ...shelved] : placed.current?.projects ?? [];
  const projectLedger = ledgerSnapshot === undefined ? orchestration : ledgerSnapshot;
  const projectById = new Map(knownProjects.map((project) => [project.id, project]));
  // Read once a render: the groups and the rows ask the same question.
  const projectInfos = new Map<string, ConversationProjectInfo>();
  const projectInfoOf = (chat: Conversation): ConversationProjectInfo => {
    let info = projectInfos.get(chat.id);
    if (!info) {
      info = conversationProjectInfo(chat, projectLedger, coordinatorChatKeys, ledgerUnavailable, knownProjects);
      if (!projectLedger || !coordinatorChatKeys) info = placedInfo(info, placed.current?.places[chat.id], (id) => projectById.has(id));
      projectInfos.set(chat.id, info);
    }
    return info;
  };
  const conversationById = new Map(conversations.map((conversation) => [conversation.id, conversation]));
  // The chat list reads only which tasks, attempts and runs exist and which
  // attempts are archived. A running worker patches its attempt's `execution`
  // many times a second; those must not redo the derivation, so everything
  // below keys on the facts object, which keeps its identity across them.
  const factsRef = useRef<WorkflowFacts | null>(null);
  const facts = stableWorkflowFacts(factsRef.current, orchestration);
  factsRef.current = facts;
  const archivedConversations = useMemo(() => workerArchiveChatList(conversations, facts, true), [conversations, facts]);
  const activeConversations = useMemo(() => workerArchiveChatList(conversations, facts), [conversations, facts]);
  // A later message can make a done chat active again. Stop retaining that
  // row then, so a future mark from another device follows the live filter.
  useEffect(() => {
    setKeptMarked((before) => {
      const next = new Set(before);
      for (const id of before) {
        const chat = conversationById.get(id);
        if (!chat || (filter === "active" ? !isChatDone(chat) : filter === "done" ? isChatDone(chat) : true)) {
          next.delete(id);
        }
      }
      return next.size === before.size ? before : next;
    });
  }, [conversations, filter]);
  // The views live in one dropdown beside the Recent heading, so every view is
  // always offered: a menu costs no row height, and a fixed set is easier to
  // find again than one that grows as chats are ticked. The other ways of
  // looking at the chat list — archived workers, deleted chats — sit in the
  // same menu, under the views.
  // A chat ticked off while this list is Active leaves it three seconds later
  // (`lib/donePush`). Until its row has gone, the open chat and the hand-ticked
  // rows stay listed as they always did; after, they stop being held.
  const chatList = useRef<HTMLDivElement | null>(null);
  const donePush = useDonePush(conversations, {
    filter, showArchived, ready: chatsReady,
    beforeGone: (id) => releaseFocus(chatList.current, id),
  });
  const { keep: keepOpen, keepMarked: keepTicked } = useKeptRows(currentConversation, keptMarked, donePush);
  const listedConversations = showArchived ? archivedConversations
    : chatFilterList(activeConversations, filter, keepOpen, keepTicked);

  // Filtered on the way OUT of `workflowChatList`, never on the way in: it
  // decides which older attempts to fold away by looking at who is present,
  // and handing it a thinned list would unfold every superseded worker under a
  // coordinator that had merely been ticked off.
  const workflowList = useMemo(
    () => workflowChatList(conversations, facts, currentConversation),
    [conversations, facts, currentConversation],
  );
  const tree = useMemo(
    () => buildChatTree(chatFilterList(workflowList, filter, keepOpen, keepTicked), chatParents),
    [workflowList, chatParents, keepOpen, filter, keepTicked],
  );
  // Pins are not a view. A pinned chat is listed under Pinned whatever Recent
  // is showing — ticked off or not — so switching Recent to Done never makes a
  // pin disappear, and Recent never lists it twice.
  const fullTree = useMemo(() => buildChatTree(workflowList, chatParents), [workflowList, chatParents]);
  const hasPin = (node: ChatNode) => !!node.chat.pinned || node.descendants.some((chat) => chat.pinned);
  const pinnedNodes = showArchived ? [] : fullTree.filter(hasPin);
  const recentNodes = showArchived
    ? archivedConversations.map((chat): ChatNode => ({ chat, children: [], descendants: [] }))
    : tree.filter((node) => !hasPin(node));
  // Archived workers stay one flat list. So does a browser's very first load,
  // until every listed chat's project is known: with nothing remembered, each
  // chat would be drawn under one heading and move to another.
  const settling = !projectsReady || recentNodes.some((node) => projectInfoOf(node.chat).status === "loading");
  const groups = showArchived || (settling && !placed.current) ? null
    : chatProjectGroups(recentNodes, projectInfoOf, knownProjects.map((project) => project.id));
  // Remembered only from real answers, never from what was remembered.
  const answered = projectsReady && chatsReady && !!projectLedger && !!coordinatorChatKeys && !settling && knownProjects.length > 0;
  const placesNow = answered && groups ? JSON.stringify([
    knownProjects.map(({ id, name, color, initial }) => ({ id, name, color, initial })),
    [...pinnedNodes, ...recentNodes].map((node) => [node.chat.id, conversationColorProjectId(projectInfoOf(node.chat), (id) => projectById.has(id)) ?? OTHER_CHATS]),
  ]) : null;
  useEffect(() => {
    if (!placesNow) return;
    const [known, listed] = JSON.parse(placesNow) as [Project[], [string, string][]];
    // The other views' chats keep the place they had, while they still exist.
    const kept = Object.entries(placed.current?.places ?? {}).filter(([id]) => conversationById.has(id));
    placed.current = { projects: known, places: Object.fromEntries([...kept, ...listed]) };
    rememberChatPlaces(placed.current);
  }, [placesNow]);
  // A chat that answers goes to the top of its list and the rows it passed
  // drop by one: each of them moves there (`lib/rowMotion`). Only the listed
  // rows; a chat's own task chats move with the row that holds them. A
  // project's heading moves with its rows, and folding one moves the rest.
  const recentOrder = groups
    ? groups.map((group) => `${group.key}${foldedProjects.has(group.key) ? "-" : "+"}${group.nodes.map((node) => node.chat.id).join(",")}`).join(";")
    : recentNodes.map((node) => node.chat.id).join(",");
  useRowMotion(chatList, `${pinnedNodes.map((node) => node.chat.id).join(",")}|${recentOrder}`,
    ".task-chat-list > li.chat-row[data-row], .chat-group-head[data-row]");
  const ancestors = new Set<string>();
  let ancestor = currentConversation ? chatParents.get(currentConversation) : undefined;
  while (ancestor && !ancestors.has(ancestor)) {
    ancestors.add(ancestor);
    ancestor = chatParents.get(ancestor);
  }
  const ancestorKey = JSON.stringify([...ancestors]);
  useEffect(() => {
    const ids = JSON.parse(ancestorKey) as string[];
    setCollapsed((before) => {
      if (!ids.some((id) => before.has(id))) return before;
      return new Set([...before].filter((id) => !ids.includes(id)));
    });
  }, [currentConversation, ancestorKey]);
  // Opening a chat opens the project it is listed under. Only then: folding
  // the group again while reading the chat is the person's to do.
  const currentGroup = groups?.find((group) => group.nodes.some((node) => node.chat.id === currentConversation
    || ancestors.has(node.chat.id) || node.descendants.some((chat) => chat.id === currentConversation)))?.key;
  useEffect(() => {
    if (currentGroup === undefined) return;
    setFoldedProjects((before) => before.has(currentGroup)
      ? new Set([...before].filter((key) => key !== currentGroup)) : before);
  }, [currentConversation, currentGroup]);
  useEffect(() => { rememberCollapsedProjects(foldedProjects); }, [foldedProjects]);
  useEffect(() => { remember(COLLAPSED_KEY, JSON.stringify([...collapsed])); }, [collapsed]);
  useEffect(() => { remember(FILTER_KEY, filter); }, [filter]);

  useEffect(() => { seenChatIds.current = new Set(conversations.map((chat) => chat.id)); }, [conversations]);
  useEffect(() => () => clearTimeout(hold.current), []);
  const cancelHold = () => clearTimeout(hold.current);
  const archiveWorker = async (attemptId: string, archived: boolean) => {
    if (!onArchiveWorker || archiving) return;
    setArchiving(true);
    setArchiveError(null);
    try { await onArchiveWorker(attemptId, archived); }
    catch (error) { setArchiveError(error instanceof Error ? error.message : String(error)); }
    finally { setArchiving(false); }
  };
  const chooseFilter = (next: ChatFilter) => {
    setKeptMarked(new Set());
    setFilter(next);
  };
  const toggleDone = (chat: Conversation) => {
    const done = isChatDone(chat);
    const wouldLeave = (filter === "active" && !done) || (filter === "done" && done);
    setKeptMarked((before) => {
      const next = new Set(before);
      if (wouldLeave) next.add(chat.id);
      else next.delete(chat.id);
      return next;
    });
    onToggleDone(chat.id);
  };

  // A turn in flight that waits on nobody. A chat parked on a card for the
  // person has a turn on record and is not working: its row draws no working
  // mark, and its pending badge, which is unchanged, says what it waits for.
  const working = (id: string) => busy.has(id) && !waiting.has(id);

  const renderChat = ({ chat, children, descendants }: ChatNode, groupKey?: string): ReactNode => {
    const expanded = !collapsed.has(chat.id);
    const workingCount = descendants.filter((child) => working(child.id)).length;
    const unreadCount = descendants.filter((child) => isUnread(child, currentConversation)).length;
    const childListId = `chat-agents-${chat.id}`;
    const parent = conversationById.get(chatParents.get(chat.id) ?? "");
    const going = deleting.has(chat.id);
    const isLeaving = leaving.has(chat.id);
    const unread = isUnread(chat, currentConversation);
    const done = isChatDone(chat);
    const project = projectById.get(chat.projectId);
    const projectInfo = projectInfoOf(chat);
    const projectSummary = conversationProjectSummary(
      projectInfo,
      (id, fallback) => projectById.get(id)?.name ?? fallback ?? "Unknown project",
    );
    // Coloured by where the work is, not where the chat was started: a
    // coordinator homed in General takes its tasks' project.
    const chatTintStyle = conversationTintStyle(projectInfo, knownProjects);
    const projectName = project?.name ?? "Unknown project";
    const attempt = orchestration.attempts.find((item) => item.workerChatKey === `chat:${chat.id}`);
    const task = attempt && orchestration.tasks.find((item) => item.id === attempt.taskId);
    const archived = attempt?.archivedAt != null;
    const archiveReason = attempt && !archived ? workerArchiveDisabledReason(orchestration, attempt) : null;
    const workflow = chatSnapshot(orchestration, `chat:${chat.id}`);
    // An archived run was put away by the person; it does not speak for the
    // row. A run that waits on the person does, before a newer one that only
    // runs: the line and the badge beside it are one reading (`lib/runWaits`).
    const run = rowRun(workflow, pendingView.held);
    const ownsRun = !showArchived && workflow.runs.length > 0;
    // A run's worker chats are not listed here. Its task list opens beside the
    // chat list when this row is picked, and stays while a worker is open, so
    // that list IS the way to them; a second copy here was the same tasks twice.
    const runChatKeys = new Set(workflow.attempts.map((item) => item.workerChatKey));
    const otherChildren = ownsRun ? children.filter((child) => !runChatKeys.has(`chat:${child.chat.id}`)) : children;
    const hasChildren = otherChildren.length > 0;
    const openWorker = ownsRun && runChatKeys.has(`chat:${currentConversation}`);
    // A main chat idle between turns while its workers run is still running:
    // its ring goes round for them. Only this chat's own runs count, so a
    // neighbour in the same project keeps still.
    const tasksWorking = workingTaskCount(workflow, pendingView.held);
    // A worker's chat says its task and where its attempt is; a main chat,
    // its run. What the line leads with has a colour of its own only where
    // it is a decision of the person's or a failure (`lib/chatWorkflow`).
    const workflowLine = task && attempt ? workerLine(task, attempt) : run ? chatRunLine(workflow, run, pendingView.held) : null;
    const workflowLabel = workflowLine?.text ?? null;
    const branch = projectInfo.status === "home" ? (attempt?.branch || (parent ? "" : branches[chat.projectId])) : "";
    const projectContext = branch ? `${projectName} | ${branch}` : projectName;
    // A row whose heading already names its one project has no project line.
    const headingSaysProject = groupKey !== undefined && groupKey === (projectInfo.status === "home" ? projectInfo.homeProjectId
      : projectInfo.destinations.length === 1 ? projectInfo.destinations[0].projectId : undefined);
    // What a row no heading speaks for says of its project, at the head of its
    // second line. A project that is gone has the "?" tile and says no more.
    const where = headingSaysProject ? null
      : projectInfo.status === "home" ? project?.name ?? null
      : projectInfo.status === "discussion" ? "Discussion"
      : projectInfo.status === "unknown" ? "Project unknown"
      : projectInfo.status === "loading" ? "Projects loading…" : null;
    const model = modelFromId(chat.modelId ?? null);
    // Agents mode: a chat handed to a registered agent is named for the agent,
    // not the model it runs on; the model stays in the tooltip.
    const persona = personaOf(`chat:${chat.id}`);
    const latest = latestResponse(getPreviewMessages?.(chat.id) ?? chat.messages);
    // Everything this chat and its hidden task chats are waiting on you for.
    const pending = showArchived ? [] : pendingView.forRow(chat.id);
    const snippet = going ? "Deleting…"
      : latest?.text ?? chat.latestResponse ?? (working(chat.id) ? "Working…" : "No response yet");

    return (
      <AnimatedChatRow id={chat.id} entering={listed === "settled" && !seenChatIds.current.has(chat.id)} leaving={isLeaving} push={donePush.phases.get(chat.id)} key={chat.id}>
        <div className={[
          "chat", chat.id === currentConversation ? "is-on" : "",
          running.has(chat.id) ? "is-live" : "", working(chat.id) ? "is-busy" : "",
          tasksWorking > 0 ? "is-tasks-running" : "",
          going ? "is-going" : "", isLeaving ? "is-leaving" : "",
          chat.pinned ? "is-pinned" : "", renaming === chat.id ? "is-renaming" : "",
          unread ? "is-unread" : "", done ? "is-done" : "", openWorker ? "is-worker-on" : "",
          pending.length ? "has-pending" : "", completing.has(chat.id) ? "is-completing" : "",
        ].filter(Boolean).join(" ")} style={chatTintStyle}>
          {renaming === chat.id ? (
            <form className="chat-rename" onSubmit={(event) => {
              event.preventDefault();
              const input = event.currentTarget.elements.namedItem("chat-title");
              if (input instanceof HTMLInputElement && input.value.trim()) onRename(chat.id, input.value);
              setRenaming(null);
            }}>
              <input name="chat-title" className="chat-rename-input" defaultValue={chat.title}
                aria-label="Chat title" maxLength={48} autoFocus
                onFocus={(event) => event.currentTarget.select()}
                onBlur={(event) => {
                  if (event.currentTarget.value.trim()) onRename(chat.id, event.currentTarget.value);
                  setRenaming(null);
                }}
                onKeyDown={(event) => {
                  if (event.key !== "Escape") return;
                  event.preventDefault(); setRenaming(null);
                }} />
            </form>
          ) : (
            <ChatPreviewButton chat={chat} enabled={!going && !isLeaving && !actionsId}
              busy={busy.has(chat.id)} getPreviewMessages={getPreviewMessages} loadPreview={loadPreview}
              className="chat-btn" type="button"
              aria-label={`${unread ? "Unread, " : ""}${chat.title}, ${projectSummary}${branch ? `, branch ${branch}` : ""}${persona ? `, with ${persona.name}` : model ? `, ${model.name} ${model.model}` : ""}${working(chat.id) ? ", working" : running.has(chat.id) ? ", session running" : ""}${completing.has(chat.id) ? ", completing" : ""}${tasksWorking > 0 ? `, ${tasksWorking} ${tasksWorking === 1 ? "task" : "tasks"} running` : ""}${pending.length ? `, ${pendingLabel(pending)}` : ""}${done ? ", done" : ""}${chat.pinned ? ", pinned" : ""}`}
              disabled={isLeaving} aria-current={chat.id === currentConversation ? "page" : undefined}
              aria-description={`${parent ? `Agent chat under ${parent.title}. ` : ""}Hover to preview. Hold for chat actions.`}
              onPointerDown={(event) => {
                cancelHold(); held.current = false;
                if (event.pointerType === "mouse" || going || isLeaving || !window.matchMedia("(max-width: 859.98px), (pointer: coarse)").matches) return;
                holdStart.current = { x: event.clientX, y: event.clientY };
                hold.current = setTimeout(() => { held.current = true; setActionsId(chat.id); }, 500);
              }}
              onPointerMove={(event) => {
                if (Math.hypot(event.clientX - holdStart.current.x, event.clientY - holdStart.current.y) > 10) cancelHold();
              }}
              onPointerUp={cancelHold} onPointerCancel={cancelHold}
              onContextMenu={(event) => {
                if (!window.matchMedia("(max-width: 859.98px), (pointer: coarse)").matches) return;
                event.preventDefault(); cancelHold();
                if (!going && !isLeaving) setActionsId(chat.id);
              }}
              onClick={() => {
                if (held.current) { held.current = false; return; }
                onPickConversation(chat);
              }}>
              <span className="chat-summary">
                <span className="chat-heading">
                  <span className="chat-title">{chat.title}</span>
                  {unread && <span className="chat-unread-dot" aria-hidden="true" />}
                  <time className="chat-time" dateTime={new Date(chat.updatedAt).toISOString()} title={new Date(chat.updatedAt).toLocaleString()}>{chatTime(chat.updatedAt)}</time>
                </span>
                {/* One second line, always: where (only with no heading to say
                    it), then the run's status when a run speaks for the row,
                    else the reply; then whoever the chat is with. */}
                <span className="chat-line">
                  {where && <span className="chat-where" title={projectContext}>{where}</span>}
                  {workflowLabel
                    ? <span key="status" className="chat-workflow-status" data-tone={workflowLine?.tone ?? undefined} title={workflowLabel}>{workflowLabel}</span>
                    : <span key="snippet" className="chat-snippet">{plainSnippet(snippet)}</span>}
                  {persona ? (
                    <span className="chat-model chat-persona" title={`${persona.name}${model ? ` · ${model.name} ${model.model}` : ""}`}>
                      <AgentAvatar name={persona.name} avatar={persona.avatar} id={persona.id ?? persona.name} size={14} removed={persona.removed} decorative />
                      <span>{persona.name}</span>
                    </span>
                  ) : model && (
                    <span className="chat-model" title={`Active model: ${model.name} · ${model.model}`}>
                      <AgentLogo agent={model.agent} size={10} />
                      <span>{model.model}</span>
                    </span>
                  )}
                </span>
                {!headingSaysProject && projectInfo.status === "projects" && <span className="chat-meta">
                  <ConversationProjects info={projectInfo} projects={knownProjects} taskCount={!run} />
                </span>}
              </span>
            </ChatPreviewButton>
          )}
          <Arrive when={renaming !== chat.id && pending.length > 0} className="chat-pending-slot">
            <PendingActionBadge className="chat-pending" actions={pending} subject={chat.title} />
            {/* What the second line said, beside the badge that took its place. */}
            <span className="chat-pending-rest" data-tone={workflowLine?.tone ?? undefined} aria-hidden="true">{workflowLabel ?? plainSnippet(snippet)}</span>
          </Arrive>

          {/* One slot on the left, answering three questions at once: whose
              project this is, whether it is running, and whether you are
              finished with it. They were three separate marks before —
              a letter tile down in the meta line, a coloured dot and a pin in
              a 14px gutter — none of them big enough to read and all of them
              competing for the same corner.

              So the project logo IS the control. A ring runs around it while a
              turn is in flight; a tick badge sits on it once the chat has been
              ticked off; and under the pointer the logo gives way to the tick
              itself, which is what double-tapping does. Nothing moves when it
              changes: every state is drawn inside the same 30px square.
              The ring also goes round while the chat's tasks are working,
              even with the chat itself idle between turns. */}
          <button className="chat-badge" type="button" aria-pressed={done}
            title={done ? "Double-click or double-tap to mark not done" : "Double-click or double-tap to mark done"}
            aria-label={`${done ? "Mark not done" : "Mark done"}: ${chat.title}`}
            aria-description="Double-click or double-tap. With a keyboard, press Enter or Space."
            disabled={going || isLeaving || !!leadThreadAgent(chat)}
            onBlur={() => { badgeTap.current = null; }}
            onClick={(event) => {
              event.stopPropagation();
              const previous = badgeTap.current;
              badgeTap.current = null;
              // Touch browsers need not emit dblclick. Count clicks on the
              // same badge; detail 0 preserves keyboard and assistive activation.
              if (event.detail === 0 || (previous?.chatId === chat.id && event.timeStamp - previous.at <= 500)) {
                toggleDone(chat);
              } else {
                badgeTap.current = { chatId: chat.id, at: event.timeStamp };
              }
            }}>
            <ConversationProjectAvatar info={projectInfo} projects={knownProjects} />
            {/* Three strokes on one path, all of them always rendered and
                transparent at rest: a ring that appeared by mounting would
                arrive a frame late and jump. The track is the still ring; the
                snake and the pellet only have a colour while a turn or a
                task is in flight. */}
            <svg className="chat-badge-ring" viewBox="0 0 32 32" aria-hidden="true">
              <rect className="chat-badge-track" x="1" y="1" width="30" height="30" rx="8" />
              <rect className="chat-badge-snake" x="1" y="1" width="30" height="30" rx="8" />
              <rect className="chat-badge-pellet" x="1" y="1" width="30" height="30" rx="8" />
            </svg>
            <span className="chat-badge-tick" aria-hidden="true"><TickIcon done={done} /></span>
            {done && <span className="chat-badge-check" aria-hidden="true"><CheckIcon /></span>}
            {chat.pinned && <span className="chat-badge-pin" aria-hidden="true"><PinIcon /></span>}
          </button>
          {renaming !== chat.id && <SidebarMenu className="chat-actions-trigger"
            label={`Actions for ${chat.title}`} open={actionsId === chat.id}
            onOpenChange={(open) => setActionsId(open ? chat.id : null)} disabled={isLeaving}
            icon={going ? <DeleteCountdownIcon ms={deleteMs} /> : undefined}
            items={[
              { id: "rename", label: "Rename chat", icon: <PencilIcon />, disabled: going, onSelect: () => setRenaming(chat.id) },
              { id: "pin", label: chat.pinned ? "Unpin chat" : "Pin chat", icon: <PinIcon />, disabled: going, onSelect: () => onPin(chat.id) },
              ...(attempt && onArchiveWorker ? [{ id: "archive", label: archived ? "Restore worker" : "Archive worker", icon: <ArchiveIcon />,
                disabled: archiving || !!archiveReason || (!archived && busy.has(chat.id)),
                title: archiveReason ?? (archived ? "Return this worker to the chat list." : "Hide this worker; its chat and task history are kept."),
                onSelect: () => void archiveWorker(attempt.id, !archived) }] : []),
              ...(!isWorkerChat(chat.id, chatParents) && !leadThreadAgent(chat) ? [{ id: "delete", label: going ? "Cancel delete" : "Delete chat", icon: <TrashIcon />, danger: true, keepOpen: !going, onSelect: () => onDelete(chat.id) }] : []),
            ]} />}
          {hasChildren && (
            <button className="chat-children-toggle" type="button"
              aria-label={`${expanded ? "Collapse" : "Expand"} agent chats for ${chat.title}`}
              aria-expanded={expanded} aria-controls={childListId}
              disabled={isLeaving}
              onClick={() => setCollapsed((before) => {
                const next = new Set(before);
                if (next.has(chat.id)) next.delete(chat.id);
                else next.add(chat.id);
                return next;
              })}>
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m9 5 7 7-7 7" /></svg>
              <span>{`${otherChildren.length} ${otherChildren.length === 1 ? "agent" : "agents"}`}</span>
              {workingCount > 0 && <span className="chat-children-working">{workingCount} working</span>}
              {unreadCount > 0 && <span className="chat-children-unread">{unreadCount} unread</span>}
            </button>
          )}
        </div>
        {hasChildren && (
          <div id={childListId} hidden={!expanded}>
            {expanded && otherChildren.length > 0 && <ul className="chat-children" aria-label={`Agent chats for ${chat.title}`}>
              {otherChildren.map((child) => renderChat(child, groupKey))}
            </ul>}
          </div>
        )}
      </AnimatedChatRow>
    );
  };

  const toggleProject = (key: string) => setFoldedProjects((before) => {
    const next = new Set(before);
    if (!next.delete(key)) next.add(key);
    return next;
  });

  // One button for every listed project: it folds them while any is open, and
  // opens them once none is. A project that is not listed keeps its own state.
  const anyOpen = !!groups?.some((group) => !foldedProjects.has(group.key));
  const toggleAllProjects = () => setFoldedProjects((before) => {
    const next = new Set(before);
    for (const { key } of groups ?? []) {
      if (anyOpen) next.add(key);
      else next.delete(key);
    }
    return next;
  });
  const allLabel = anyOpen ? "Collapse all projects" : "Expand all projects";

  // Counted in rows, as the heading counts them: a chat whose task chats are
  // working is one working chat.
  const hiddenIn = (nodes: readonly ChatNode[]): HiddenChats => {
    const total = { waiting: 0, working: 0, unread: 0 };
    for (const { chat, descendants } of nodes) {
      const chats = [chat, ...descendants];
      if (pendingView.forRow(chat.id).length > 0) total.waiting += 1;
      if (chats.some((item) => working(item.id))
        || workingTaskCount(chatSnapshot(orchestration, `chat:${chat.id}`), pendingView.held) > 0) total.working += 1;
      if (chats.some((item) => isUnread(item, currentConversation))) total.unread += 1;
    }
    return total;
  };

  const renderGroup = ({ key, nodes }: ChatProjectGroup): ReactNode => {
    const project = projectById.get(key);
    const open = !foldedProjects.has(key);
    const listId = `chat-group-${key || "other"}`;
    return <div className="chat-group" key={key}>
      <ChatProjectGroupHead groupKey={key} name={key === OTHER_CHATS ? "Other chats" : project?.name ?? "Unknown project"}
        color={project && projectColor(project)} branch={branches[key]} count={nodes.length} open={open} listId={listId}
        hidden={open ? NOTHING_HIDDEN : hiddenIn(nodes)} onToggle={() => toggleProject(key)} />
      <ul id={listId} className="chat-list task-chat-list" hidden={!open}>
        {open && nodes.map((node) => renderChat(node, key))}
      </ul>
    </div>;
  };

  const closeArchived = () => { setShowArchived(false); setKeptMarked(new Set()); };
  const recentMenu = [
    ...chatFilterOptions(activeConversations, filter).map((option) => ({
      id: option.filter, label: option.label, checked: !showArchived && option.checked,
      onSelect: () => { closeArchived(); chooseFilter(option.filter); },
    })),
    ...(archivedConversations.length || showArchived ? [{
      id: "archived", label: `Archived workers (${archivedConversations.length})`, icon: <ArchiveIcon />,
      checked: showArchived, separator: true,
      onSelect: () => { setShowArchived(true); setKeptMarked(new Set()); },
    }] : []),
    ...(deletedCount && onShowDeleted ? [{
      id: "trash", label: `Deleted chats (${deletedCount})`, icon: <TrashIcon />,
      separator: !(archivedConversations.length || showArchived), onSelect: onShowDeleted,
    }] : []),
  ];
  const recentLabel = showArchived ? "Archived" : CHAT_FILTER_LABELS[filter];

  return (
    <nav className={`sidebar task-sidebar${identity === "settled" ? "" : ` ${entryClass(identity)}`}`} aria-label={leadsOnly ? "Leads" : "Chats"}>
      {/* On a phone this scrolls and the places menu is the first thing in it:
          it leaves with the list and is back only at the top. On a desktop the
          menu stays put and the list under it scrolls. */}
      <div className="task-chat-scroll">
        <div id="chats-navigation" className="sidebar-toolbar">
          {/* The column is the full height of the window, so its first row sits
              level with the top bar beside it and carries the name of the app —
              the one place it does. The top bar beside it names the page. */}
          <div className="sidebar-head">
            <img className="sidebar-logo" src={`${import.meta.env.BASE_URL}icon-192.png`} alt="" aria-hidden="true" />
            <span className="sidebar-title">OctiqFlow <span className="sidebar-version">v{__APP_VERSION__}</span></span>
            {onCollapse && <button className="sidebar-collapse" type="button" onClick={onCollapse}
              aria-label="Hide sidebar" title="Hide sidebar">
              <CollapseIcon />
            </button>}
          </div>
          <ul className="sidebar-places" aria-label="App">
            <li><button className="sidebar-place sidebar-new-chat" type="button" onClick={onNewChat}>
              <NewChatIcon /><span>{newLabel}</span>
            </button></li>
            {onSearch && <li><button className="sidebar-place" type="button" onClick={onSearch}
              aria-current={activeView === "search" ? "page" : undefined}>
              <SearchIcon /><span>Search chats</span>
            </button></li>}
            {onProjects && <li><button className="sidebar-place" type="button" onClick={onProjects}
              aria-current={activeView === "projects" ? "page" : undefined}>
              <ProjectsIcon /><span>Projects</span>
            </button></li>}
            {onAgents && <li><button className="sidebar-place" type="button" onClick={onAgents}
              aria-current={activeView === "agents" ? "page" : undefined}>
              <AgentsIcon /><span>Agents</span>
            </button></li>}
            {onDisk && <li><button className="sidebar-place" type="button" onClick={onDisk}
              aria-current={activeView === "disk" ? "page" : undefined}>
              <DiskIcon /><span>Disk</span>
            </button></li>}
            {onPullRequests && <li><button className="sidebar-place" type="button" onClick={onPullRequests}
              aria-current={activeView === "pulls" ? "page" : undefined}>
              <PullRequestIcon /><span>Pull requests</span>
            </button></li>}
            {onSettings && <li className="sidebar-settings">{settingsRow()}</li>}
          </ul>
        </div>

        {archiveError && <div className="sidebar-archive-error" role="alert">{archiveError}<StatusDismiss label="Dismiss" visible onClick={() => setArchiveError(null)} /></div>}
        {leadOpenError && <p className="lead-error" role="alert">{leadOpenError}</p>}
        {!navigationReady && !everyChat.length ? <div className="lead-placeholder" aria-hidden="true" /> : leadsOnly ? <LeadList reading={leadReading} conversations={everyChat} current={currentConversation} busy={busy} waiting={waiting} opening={openingLead} onOpen={onOpenLead ?? (() => {})} /> : listed === "held" ? null : conversations.length > 0 || showArchived ? (
          <div ref={chatList} className={`task-chat-content${listed === "entering" ? " enter-fade" : ""}`}>
            {pinnedNodes.length > 0 && <section className="sidebar-chat-section" aria-labelledby="sidebar-pinned-heading">
              <h2 id="sidebar-pinned-heading" className="sidebar-section-heading">Pinned</h2>
              <ul className="chat-list task-chat-list">{pinnedNodes.map((node) => renderChat(node))}</ul>
            </section>}
            {/* The heading stays whenever there are chats, even with nothing
                under it: it carries the only way to change the view. */}
            <section className="sidebar-chat-section" aria-labelledby="sidebar-recent-heading">
              <div className="sidebar-section-head" {...headLabel.handlers}>
                <h2 id="sidebar-recent-heading" className="sidebar-section-heading">{showArchived ? "Archived workers" : "Recent"}</h2>
                {groups && groups.length > 1 && <button type="button" className="sidebar-fold-all" data-icon-action
                  aria-label={allLabel} title={allLabel} onClick={toggleAllProjects}><FoldAllIcon open={anyOpen} /></button>}
                <SidebarMenu className="sidebar-filter-trigger"
                  label={`Show chats: ${recentLabel}`}
                  open={filterOpen} onOpenChange={setFilterOpen}
                  icon={<><span>{recentLabel}</span><ChevronIcon /></>}
                  items={recentMenu} />
                {headLabel.label}
              </div>
              {recentNodes.length === 0 ? emptyRecent() : groups ? groups.map(renderGroup)
                // Flat because the groups are on their way: a row drawn as it
                // will be under its heading does not change height then.
                : <ul className="chat-list task-chat-list">{recentNodes.map((node) => renderChat(node, showArchived ? undefined : node.chat.projectId))}</ul>}
            </section>
          </div>
        ) : (
          <div className="sidebar-empty"><span>No chats yet</span>{allowEmptyCreate && <button type="button" onClick={onNewChat}>Start your first chat</button>}</div>
        )}
      </div>

      {onResize && <span className="nav-resizer" onPointerDown={onResize} role="separator"
        aria-orientation="vertical" aria-label="Resize the chat column" />}
    </nav>
  );

  function settingsRow(): ReactNode {
    return <div className="sidebar-appearance-row">
      <button className="sidebar-place" type="button" onClick={onSettings}
        aria-current={activeView === "settings" ? "page" : undefined}>
        <SettingsIcon /><span>Settings</span>
      </button>
      <AppearanceToggle />
    </div>;
  }

  function emptyRecent(): ReactNode {
    if (showArchived) {
      return <div className="sidebar-empty" role="status">
        <span>No archived workers.</span>
        <button type="button" onClick={closeArchived}>Show active chats</button>
      </div>;
    }
    // An empty list under a filter is not an empty app, and offering to start
    // a first chat to somebody with forty of them is how a filter gets
    // mistaken for a loss.
    if (filter !== "active") {
      return <div className="sidebar-empty" role="status">
        <span>{filter === "done" ? "No chats are ticked off." : "Every chat is pinned."}</span>
        <button type="button" onClick={() => chooseFilter("active")}>Show active chats</button>
      </div>;
    }
    const ticked = activeConversations.some((chat) => isChatDone(chat) && !chat.pinned);
    return ticked && !listedConversations.some((chat) => !chat.pinned)
      ? <div className="sidebar-empty" role="status">
        <span>Every chat is ticked off.</span>
        <button type="button" onClick={() => chooseFilter("done")}>Show done chats</button>
      </div>
      : <div className="sidebar-empty" role="status">
        <span>{pinnedNodes.length > 0 ? "Every active chat is pinned." : "No active chats."}</span>
      </div>;
  }
}

/** What double-tapping the logo will do: an empty ring, or a ticked one to take the
 *  tick back. A ring rather than a box because the logo behind it is already
 *  square, and a stroke rather than a fill — the accent is a tint here, never
 *  a block of colour. */
function TickIcon({ done }: { done: boolean }) {
  return <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor"
    strokeWidth={done ? 2.4 : 1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <circle cx="12" cy="12" r="9" />
    {done && <path d="m8 12 2.8 2.8L16 9.6" />}
  </svg>;
}

/** The small mark left ON the logo of a chat already ticked off — what says so
 *  when the pointer is somewhere else entirely. */
function CheckIcon() {
  return <svg width="9" height="9" viewBox="0 0 24 24" fill="none" stroke="currentColor"
    strokeWidth="4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="m5 12.5 4.5 4.5L19 7" />
  </svg>;
}

export function chatTime(timestamp: number): string {
  const date = new Date(timestamp);
  const today = new Date();
  if (date.toDateString() === today.toDateString()) return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  today.setDate(today.getDate() - 1);
  if (date.toDateString() === today.toDateString()) return "Yesterday";
  return date.toLocaleDateString([], { month: "short", day: "numeric", ...(date.getFullYear() !== today.getFullYear() ? { year: "numeric" as const } : {}) });
}

/** A row that is about to leave takes the keyboard with it unless the focus
 *  is moved first: to the next row's chat button, else the previous one's, else
 *  the list's own view menu. */
function releaseFocus(root: HTMLElement | null, id: string) {
  const active = document.activeElement;
  if (!root || !(active instanceof HTMLElement)) return;
  const rows = [...root.querySelectorAll<HTMLElement>(".task-chat-list > li.chat-row[data-row]")];
  const index = rows.findIndex((row) => row.dataset.row === id);
  if (index < 0 || !rows[index].contains(active)) return;
  const target = [rows[index + 1], rows[index - 1]]
    .map((row) => row?.querySelector<HTMLElement>(".chat-btn:not(:disabled)"))
    .find(Boolean) ?? root.querySelector<HTMLElement>(".sidebar-filter-trigger");
  target?.focus({ preventScroll: true });
}

function AnimatedChatRow({ id, entering, leaving, push, children }: { id: string; entering: boolean; leaving: boolean; push?: PushPhase; children: ReactNode }) {
  const [isEntering, setIsEntering] = useState(() => entering && !(typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches));
  useEffect(() => {
    if (!isEntering) return;
    const frame = requestAnimationFrame(() => setIsEntering(false));
    return () => cancelAnimationFrame(frame);
  }, [isEntering]);
  // `data-row` is how a row that changes place is followed (`lib/rowMotion`).
  return <li data-row={id} className={["chat-row", isEntering ? "is-entering" : "", leaving ? "is-leaving" : "",
    push === "pushing" ? "is-pushing" : "", push === "collapsing" ? "is-collapsing" : ""].filter(Boolean).join(" ")}>
    <div className="chat-row-content">{children}</div>
    {push === "pushing" && <DonePushRobot />}
  </li>;
}

function SearchIcon() { return <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="m20 20-4-4" /></svg>; }
function CollapseIcon() { return <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2" /><path d="M9 4v16M15 10l-2 2 2 2" /></svg>; }
function NewChatIcon() { return <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M20 12.5V18a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h5.5" /><path d="m12 12 7.5-7.5a2.12 2.12 0 0 1 3 3L15 15l-4 1 1-4Z" /></svg>; }
function ArchiveIcon() { return <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M4 7h16" /><path d="M6 7v12h12V7" /><path d="M3 4h18v3H3z" /><path d="M10 11h4" /></svg>; }
function TrashIcon() { return <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M3 6h18" /><path d="M8 6V4h8v2" /><path d="m6 6 1 14h10l1-14" /><path d="M10 10v6M14 10v6" /></svg>; }
function PinIcon() { return <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M12 17v5" /><path d="M5 17h14v-1.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a2 2 0 0 0 0-4H8a2 2 0 0 0 0 4h1v4.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24Z" /></svg>; }
/** Two chevrons that meet to fold and part to open: what a press will do. */
function FoldAllIcon({ open }: { open: boolean }) {
  return <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={open ? "m7 4 5 5 5-5M7 20l5-5 5 5" : "m7 9 5-5 5 5M7 15l5 5 5-5"} />
  </svg>;
}
function ChevronIcon() { return <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="m6 9 6 6 6-6" /></svg>; }
function SettingsIcon() { return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.6 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.6a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" /></svg>; }
function AgentsIcon() { return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><rect x="9" y="3" width="6" height="5" rx="1" /><rect x="3" y="16" width="6" height="5" rx="1" /><rect x="15" y="16" width="6" height="5" rx="1" /><path d="M12 8v4M6 16v-2h12v2" /></svg>; }
function PullRequestIcon() { return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><circle cx="6" cy="5" r="2" /><circle cx="18" cy="7" r="2" /><circle cx="6" cy="19" r="2" /><path d="M6 7v10M8 5h4a6 6 0 0 1 6 6v-2" /></svg>; }
function ProjectsIcon() { return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z" /></svg>; }
function PencilIcon() { return <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M12 20h9" /><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L8 18l-4 1 1-4Z" /></svg>; }

function DiskIcon() { return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="3" /><path d="M3 14h18M7 17h.01M11 17h.01" /></svg>; }
