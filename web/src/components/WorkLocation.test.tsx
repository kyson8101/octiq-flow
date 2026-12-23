import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { WorkLocation } from "./WorkLocation";

describe("WorkLocation", () => {
  const place = (extra: Partial<Parameters<typeof WorkLocation>[0]>) => renderToStaticMarkup(
    <WorkLocation projects={[{ id: "p1", name: "OctiqFlow", primary_path: "/code/flow" }, { id: "g", name: "General" }]}
      projectId={null} onProject={() => undefined} branch="" onBranch={() => undefined}
      newWorktree={false} onNewWorktree={() => undefined} {...extra} />,
  );

  it("selects nothing, General included, until the person chooses", () => {
    const html = place({ chosen: false });
    expect(html).toContain('<option value="" disabled="" selected="">Choose a project</option>');
    expect(html).toContain('<option value="@open">General (no project)</option>');
    expect(html).not.toContain("work-location-ask");
    // A held send says why.
    expect(place({ chosen: false, asked: true })).toContain("Choose where this chat works first.");
    expect(place({ chosen: false, asked: true })).toContain('aria-invalid="true"');
  });

  it("offers all projects with the head, and no open place to an agent of one project", () => {
    expect(place({ chosen: false, openPlace: "all" })).toContain(">All projects</option>");
    expect(place({ projectId: "p1", openPlace: null })).not.toContain("@open");
    expect(place({ projectId: "p1" })).toContain('title="/code/flow"');
  });

  it("shows a chosen General with Git controls unavailable", () => {
    const html = renderToStaticMarkup(
      <WorkLocation
        projects={[{ id: "p1", name: "OctiqFlow" }]}
        projectId={null}
        onProject={() => undefined}
        branch=""
        onBranch={() => undefined}
        newWorktree={false}
        onNewWorktree={() => undefined}
      />,
    );

    expect(html).toContain('<option value="@open" selected="">General (no project)</option>');
    expect(html).toContain("No Git repository");
    expect(html).toContain("New worktree");
  });

  it("shows the selected base branch and new-worktree choice", () => {
    const html = renderToStaticMarkup(
      <WorkLocation
        projects={[{ id: "p1", name: "OctiqFlow" }]}
        projectId="p1"
        onProject={() => undefined}
        branch="octiq/project-picker-chat-123"
        branches={{
          isRepo: true,
          current: "octiq/project-picker-chat-123",
          branches: ["octiq/project-picker-chat-123", "v2"],
          isWorktree: true,
        }}
        onBranch={() => undefined}
        newWorktree
        onNewWorktree={() => undefined}
      />,
    );

    expect(html).toContain("octiq/project-picker-chat-123");
    expect(html).toContain('aria-label="Base branch"');
    expect(html).toContain('type="checkbox" checked=""');
    expect(html).not.toContain("Work location locked");
  });
});
