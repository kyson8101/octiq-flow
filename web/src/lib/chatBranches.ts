// The branch a chat row names: the one its own worktree has checked out.
//
// A chat has at most one worktree, so it has at most one branch of its own. A
// chat that works in the project's checkout has none: the project's heading
// names that branch once for all of them. Read by `lib/useChatBranches`.
import type { WorkspaceGitStatus } from "./workspaceContext";
import { isWorkerChat } from "./orchestration";

/** The most folders asked about, newest chats first: each costs a git read. */
export const MOST_FOLDERS = 40;

export type Listed = { id: string; cwd?: string; updatedAt: number; doneAt?: number | null };

const plain = (path: string) => path.replace(/\\/g, "/").replace(/\/+$/, "");

/** The folders to ask about: open chats' own, never a worker's (it shares its
 *  chat's folder) and never one that is a project's checkout by name. */
export function chatFolders(chats: readonly Listed[], projectPaths: readonly string[], parents: ReadonlyMap<string, string>): string[] {
  const projects = new Set(projectPaths.map(plain));
  const folders = [...chats].filter((chat) => chat.cwd && !chat.doneAt && !isWorkerChat(chat.id, parents) && !projects.has(plain(chat.cwd)))
    .sort((a, b) => b.updatedAt - a.updatedAt).map((chat) => chat.cwd!);
  return [...new Set(folders)].slice(0, MOST_FOLDERS);
}

/** Folder to branch, for the folders that are a worktree of their own. One
 *  inside a project's checkout is not, wherever in it the chat was started. */
export function worktreeBranches(statuses: readonly WorkspaceGitStatus[], projectPaths: readonly string[]): Record<string, string> {
  const projects = projectPaths.map(plain);
  const branches: Record<string, string> = {};
  for (const { path, repo_root, branch, is_repo } of statuses) {
    const root = plain(repo_root);
    if (!is_repo || !branch || !root || projects.some((project) => project === root || project.startsWith(`${root}/`))) continue;
    branches[path] = branch;
  }
  return branches;
}

/** How a row writes it: without the prefix OctiqFlow gives every branch it
 *  makes, which would be the same word on each of them. */
export function shortBranch(branch: string): string {
  return branch.replace(/^octiq\/(?=.)/, "");
}
