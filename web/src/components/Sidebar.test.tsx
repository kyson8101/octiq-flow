import { afterEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { Message } from "../lib/chat";
import type { Conversation } from "../lib/store";
import { workerChatParents, type OrchestrationSnapshot } from "../lib/orchestration";
import { taskBoardFixture } from "../lib/__fixtures__/agentTaskBoard";
import { pendingByTask, type PendingAction } from "../lib/pendingActions";
import { NO_PENDING_ACTIONS, PendingActionsContext, type PendingActionsView } from "./PendingActionBadge";
import { Sidebar, type Project } from "./Sidebar";
import stylesCss from "../lib/stylesText";
import mobileSidebarCss from "./MobileSidebar.css?raw";

const projects: Project[] = [
  { id: "p1", name: "octiq-flow", initial: "OF", color: "#12ab34" },
  { id: "p2", name: "starfall-social" },
];

const message = (id: string, role: "user" | "assistant", text: string): Message => ({
  id, role, streaming: false, blocks: [{ kind: "text", text }],
});

const chat = (id: string, projectId = "p1", messages: Message[] = []): Conversation => ({
  id, projectId, title: `Task ${id}`, messages, createdAt: 1, updatedAt: 1,
});

const coordinatorLedger = (destinations: (string | null)[]): OrchestrationSnapshot => ({
  runs: [{ id: "run", coordinatorChatKey: "chat:cto", objective: "Ship", workspaceId: "general", rootPath: "/General", status: "completed", maxConcurrent: 2, createdAt: 1, updatedAt: 2 }],
  tasks: destinations.map((projectId, index) => ({
    id: `task-${index}`, runId: "run", title: `Task ${index}`, spec: "Do it", dependsOn: [], status: "completed" as const, createdAt: index, updatedAt: index,
    destination: projectId ? { projectId, projectName: projectId === "p1" ? "octiq-flow" : projectId === "p2" ? "starfall-social" : `Project ${projectId}`, repository: `/work/${projectId}` } : undefined,
  })),
  attempts: [], gates: [], messages: [],
});

function html(over: Partial<Parameters<typeof Sidebar>[0]> = {}, pendingView: PendingActionsView = NO_PENDING_ACTIONS) {
  return renderToStaticMarkup(
    <PendingActionsContext.Provider value={pendingView}>
      <Sidebar
        projects={projects} shelved={[]}
        conversations={[]} currentConversation={null} running={new Set()} busy={new Set()}
        onPickConversation={() => {}} onNewChat={() => {}} onDelete={() => {}}
        onPin={() => {}} onToggleDone={() => {}} onRename={() => {}}
        {...over}
      />
    </PendingActionsContext.Provider>,
  );
}

describe("task-oriented Sidebar", () => {
  it("paints cached chat titles before scheduling, projects and index answer", () => {
    const out = html({ conversations: [chat("cached")], projects: [], projectsReady: false,
      chatsReady: false, navigationReady: false });
    expect(out).toContain('class="chat-title">Task cached</span>');
    expect(out).not.toContain('class="lead-placeholder"');
    expect(out).not.toContain("No chats yet");
  });
  it("keeps the cold navigation placeholder when neither cache nor host is known", () => {
    const out = html({ navigationReady: false, chatsReady: false, projectsReady: false });
    expect(out).toContain('class="lead-placeholder"');
    expect(out).not.toContain("No chats yet");
  });

  it("offers Disk without agents mode", () => {
    const out = html({ onDisk: () => {}, activeView: "disk" });
    expect(out).toContain("<span>Disk</span>");
    expect(out).toContain('aria-current="page"><svg width="18" height="18"');
    expect(out).not.toContain("<span>Agents</span>");
  });
  it("presents one global chat list instead of project folders", () => {
    const out = html({ conversations: [chat("a"), chat("b", "p2")] });
    expect(out).toContain('aria-label="Chats"');
    expect(out).toContain('class="chat-list task-chat-list"');
    expect(out).not.toContain("proj-node");
    expect(out).not.toContain("proj-btn");
  });

  it("renders title, latest agent response, project, and active model in three rows", () => {
    const messages = [
      message("u1", "user", "Can you investigate?"),
      message("a1", "assistant", "I found the routing issue."),
      message("u2", "user", "Please fix it."),
    ];
    const out = html({ conversations: [{ ...chat("a", "p1", messages), modelId: "codex:sol" }] });
    expect(out).toContain('class="chat-title">Task a</span>');
    expect(out).toContain('class="chat-snippet">I found the routing issue.</span>');
    expect(out).toContain("project-avatar-text\">OF</span>");
    expect(out).toContain("octiq-flow</span>");
    expect(out).toContain('class="chat-model" title="Active model: Codex · Sol"');
    expect(out).toContain("Sol</span>");
    expect(out).toContain('aria-label="Task a, octiq-flow, Codex Sol"');
    expect(out).not.toContain("chat-project-dot");
    expect(out).not.toContain("You: Please fix it");
  });

  it("shows authoritative coordinator destinations across runs instead of its General home", () => {
    const ledger = coordinatorLedger(["p1", "p2", "p3", null]);
    const out = html({
      projects: [...projects, { id: "p3", name: "third-project" }],
      conversations: [{ ...chat("cto", "general"), pinned: true }],
      orchestration: ledger,
      coordinatorChatKeys: new Set(["chat:cto"]),
    });
    expect(out).toContain(">starfall-social</span>");
    expect(out).toContain("third-project, starfall-social, octiq-flow");
    expect(out).toContain(">+1</span>");
    expect(out).toContain(">+?</span>");
    // One run: its own progress is the whole count, said once.
    expect(out).toContain('class="chat-workflow-status" title="Completed · 4/4 done">Completed · 4/4 done</span>');
    expect(out).not.toContain("conversation-project-task-count");
    expect(out).toContain("1 task has no confirmed project, 4 tasks");
    expect(out).not.toContain(">General</span>");
    expect(out).toContain("pinned");
  });

  it("uses the run project for tasks without destinations, including its colour and row label", () => {
    const ledger = coordinatorLedger([null, null]);
    ledger.runs[0].workspaceId = "p1";
    const out = html({
      conversations: [chat("cto", "p2")], orchestration: ledger,
      coordinatorChatKeys: new Set(["chat:cto"]),
    });
    expect(out).toContain('data-row="group:p1"');
    expect(out).toContain('aria-label="Task cto, octiq-flow, 2 tasks');
    expect(out).toContain('--chat-project-color:#12ab34');
    expect(out).toContain('project-avatar-text">OF</span>');
    expect(out).not.toContain("Project unknown");
    expect(out).not.toContain("conversation-project-unknown");
  });

  it("tells the run on show apart from every task the chat has had", () => {
    const ledger = coordinatorLedger(["p1", "p1"]);
    const out = html({
      conversations: [chat("cto", "general")],
      orchestration: {
        ...ledger,
        runs: [ledger.runs[0], { ...ledger.runs[0], id: "now", status: "running", createdAt: 3, updatedAt: 3 }],
        tasks: [ledger.tasks[0], { ...ledger.tasks[1], runId: "now", status: "running" }],
      },
      coordinatorChatKeys: new Set(["chat:cto"]),
    });
    expect(out).toContain('title="Running · 0/1 done · 2 tasks in 2 runs">Running · 0/1 done · 2 tasks in 2 runs</span>');
    expect(out).not.toContain(">2 tasks</span>");
  });

  it("shows an agent's Markdown answer as plain words in the row", () => {
    const out = html({ conversations: [{ ...chat("a"),
      latestResponse: "- **Mango Juice** · reviewed `44c1fc0` and the [plan](https://x.test)" }] });
    expect(out).toContain('class="chat-snippet">Mango Juice · reviewed 44c1fc0 and the plan</span>');
  });

  it("keeps no-task and ledger-loading coordinator states truthful", () => {
    const discussion = html({
      conversations: [chat("cto", "general")],
      orchestration: { ...coordinatorLedger([]), runs: [] },
      coordinatorChatKeys: new Set(["chat:cto"]),
    });
    expect(discussion).toContain("Discussion");
    expect(discussion).not.toContain(">General</span>");

    const loading = html({
      conversations: [chat("cto", "general")],
      ledgerSnapshot: null,
      coordinatorChatKeys: new Set(["chat:cto"]),
    });
    expect(loading).toContain("Projects loading…");
    expect(loading).not.toContain(">General</span>");
  });

  it("says the branch on the project's heading, and names the project on a row only where no heading does", () => {
    const branches = { p1: "feature/chat-list-branch", p2: "" };
    const out = html({ conversations: [chat("a"), chat("b", "p2")], branches });
    expect(out).toContain('aria-label="octiq-flow, branch feature/chat-list-branch, 1 chat"');
    expect(out).toContain('aria-label="starfall-social, 1 chat"');
    expect(out).toContain('aria-label="Task a, octiq-flow, branch feature/chat-list-branch"');
    expect(out).not.toContain("chat-where");
    // Pinned mixes projects under one heading, so its rows name theirs.
    expect(html({ conversations: [{ ...chat("a"), pinned: true }], branches }))
      .toContain('class="chat-where" title="octiq-flow | feature/chat-list-branch">octiq-flow</span>');
  });

  it("keeps a waiting row's reply beside its badge", () => {
    const asks = [{ kind: "question" } as unknown as PendingAction];
    const out = html({ conversations: [{ ...chat("a"), latestResponse: "Which port?" }] },
      { ...NO_PENDING_ACTIONS, forRow: () => asks });
    expect(out).toContain('class="chat-pending-rest" aria-hidden="true">Which port?</span>');
  });

  describe("project groups", () => {
    afterEach(() => { vi.unstubAllGlobals(); });
    const fold = (...keys: string[]) => vi.stubGlobal("localStorage", {
      getItem: (key: string) => key === "octiq.chat.collapsed-projects" ? JSON.stringify(keys) : null,
      setItem: () => {}, removeItem: () => {},
    });
    const headings = (out: string) => [...out.matchAll(/class="chat-group-toggle"[^>]*aria-label="([^"]*)"/g)].map((match) => match[1]);

    it("lists a chat under the project of its heading, and gives no heading to a project with nothing listed", () => {
      const out = html({
        projects: [...projects, { id: "p3", name: "quiet" }],
        conversations: [chat("b", "p2"), chat("a"), chat("c", "p2"), { ...chat("d", "p3"), doneAt: 5 }],
      });
      expect(headings(out)).toEqual(["octiq-flow, 1 chat", "starfall-social, 2 chats"]);
      const order = ['data-row="group:p1"', 'data-row="a"', 'data-row="group:p2"', 'data-row="b"', 'data-row="c"'].map((mark) => out.indexOf(mark));
      expect(order.every((at) => at > 0)).toBe(true);
      expect([...order].sort((a, b) => a - b)).toEqual(order);
    });

    it("groups at once on a page load, by where each chat was last listed", () => {
      vi.stubGlobal("localStorage", {
        getItem: (key: string) => key === "octiq.chat.project-places" ? JSON.stringify({
          projects: [{ id: "p1", name: "octiq-flow" }, { id: "p2", name: "starfall-social" }], places: { a: "p1", cto: "p2" },
        }) : null,
        setItem: () => {}, removeItem: () => {},
      });
      const conversations = [chat("cto", "general"), chat("a")];
      const grouped = ["octiq-flow, 1 chat", "starfall-social, 1 chat"];
      // Nothing answered; then the project list alone, the ledger still out.
      expect(headings(html({ conversations, projects: [], projectsReady: false, ledgerSnapshot: null, coordinatorChatKeys: null }))).toEqual(grouped);
      const waiting = html({ conversations, ledgerSnapshot: null, coordinatorChatKeys: new Set(["chat:cto"]) });
      expect(headings(waiting)).toEqual(grouped);
      expect(waiting).not.toContain("Projects loading…");
      // The ledger's answer wins over what was remembered.
      expect(headings(html({ conversations, orchestration: coordinatorLedger(["p1"]), coordinatorChatKeys: new Set(["chat:cto"]) })))
        .toEqual(["octiq-flow, 2 chats"]);
    });

    it("stays flat on a browser's first load until the projects and every chat's work are known", () => {
      expect(headings(html({ conversations: [chat("a")], projectsReady: false }))).toEqual([]);
      const loading = html({ conversations: [chat("a"), chat("cto", "p2")], ledgerSnapshot: null, coordinatorChatKeys: new Set(["chat:cto"]) });
      expect(headings(loading)).toEqual([]);
      expect(loading).toContain("Task cto");
    });

    it("keeps a folded project's waiting, working and unread chats on its heading", () => {
      fold("p1");
      const asks = [{ kind: "question" } as unknown as PendingAction];
      const out = html({
        conversations: [{ ...chat("a"), readAt: 1 }, { ...chat("b"), updatedAt: 9 }, { ...chat("c"), readAt: 1 }, chat("d", "p2")],
        busy: new Set(["c"]),
      }, { ...NO_PENDING_ACTIONS, forRow: (id: string) => id === "a" ? asks : [] });
      expect(headings(out)[0]).toBe("octiq-flow, 3 chats, 1 waiting, 1 working, 1 unread");
      expect(out).not.toContain("Task a");
      expect(out).toContain("Task d");
    });
  });

  it("puts the owning project's colour on each chat row", () => {
    const out = html({ conversations: [chat("a")] });
    expect(out).toContain('class="chat" style="--chat-project-color:#12ab34"');
  });

  describe("a coordinator row's colour follows where its work is, not its General home", () => {
    const withGeneral: Project[] = [...projects, { id: "general", name: "General", initial: "G", color: "#aa00ff" }];
    const coordinatorRow = (destinations: (string | null)[] | null, runs = true, knownProjects = withGeneral) => {
      const ledger = destinations === null ? null
        : runs ? coordinatorLedger(destinations) : { ...coordinatorLedger([]), runs: [] };
      return html({
        projects: knownProjects,
        conversations: [{ ...chat("cto", "general"), pinned: true }],
        orchestration: ledger ?? undefined, ledgerSnapshot: ledger,
        coordinatorChatKeys: new Set(["chat:cto"]),
      });
    };
    const rowStyle = (out: string) => /<div class="chat(?: [^"]*)?"( style="[^"]*")?/.exec(out)?.[1] ?? "";

    it("takes the one destination's colour and mark", () => {
      const out = coordinatorRow(["p1"]);
      expect(rowStyle(out)).toBe(' style="--chat-project-color:#12ab34"');
      expect(out).toContain('project-avatar-text">OF</span>');
      expect(out).not.toContain("#aa00ff");
      expect(out).not.toContain('project-avatar-text">G</span>');
      expect(out).toContain("is-pinned");
    });

    it("goes neutral across several projects, each project badge keeping its own colour", () => {
      const out = coordinatorRow(["p1", "p2"]);
      expect(rowStyle(out)).toBe("");
      expect(out).toContain("project-avatar is-medium is-neutral is-several");
      expect(out).toContain('class="conversation-project-chip is-registered" style="--conversation-project-color:#12ab34">octiq-flow</span>');
      expect(out).toMatch(/class="conversation-project-chip is-registered" style="--conversation-project-color:#[0-9a-f]{6}">starfall-social<\/span>/);
      expect(out).not.toContain("#aa00ff");
    });

    it("stays neutral while loading, in discussion, unknown or pointing at a removed project", () => {
      for (const out of [coordinatorRow(null), coordinatorRow([], false), coordinatorRow([null], true, projects), coordinatorRow(["gone"])]) {
        expect(rowStyle(out)).toBe("");
        expect(out).toContain("project-avatar is-medium is-neutral");
        expect(out).not.toContain("#aa00ff");
        expect(out).not.toContain('project-avatar-text">G</span>');
      }
      expect(coordinatorRow([null], true, projects)).toContain('is-neutral" aria-hidden="true">?</span>');
      expect(coordinatorRow(["gone"])).toContain('class="conversation-project-chip">Project gone</span>');
    });

    it("follows the destinations as the ledger changes", () => {
      expect(rowStyle(coordinatorRow([]))).toBe("");
      expect(rowStyle(coordinatorRow(["p1"]))).toContain("#12ab34");
      expect(rowStyle(coordinatorRow(["p1", "p2"]))).toBe("");
      expect(rowStyle(coordinatorRow(["p2"]))).toMatch(/--chat-project-color:#[0-9a-f]{6}/);
      expect(rowStyle(coordinatorRow(["p2"]))).not.toContain("#12ab34");
    });

    it("leaves an ordinary chat in General coloured by General", () => {
      const out = html({ projects: withGeneral, conversations: [chat("plain", "general")], coordinatorChatKeys: new Set(["chat:cto"]) });
      expect(rowStyle(out)).toBe(' style="--chat-project-color:#aa00ff"');
      expect(out).toContain('project-avatar-text">G</span>');
    });
  });

  it("uses the indexed latest response before a remote transcript is opened", () => {
    const out = html({
      conversations: [{ ...chat("a"), sessionId: "remote-session", latestResponse: "Saved on the other device." }],
    });
    expect(out).toContain('class="chat-snippet">Saved on the other device.</span>');
  });

  it("heads the full-height column with the app's name, then one compact list of places", () => {
    const out = html({ onCollapse: () => {} });
    expect(out.indexOf('class="sidebar-head"')).toBeLessThan(out.indexOf('class="sidebar-places"'));
    // The app's name and version live here, and only here (the top bar names the page).
    expect(out).toContain(`class="sidebar-title">OctiqFlow <span class="sidebar-version">v${__APP_VERSION__}</span></span>`);
    expect(out).toContain('aria-label="Hide sidebar"');
    expect(out).toContain('class="sidebar-place sidebar-new-chat"');
    expect(out).toContain("New task</span>");
    expect(out).not.toContain("Project settings:");
  });

  it("uses one primary conversation entry in agents mode and omits the duplicate empty-state create action", () => {
    const out = html({ newLabel: "New conversation", allowEmptyCreate: false });
    expect(out.match(/New conversation/g)).toHaveLength(1);
    expect(out).not.toContain("Start your first chat");
  });

  it("puts the places menu first in the chat list's scroller, where a phone scrolls it away with the list", () => {
    const out = html({ conversations: [chat("a")], onSearch: () => {} });
    const scroller = out.indexOf('class="task-chat-scroll"');
    const navigation = out.indexOf('id="chats-navigation"');
    const content = out.indexOf('class="task-chat-content"');
    expect(scroller).toBeGreaterThan(0);
    expect(navigation).toBeGreaterThan(scroller);
    expect(content).toBeGreaterThan(navigation);
    // Nothing between the scroller and the menu, and no state on the menu:
    // it is not brought back over the rows by the direction of a scroll.
    expect(out).toContain('<div class="task-chat-scroll"><div id="chats-navigation" class="sidebar-toolbar">');
  });

  it("never floats the places menu over the rows: no sheet pins it or hides it by scroll direction", () => {
    for (const sheet of [stylesCss, mobileSidebarCss]) {
      expect(sheet).not.toMatch(/sidebar-toolbar[^{]*\.is-(floating|hidden)/);
      for (const rule of sheet.match(/[^{}]*sidebar-toolbar[^{}]*\{[^}]*\}/g) ?? []) {
        expect(rule).not.toMatch(/position:\s*(sticky|fixed)/);
      }
    }
  });

  it("has no search field, no Chats menu and no footer: they moved to pages", () => {
    const out = html({ onSearch: () => {}, onShowDeleted: () => {}, deletedCount: 2 });
    expect(out).not.toContain("<input");
    expect(out).not.toContain('aria-label="Chat list actions"');
    expect(out).not.toContain("New project");
    expect(out).not.toContain("Shelved projects");
    expect(out).not.toContain("Feedback inbox");
    expect(out).not.toContain("sidebar-slot");
    expect(out).toContain("Search chats</span>");
  });

  it("lists New task, Search chats, Projects, Agents, Pull requests and Settings in that order", () => {
    const out = html({ onSearch: () => {}, onSettings: () => {}, onAgents: () => {}, onProjects: () => {}, onPullRequests: () => {}, activeView: "search" });
    const places = out.indexOf('class="sidebar-places"');
    const list = out.slice(places, out.indexOf("</ul>", places));
    const order = ["New task</span>", "Search chats</span>", "Projects</span>", "Agents</span>", "Pull requests</span>", "Settings</span>"]
      .map((label) => list.indexOf(label));
    expect(order.every((at) => at > 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
    expect(list.match(/aria-current="page"/g)).toHaveLength(1);
    expect(list.slice(list.indexOf('aria-current="page"'))).toContain("Search chats</span>");
  });

  it("leaves Agents out when agents mode is off, and keeps Pull requests right before Settings", () => {
    const out = html({ onSettings: () => {}, onProjects: () => {}, onPullRequests: () => {}, activeView: "pulls" });
    expect(out).toContain("Settings</span>");
    expect(out).toContain("Projects</span>");
    expect(out).not.toContain("Agents</span>");
    const places = out.indexOf('class="sidebar-places"');
    const list = out.slice(places, out.indexOf("</ul>", places));
    const items = list.split(/<li(?: [^>]*)?>/).slice(1);
    expect(items.at(-2)).toContain("Pull requests</span>");
    expect(items.at(-1)).toContain("Settings</span>");
    expect(list.match(/aria-current="page"/g)).toHaveLength(1);
    expect(items.at(-2)).toContain('aria-current="page"');
  });

  it("pairs Settings with one appearance switch in the responsive places row", () => {
    const out = html({ onSettings: () => {} });
    const places = out.slice(out.indexOf('class="sidebar-places"'), out.indexOf("</ul>"));
    expect(places).toContain('class="sidebar-settings"');
    expect(places).toContain('class="sidebar-appearance-row"');
    expect(places).toContain("Settings</span>");
    expect(out.match(/role="switch" aria-label="Dark mode"/g)).toHaveLength(1);
    expect(out.match(/Settings<\/span>/g)).toHaveLength(1);
  });

  it("groups pinned chats above recent chats without duplicating either row", () => {
    const out = html({ conversations: [chat("recent"), { ...chat("saved"), pinned: true }] });
    expect(out).toContain('aria-labelledby="sidebar-pinned-heading"');
    expect(out).toContain('aria-labelledby="sidebar-recent-heading"');
    expect(out.indexOf('class="sidebar-section-heading">Pinned')).toBeLessThan(out.indexOf('class="chat-title">Task saved'));
    expect(out.indexOf('class="chat-title">Task saved')).toBeLessThan(out.indexOf('class="sidebar-section-heading">Recent'));
    expect(out.indexOf('class="sidebar-section-heading">Recent')).toBeLessThan(out.indexOf('class="chat-title">Task recent'));
    expect(out.match(/class="chat-title">Task saved/g)).toHaveLength(1);
    expect(out.match(/class="chat-title">Task recent/g)).toHaveLength(1);
  });

  it("never lists a pinned worker, and its main chat keeps its place", () => {
    const out = html({
      conversations: [chat("other"), chat("master"), { ...chat("worker"), pinned: true }],
      chatParents: new Map([["worker", "master"]]),
    });
    expect(out).not.toContain("Task worker");
    // The worker's pin does not drag its main chat into Pinned either.
    expect(out).not.toContain('aria-labelledby="sidebar-pinned-heading"');
    expect(out).toContain('class="chat-title">Task master</span>');
  });

  it("shows working state in the response row", () => {
    const out = html({ conversations: [chat("a")], running: new Set(["a"]), busy: new Set(["a"]) });
    expect(out).toContain('class="chat is-live is-busy"');
    expect(out).toContain('class="chat-snippet">Working…</span>');
    expect(out).toContain('aria-label="Task a, octiq-flow, working"');
  });

  it("draws no working mark on a chat that waits on the person, whatever its turn says", () => {
    // Parked on a card: a turn is on record and nothing is being worked on.
    const out = html({
      conversations: [chat("a"), chat("b")], running: new Set(["a", "b"]), busy: new Set(["a", "b"]),
      waiting: new Map([["a", "answer"]]),
    });
    expect(out).toContain('aria-label="Task a, octiq-flow, session running"');
    expect(out).not.toContain('aria-label="Task a, octiq-flow, working"');
    // The session is still up, and the chat beside it is still working.
    expect(out.match(/class="chat is-live is-busy"/g)).toHaveLength(1);
    expect(out).toContain('aria-label="Task b, octiq-flow, working"');
    expect(out.match(/class="chat-snippet">Working…<\/span>/g)).toHaveLength(1);
  });

  it("runs the logo ring on the one main chat whose tasks are working, pinned or not", () => {
    const ledger = (state: "executing" | "queued", taskStatus: "running" | "completed" = "running"): OrchestrationSnapshot => ({
      runs: [{ id: "run", coordinatorChatKey: "chat:lead", objective: "Ship", workspaceId: "p1", rootPath: "/r", status: "running", maxConcurrent: 2, createdAt: 1, updatedAt: 1 }],
      tasks: [{ id: "t", runId: "run", title: "Build", spec: "", dependsOn: [], status: taskStatus, activeAttemptId: "att", createdAt: 1, updatedAt: 1,
        destination: { projectId: "p1", projectName: "octiq-flow", repository: "/work/p1" } }],
      attempts: [{ id: "att", runId: "run", taskId: "t", number: 1, workerChatKey: "chat:orch-t", agent: "claude", access: "auto",
        status: "running", execution: { state, retryCount: 0 }, cwd: "/w", branch: "b", isWorktree: true, filesModified: [], createdAt: 1, updatedAt: 1 }],
      gates: [], messages: [],
    });
    const conversations = [chat("lead"), chat("neighbour"), { ...chat("pinned-lead"), pinned: true }];
    // The row's own opening tag, up to its title.
    const rowOf = (out: string, id: string) => {
      const title = out.indexOf(`class="chat-title">Task ${id}</span>`);
      return out.slice(Math.max(out.lastIndexOf('<div class="chat ', title), out.lastIndexOf('<div class="chat"', title)), title);
    };

    const working = html({ conversations, orchestration: ledger("executing") });
    expect(rowOf(working, "lead")).toContain("is-tasks-running");
    expect(working).toContain('aria-label="Task lead, octiq-flow, 1 task, 1 task running"');
    // The logo stays the project's own under the ring.
    const leadBadge = working.slice(working.indexOf('aria-label="Mark done: Task lead"'));
    expect(leadBadge.slice(0, leadBadge.indexOf("chat-badge-ring"))).toContain('project-avatar-text">OF</span>');
    // Same project, no runs of its own: still.
    expect(rowOf(working, "neighbour")).not.toContain("is-tasks-running");
    // The chat's own turn keeps its own marks; the task only adds the ring.
    expect(rowOf(working, "lead")).not.toContain("is-busy");

    for (const idle of [ledger("queued"), ledger("executing", "completed")]) {
      expect(html({ conversations, orchestration: idle })).not.toContain("is-tasks-running");
    }
    // A worker parked on an action classified by the current pending-action
    // system is waiting on you, not working.
    const permission: PendingAction = {
      key: "permission:p", kind: "permission", rowId: "lead", openChatId: "lead",
      surface: "chat", runId: "run", taskId: "t",
    };
    expect(html({ conversations, orchestration: ledger("executing") }, {
      ...NO_PENDING_ACTIONS,
      forTask: (taskId) => taskId === "t" ? [permission] : [],
      held: pendingByTask([permission]),
    })).not.toContain("is-tasks-running");

    const pinned = { ...ledger("executing"), runs: [{ ...ledger("executing").runs[0], coordinatorChatKey: "chat:pinned-lead" }] };
    const out = html({ conversations, orchestration: pinned });
    expect(out.indexOf("is-tasks-running")).toBeGreaterThan(out.indexOf('class="sidebar-section-heading">Pinned'));
    expect(out.indexOf("is-tasks-running")).toBeLessThan(out.indexOf('class="sidebar-section-heading">Recent'));
  });

  it("keeps a streaming response visible while the task is working", () => {
    const out = html({
      conversations: [chat("a", "p1", [message("a1", "assistant", "I am checking the routes now.")])],
      running: new Set(["a"]),
      busy: new Set(["a"]),
    });
    expect(out).toContain('class="chat-snippet">I am checking the routes now.</span>');
  });

  it("keeps pin, rename, delete, and resize actions", () => {
    const out = html({ conversations: [{ ...chat("a"), pinned: true }], onResize: () => {} });
    expect(out).toContain('class="chat-badge-pin"');
    expect(out).toContain('aria-label="Task a, octiq-flow, pinned"');
    expect(out).toContain('aria-label="Actions for Task a"');
    expect(out).toContain('aria-label="Resize the chat column"');
  });

  it("keeps a deleting row in place with its undo countdown", () => {
    const out = html({ conversations: [chat("a")], deleting: new Set(["a"]), deleteMs: 4200 });
    expect(out).toContain("chat is-going");
    expect(out).toContain("Deleting…");
    expect(out).toContain("4200ms");
  });

  it("keeps run workers out of every view, by identity rather than title", () => {
    const parents = new Map([["legacy-worker", "master"], ["worker", "master"]]);
    const conversations = [
      chat("master"), chat("other"),
      { ...chat("worker"), title: "Refactor the router" }, // mapped by the ledger; its title says nothing
      chat("legacy-worker"), // mapped, no reserved prefix
      chat("orch-loading"), // ledger not loaded yet: the reserved prefix alone
      { ...chat("orch-done"), doneAt: 5 },
      chat("Worker: a person's chat"), // a title-like id is NOT a worker
    ];
    for (const over of [
      {}, // Active
      { currentConversation: "worker" }, // the worker on screen is still not a row
      { currentConversation: "orch-loading" },
    ]) {
      const out = html({ conversations, chatParents: parents, ...over });
      expect(out).not.toContain("Refactor the router");
      expect(out).not.toContain("Task legacy-worker");
      expect(out).not.toContain("Task orch-");
      expect(out).toContain("Task Worker: a person&#x27;s chat");
      expect(out).toContain('class="chat-title">Task master</span>');
      expect(out).not.toContain('class="chat-children-toggle"');
    }
    // Before the ledger has loaded, the reserved prefix still keeps workers out.
    const loading = html({ conversations, chatParents: new Map() });
    expect(loading).not.toContain("Task orch-");
    expect(loading).toContain('class="chat-title">Task master</span>');
  });

  it("does not list a worker whose main chat is filtered away", () => {
    // master ticked off, Recent on Active: neither row, and no orphan either.
    const out = html({
      conversations: [{ ...chat("master"), doneAt: 5, updatedAt: 1 }, { ...chat("worker"), updatedAt: 9 }, chat("other")],
      chatParents: new Map([["worker", "master"]]),
    });
    expect(out).not.toContain("Task worker");
    expect(out).toContain('class="chat-title">Task other</span>');
  });

  describe("the unread mark", () => {
    it("flags a chat with activity since it was last read", () => {
      const out = html({
        conversations: [{ ...chat("a"), createdAt: 1, updatedAt: 200, readAt: 100 }],
      });
      expect(out).toContain('class="chat is-unread"');
      expect(out).toContain('class="chat-unread-dot"');
      expect(out).toContain('aria-label="Unread, Task a, octiq-flow"');
    });

    it("says nothing about a chat already caught up", () => {
      const out = html({
        conversations: [{ ...chat("a"), createdAt: 1, updatedAt: 200, readAt: 200 }],
      });
      expect(out).not.toContain("is-unread");
      expect(out).not.toContain("chat-unread-dot");
      expect(out).toContain('aria-label="Task a, octiq-flow"');
    });

    it("never flags the chat currently open, however stale its own read mark", () => {
      const out = html({
        conversations: [{ ...chat("a"), createdAt: 1, updatedAt: 200 }],
        currentConversation: "a",
      });
      expect(out).not.toContain("is-unread");
      expect(out).not.toContain("chat-unread-dot");
    });
  });

  describe("ticking a chat off", () => {
    const ticked = (id: string, doneAt: number) => ({ ...chat(id), updatedAt: 100, doneAt });

    it("offers a tick and puts the view picker beside the Recent heading", () => {
      const out = html({ conversations: [chat("a")] });
      expect(out).toContain('aria-label="Mark done: Task a"');
      expect(out).toContain('title="Double-click or double-tap to mark done"');
      expect(out).toContain('aria-description="Double-click or double-tap. With a keyboard, press Enter or Space."');
      expect(out).not.toContain('class="sidebar-filter"');
      const head = out.slice(out.indexOf('class="sidebar-section-head"'), out.indexOf('class="chat-list task-chat-list"'));
      expect(head).toContain('class="sidebar-section-heading">Recent</h2>');
      expect(head).toContain('aria-label="Show chats: Active"');
      expect(head).toContain('aria-haspopup="menu"');
      expect(head).toContain('aria-expanded="false"');
      expect(head).toContain("<span>Active</span>");
    });

    it("hides a ticked chat and keeps the picker that brings it back", () => {
      const out = html({ conversations: [chat("a"), ticked("b", 500)] });
      expect(out).toContain('class="chat-title">Task a</span>');
      expect(out).not.toContain("Task b");
      expect(out).toContain('aria-label="Show chats: Active"');
    });

    it("keeps pinned chats in their own section above the picker", () => {
      const out = html({ conversations: [{ ...chat("a"), pinned: true }, chat("c"), ticked("b", 500)] });
      expect(out.indexOf('class="sidebar-section-heading">Pinned')).toBeLessThan(out.indexOf('class="chat-title">Task a'));
      expect(out.indexOf('class="chat-title">Task a')).toBeLessThan(out.indexOf('aria-label="Show chats: Active"'));
      expect(out.indexOf('aria-label="Show chats: Active"')).toBeLessThan(out.indexOf('class="chat-title">Task c'));
    });

    it("keeps the Recent heading and its picker when only pinned chats are listed", () => {
      const out = html({ conversations: [{ ...chat("a"), pinned: true }] });
      expect(out).toContain('class="sidebar-section-heading">Pinned');
      expect(out).toContain('class="sidebar-section-heading">Recent');
      expect(out).toContain('aria-label="Show chats: Active"');
    });

    it("keeps the chat being read listed, ticked and ready to be taken back", () => {
      // Which chats each filter shows is `chatFilterList`'s own test; what
      // matters here is that ticking the row you are IN does not pull it out
      // from under you, and leaves the way back on screen.
      const out = html({ conversations: [ticked("b", 500)], currentConversation: "b" });
      expect(out).toContain("Task b");
      expect(out).toContain("is-done");
      expect(out).toContain('aria-label="Mark not done: Task b"');
      expect(out).toContain('title="Double-click or double-tap to mark not done"');
      expect(out).toContain('aria-pressed="true"');
    });

    it("un-ticks a chat that has been written to since", () => {
      // Nothing cleared `doneAt`; the message that moved `updatedAt` past it
      // did the work (see lib/chatFilter).
      const out = html({ conversations: [{ ...chat("a"), updatedAt: 900, doneAt: 500 }] });
      expect(out).toContain("Task a");
      expect(out).not.toContain("is-done");
      expect(out).toContain('aria-label="Show chats: Active"');
    });

    it("says a filter emptied the list rather than offering a first chat", () => {
      const out = html({ conversations: [ticked("b", 500)] });
      expect(out).toContain("Every chat is ticked off.");
      expect(out).not.toContain("Start your first chat");
    });

    it("keeps a pinned chat listed under Pinned whatever Recent is showing", () => {
      // Pins are not a view. A pinned chat that is also ticked off stays in
      // Pinned under Active, and a pinned active chat stays there under Done.
      const ticked = (id: string) => ({ ...chat(id), updatedAt: 100, doneAt: 500 });
      const underActive = html({ conversations: [{ ...ticked("kept"), pinned: true }, chat("open")] });
      expect(underActive).toContain('class="chat-title">Task kept</span>');
      expect(underActive.indexOf('class="chat-title">Task kept')).toBeLessThan(underActive.indexOf('class="sidebar-section-heading">Recent'));
      expect(underActive.match(/class="chat-title">Task kept/g)).toHaveLength(1);
    });

    describe("with a saved Recent view", () => {
      afterEach(() => { vi.unstubAllGlobals(); });
      const savedView = (view: string) => {
        const store = new Map([["octiq.chat.filter", view]]);
        vi.stubGlobal("localStorage", {
          getItem: (key: string) => store.get(key) ?? null,
          setItem: (key: string, value: string) => { store.set(key, value); },
          removeItem: (key: string) => { store.delete(key); },
        });
      };

      it("keeps a pinned active chat under Pinned while Recent shows Done", () => {
        savedView("done");
        const out = html({ conversations: [{ ...chat("saved"), pinned: true }, ticked("finished", 500), chat("open")] });
        expect(out).toContain('aria-label="Show chats: Done"');
        expect(out.indexOf('class="chat-title">Task saved')).toBeLessThan(out.indexOf('class="sidebar-section-heading">Recent'));
        expect(out.indexOf('class="sidebar-section-heading">Recent')).toBeLessThan(out.indexOf('class="chat-title">Task finished'));
        expect(out).not.toContain("Task open");
      });

      it("reads the retired Pinned view back as Active", () => {
        savedView("pinned");
        const out = html({ conversations: [chat("open")] });
        expect(out).toContain('aria-label="Show chats: Active"');
        expect(out).toContain('class="chat-title">Task open</span>');
      });
    });

    it("says Recent is empty because every active chat is pinned, not that there are no chats", () => {
      const out = html({ conversations: [{ ...chat("a"), pinned: true }] });
      expect(out).toContain("Every active chat is pinned.");
      expect(out).not.toContain("Start your first chat");
    });

    it("keeps the picker on screen when the view is empty", () => {
      const out = html({ conversations: [ticked("b", 500)] });
      expect(out.indexOf('aria-label="Show chats: Active"')).toBeLessThan(out.indexOf("Every chat is ticked off."));
    });
  });
});

const workerConversation = (id: string): Conversation => ({ id, projectId: "project", title: `Worker ${id}`, createdAt: 1, updatedAt: 1, messages: [] });
const workerChats = [workerConversation("main"), workerConversation("w-auth"), workerConversation("w-reader"), workerConversation("w-export")];

describe("Sidebar with a run's workers", () => {
  it("leaves a run's tasks to the run column and keeps one summary row in the chat list", () => {
    // The task list opens beside the chat list, so the sidebar no longer
    // carries a second copy of it: one row for the main chat, with the run's
    // one-line summary, and no worker transcripts or task rows under it.
    const snapshot = taskBoardFixture();
    const out = renderToStaticMarkup(<Sidebar orchestration={snapshot} projects={[]} shelved={[]}
      conversations={workerChats} chatParents={workerChatParents(snapshot)} currentConversation={null} running={new Set()} busy={new Set()}
      onPickConversation={() => {}} onNewChat={() => {}} onDelete={() => {}} onPin={() => {}} onToggleDone={() => {}} onRename={() => {}}
      />);
    expect(out.match(/class="chat-title"/g)).toHaveLength(1);
    expect(out).not.toContain('class="agent-task');
    expect(out).not.toContain("chat-children-toggle");
    expect(out).toContain('class="chat-workflow-status"');
    expect(out).not.toContain("is-worker-on");
  });
  it("outlines the main chat while one of its workers is open", () => {
    const snapshot = taskBoardFixture();
    const out = renderToStaticMarkup(<Sidebar orchestration={snapshot} projects={[]} shelved={[]}
      conversations={workerChats} chatParents={workerChatParents(snapshot)} currentConversation="w-reader" running={new Set()} busy={new Set()}
      onPickConversation={() => {}} onNewChat={() => {}} onDelete={() => {}} onPin={() => {}} onToggleDone={() => {}} onRename={() => {}}
      />);
    expect(out.match(/class="chat-title"/g)).toHaveLength(1);
    expect(out).toContain("is-worker-on");
  });
});
