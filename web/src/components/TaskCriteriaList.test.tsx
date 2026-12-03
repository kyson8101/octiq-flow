import { describe, expect, it, vi } from "vitest";
vi.mock("../lib/bridge", () => ({ bridge: { invoke: async () => [], on: () => () => {} } }));
import { renderToStaticMarkup } from "react-dom/server";
import type { OrchestrationAttempt, OrchestrationTask } from "../lib/orchestration";
import { TaskPlanCard } from "./TaskPlanCard";

const task: OrchestrationTask = {
  id: "t", runId: "r", title: "Badges", spec: "s", dependsOn: [], status: "completed", createdAt: 1, updatedAt: 1,
  card: { problem: "p", goal: "g", acceptance: ["Badges show", "Tests pass", "Docs say it"] },
};
const attempt = {
  id: "a1", runId: "r", taskId: "t", number: 1, workerChatKey: "chat:w", agent: "claude", access: "edits",
  status: "completed", cwd: "/code", branch: "", isWorktree: false, filesModified: [], createdAt: 1, updatedAt: 1,
  criteria: [
    { id: "A1", passes: true, evidence: "screenshot shows the badge" },
    { id: "A2", passes: false, evidence: "one test fails\nin chat.test.ts" },
  ],
} as OrchestrationAttempt;
const card = (from?: OrchestrationAttempt) =>
  renderToStaticMarkup(<TaskPlanCard task={task} run={{ workspaceId: "p", rootPath: "/code" }} attempt={from} />);

describe("a started task's acceptance criteria", () => {
  it("marks each line with its reported result and keeps the evidence shut", () => {
    const html = card(attempt);
    expect([...html.matchAll(/<li data-state="(\w+)">/g)].map((match) => match[1])).toEqual(["passed", "failed", "unreported"]);
    for (const line of task.card!.acceptance) expect(html).toContain(line);
    // Every word of evidence is inside a disclosure that is not open, under a
    // summary that says how much there is.
    expect(html).not.toMatch(/<details[^>]*\sopen/);
    const shut = [...html.matchAll(/<details[^>]*><summary>(.*?)<\/summary><p>(.*?)<\/p><\/details>/gs)];
    expect(shut.map((match) => match[1].replace(/<!-- -->/g, ""))).toEqual(["Evidence · 26 characters", "Evidence · 2 lines"]);
    const outside = html.replace(/<details.*?<\/details>/gs, "");
    expect(outside).not.toContain("screenshot shows the badge");
    expect(outside).not.toContain("one test fails");
  });

  it("stays the plain checklist until something is reported", () => {
    const html = card({ ...attempt, criteria: undefined });
    expect(html).toContain("<li>Tests pass</li>");
    expect(html).not.toContain("data-state=\"unreported\"");
    expect(html).not.toContain("<details");
  });
});
