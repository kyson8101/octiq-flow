import { describe, expect, it } from "vitest";
import { chatFolders, MOST_FOLDERS, shortBranch, worktreeBranches } from "./chatBranches";

const chat = (id: string, cwd: string | undefined, updatedAt = 1, more = {}) => ({ id, cwd, updatedAt, ...more });
const status = (path: string, repo_root: string, branch: string, is_repo = true) => ({ path, repo_root, branch, is_repo });

describe("chatFolders", () => {
  it("asks once per folder, and not for a worker, a done chat or a project's own checkout", () => {
    expect(chatFolders([
      chat("a", "/trees/a", 1), chat("b", "/trees/b", 5), chat("b2", "/trees/b", 4), chat("home", "/repo/"), chat("none", undefined),
      chat("done", "/trees/done", 9, { doneAt: 3 }), chat("orch-1", "/trees/w", 9), chat("child", "/trees/c", 9),
    ], ["/repo"], new Map([["child", "a"]]))).toEqual(["/trees/b", "/trees/a"]);
  });

  it("asks for the newest chats' folders up to the limit", () => {
    const many = Array.from({ length: MOST_FOLDERS + 1 }, (_, i) => chat(`c${i}`, `/trees/${i}`, i));
    const asked = chatFolders(many, [], new Map());
    expect(asked).toHaveLength(MOST_FOLDERS);
    expect(asked).not.toContain("/trees/0");
  });
});

describe("worktreeBranches", () => {
  it("names a chat's own worktree, even one kept inside the project's folder", () => {
    expect(worktreeBranches([status("/trees/a/web", "/trees/a", "fix/a"), status("/repo/.trees/b", "/repo/.trees/b", "fix/b")], ["/repo"]))
      .toEqual({ "/trees/a/web": "fix/a", "/repo/.trees/b": "fix/b" });
  });

  it("leaves the project's checkout to its heading, from any folder in it and on Windows", () => {
    expect(worktreeBranches([status("/repo/docs", "/repo", "develop")], ["/repo/web"])).toEqual({});
    expect(worktreeBranches([status("C:\\repo\\docs", "C:/repo", "develop")], ["C:\\repo"])).toEqual({});
  });

  it("says nothing of a removed folder or a detached head", () => {
    expect(worktreeBranches([status("/trees/gone", "", "", false), status("/trees/d", "/trees/d", "")], ["/repo"])).toEqual({});
  });
});

describe("shortBranch", () => {
  it("drops only OctiqFlow's own prefix", () => {
    expect(shortBranch("octiq/agent-1")).toBe("agent-1");
    expect(shortBranch("feature/octiq/x")).toBe("feature/octiq/x");
    expect(shortBranch("octiq/")).toBe("octiq/");
  });
});
