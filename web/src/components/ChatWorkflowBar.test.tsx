import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ChatWorkflowBar, TasksButton } from "./ChatWorkflowBar";
import { EMPTY_ORCHESTRATION } from "../lib/orchestration";

describe("ChatWorkflowBar", () => {
  it("keeps the selected run title above task and chat navigation in a worker chat", () => {
    const run = { id: "run", coordinatorChatKey: "chat:main", objective: "Ship the unified workspace", status: "running" as const, workspaceId: "project", rootPath: "/repo", createdAt: 1, updatedAt: 1, maxConcurrent: 2 };
    const html = renderToStaticMarkup(<ChatWorkflowBar unified worker selectedRun={run}
      snapshot={{ ...EMPTY_ORCHESTRATION, runs: [run] }} orchestrated view="chat" onView={() => {}} />);
    // No chat name to hand: the objective stands in, with nothing behind it.
    expect(html).toContain('<h1 class="workflow-title" title="Ship the unified workspace">Ship the unified workspace</h1>');
    expect(html).toMatch(/<button[^>]+workflow-title-toggle[^>]+hidden=""[^>]+aria-expanded="false"/);
    expect(html).toContain('aria-pressed="false">Tasks');
    expect(html).toContain('aria-pressed="true">Chat');
    expect(html).not.toContain('aria-label="Execution mode"');
    expect(html.indexOf("Ship the unified workspace")).toBeLessThan(html.indexOf('aria-label="Conversation view"'));
  });

  it("is titled by the chat's name, and keeps the mission's brief behind the arrow", () => {
    const run = { id: "run", coordinatorChatKey: "chat:main", objective: "Scheduled turns v1: an agent can schedule a one-shot turn.", status: "running" as const, workspaceId: "project", rootPath: "/repo", createdAt: 1, updatedAt: 1, maxConcurrent: 2 };
    const bar = (over: object) => renderToStaticMarkup(<ChatWorkflowBar unified selectedRun={run} chatTitle="Agent scheduling"
      snapshot={{ ...EMPTY_ORCHESTRATION, runs: [run] }} orchestrated view="chat" onView={() => {}} {...over} />);
    const html = bar({});
    expect(html).toContain(">Agent scheduling</h1>");
    expect(html).not.toContain("Scheduled turns v1");
    expect(html).toMatch(/<button type="button" class="workflow-title-toggle" aria-expanded="false" aria-controls="[^"]+" aria-label="Show the mission brief"/);
    // The name is known before the ledger is, so the line is not held blank.
    expect(bar({ selectedRun: null, held: true })).toContain(">Agent scheduling</h1>");
  });

  it("offers a full-width task chat the way back beside its main chat, next to Back", () => {
    const run = { id: "run", coordinatorChatKey: "chat:main", objective: "Ship it", status: "running" as const, workspaceId: "project", rootPath: "/repo", createdAt: 1, updatedAt: 1, maxConcurrent: 2 };
    const html = renderToStaticMarkup(<ChatWorkflowBar unified worker selectedRun={run} snapshot={{ ...EMPTY_ORCHESTRATION, runs: [run] }}
      orchestrated view="chat" onView={() => {}} onBackToMain={() => {}} onOpenBeside={() => {}} besideTitle="Build the roster" />);
    expect(html).toContain('aria-label="Back to main chat"');
    expect(html).toMatch(/<button type="button" class="open-beside is-bar" aria-label="Open beside main: Build the roster" title="Open beside main"[^>]*>/);
    expect(html.indexOf("Back to main chat")).toBeLessThan(html.indexOf("Open beside main"));
    expect(html).not.toContain("read-only-badge");
    const readOnly = renderToStaticMarkup(<ChatWorkflowBar unified worker readOnly selectedRun={run} snapshot={{ ...EMPTY_ORCHESTRATION, runs: [run] }}
      orchestrated view="chat" onView={() => {}} />);
    // A task chat's line says it is read-only, right after its title.
    expect(readOnly).toMatch(/Ship it<\/h1>[\s\S]*<span class="read-only-badge workflow-read-only" role="note" aria-label="Read-only. Send instructions in the main chat."/);
    const without = renderToStaticMarkup(<ChatWorkflowBar unified worker selectedRun={run} snapshot={{ ...EMPTY_ORCHESTRATION, runs: [run] }}
      orchestrated view="chat" onView={() => {}} />);
    expect(without).not.toContain("Open beside main");
  });

  it("shows the selected historical run title without duplicating status from task details", () => {
    const run = { id: "history", coordinatorChatKey: "chat:main", objective: "Earlier work", status: "completed" as const, workspaceId: "project", rootPath: "/repo", createdAt: 1, updatedAt: 1, maxConcurrent: 2 };
    const html = renderToStaticMarkup(<ChatWorkflowBar unified selectedRun={run}
      snapshot={{ ...EMPTY_ORCHESTRATION, runs: [{ ...run, id: "active", objective: "Current work", status: "running" }, run] }}
      orchestrated view="chat" onView={() => {}} />);
    expect(html).toContain("Earlier work");
    expect(html).not.toContain("Completed · 0/0");
    expect(html).not.toContain("Current work");
  });
  it("draws nothing over a chat with no run: there is no execution mode to pick", () => {
    const html = renderToStaticMarkup(<ChatWorkflowBar snapshot={EMPTY_ORCHESTRATION} orchestrated={false} view="chat" onView={() => {}} />);
    expect(html).toBe("");
  });
  it("offers Tasks and Chat once the person opens the run surface, still without a mode picker", () => {
    const html = renderToStaticMarkup(<ChatWorkflowBar snapshot={EMPTY_ORCHESTRATION} orchestrated view="run" onView={() => {}} />);
    expect(html).toContain('aria-label="Conversation view"');
    expect(html).not.toContain("<select");
    expect(html).not.toContain("Execution");
  });
  it("does not let a view change silently end an active run and points approvals to Chat", () => {
    const snapshot = { ...EMPTY_ORCHESTRATION, runs: [{ id: "run", coordinatorChatKey: "chat:main", objective: "Fix", status: "running" as const, workspaceId: "project", rootPath: "/repo", createdAt: 1, updatedAt: 1, maxConcurrent: 2 }] };
    const html = renderToStaticMarkup(<ChatWorkflowBar snapshot={snapshot} orchestrated={false} view="run" pendingApprovals={2} onView={() => {}} />);
    expect(html).not.toContain("<select");
    expect(html).toContain('aria-pressed="true">Mission');
    expect(html).not.toContain("2 awaiting approval");
    expect(html).not.toContain("Open Run to pause dispatch or stop");
  });
  it("keeps the way back to a run in focus mode, and draws nothing without one", () => {
    const plain = renderToStaticMarkup(<ChatWorkflowBar focusMode snapshot={EMPTY_ORCHESTRATION} orchestrated={false} view="chat" onView={() => {}} />);
    expect(plain).toBe("");

    const snapshot = { ...EMPTY_ORCHESTRATION, runs: [{ id: "run", coordinatorChatKey: "chat:main", objective: "Fix", status: "running" as const, workspaceId: "project", rootPath: "/repo", createdAt: 1, updatedAt: 1, maxConcurrent: 2 }] };
    const running = renderToStaticMarkup(<ChatWorkflowBar focusMode snapshot={snapshot} orchestrated view="chat" onView={() => {}} />);
    expect(running).not.toContain('aria-label="Execution mode"');
    expect(running).not.toContain("Execution");
    expect(running).toContain('aria-label="Conversation view"');
    expect(running).not.toContain('class="chat-run-summary"');
  });
  it("drops the view tabs once both columns are on screen", () => {
    const snapshot = { ...EMPTY_ORCHESTRATION, runs: [{ id: "run", coordinatorChatKey: "chat:main", objective: "Fix", status: "running" as const, workspaceId: "project", rootPath: "/repo", createdAt: 1, updatedAt: 1, maxConcurrent: 2 }] };
    const html = renderToStaticMarkup(<ChatWorkflowBar split snapshot={snapshot} orchestrated view="chat" pendingApprovals={2} onView={() => {}} />);
    // Nothing to switch between, so no switch. Approval counts stay in the
    // run/task details instead of duplicating status in the navigation bar.
    expect(html).not.toContain('aria-label="Conversation view"');
    expect(html).not.toContain('aria-label="Execution mode"');
    expect(html).not.toContain("2 awaiting approval");
    expect(html).not.toContain('class="chat-run-summary"');
  });

  it("puts one compact worker return control beside the run title", () => {
    const run = { id: "run", coordinatorChatKey: "chat:main", objective: "Ship the unified workspace", status: "running" as const, workspaceId: "project", rootPath: "/repo", createdAt: 1, updatedAt: 1, maxConcurrent: 2 };
    const html = renderToStaticMarkup(<ChatWorkflowBar unified worker selectedRun={run}
      snapshot={{ ...EMPTY_ORCHESTRATION, runs: [run] }} orchestrated view="chat" onView={() => {}} onBackToMain={() => {}} />);
    expect(html).toMatch(/class="workflow-back-main"[^>]+aria-label="Back to main chat"/);
    expect(html.indexOf("workflow-back-main")).toBeLessThan(html.indexOf("Ship the unified workspace"));
    expect(html.match(/Back to main chat/g)).toHaveLength(2);
  });
});

describe("TasksButton", () => {
  it("hides the open column and carries its task count, with nothing owed on show", () => {
    const html = renderToStaticMarkup(<TasksButton tasks={4} decisions={2} open onToggle={() => {}} />);
    expect(html).toContain('aria-expanded="true"');
    expect(html).toContain('class="icon-btn tasks-toggle is-on"');
    expect(html).toContain('aria-label="Hide the task column — 4 tasks"');
    expect(html).toContain('<span class="tasks-toggle-count">4</span>');
    // The column is on screen and says what waits in it; the button does not repeat it.
    expect(html).not.toContain("tasks-toggle-owed");
  });

  it("says what waits for the person while the column is put away", () => {
    const html = renderToStaticMarkup(<TasksButton tasks={1} decisions={1} open={false} onToggle={() => {}} />);
    expect(html).toContain('aria-expanded="false"');
    expect(html).not.toContain("is-on");
    expect(html).toContain('aria-label="Show the task column — 1 task, 1 waiting for you"');
    expect(html).toContain('<span class="tasks-toggle-owed" aria-hidden="true">1</span>');
  });

  it("omits zero counts", () => {
    const html = renderToStaticMarkup(<TasksButton tasks={0} decisions={0} open={false} onToggle={() => {}} />);
    expect(html).toContain('aria-label="Show the task column"');
    expect(html).not.toContain("tasks-toggle-count");
    expect(html).not.toContain("tasks-toggle-owed");
  });
});

it("names unloaded history without calling it a new mission",()=>{
 const html=renderToStaticMarkup(<ChatWorkflowBar unified history snapshot={EMPTY_ORCHESTRATION} orchestrated view="chat" onView={()=>{}}/>);
 expect(html).toContain('>Missions</h1>');expect(html).not.toContain('New mission');
});
