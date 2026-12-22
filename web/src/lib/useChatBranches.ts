import { useEffect, useMemo, useRef, useState } from "react";
import { bridge, type ConnectionState } from "./bridge";
import { chatFolders, worktreeBranches, type Listed } from "./chatBranches";
import type { WorkspaceGitStatus } from "./workspaceContext";
import { recall, remember } from "./remember";
import { singleFlight } from "./singleFlight";

const KEY = "octiq.chat.branches";
/** A branch seldom changes under a chat, while git reports every saved file. */
const REREAD_MS = 20_000;

function saved(): Record<string, string> {
  try {
    const value: unknown = JSON.parse(recall(KEY) ?? "{}");
    return value && typeof value === "object" && !Array.isArray(value)
      ? Object.fromEntries(Object.entries(value).filter(([, branch]) => typeof branch === "string")) : {};
  } catch {
    return {};
  }
}

/** Remembered, so a reload draws the branches with the rows and not after. */
export function useChatBranches(conn: ConnectionState, chats: readonly Listed[], projectPaths: readonly string[], parents: ReadonlyMap<string, string>): Record<string, string> {
  const [branches, setBranches] = useState(saved);
  const key = useMemo(() => JSON.stringify([chatFolders(chats, projectPaths, parents), projectPaths]), [chats, projectPaths, parents]);
  const readAt = useRef(0);
  useEffect(() => {
    const [paths, projects] = JSON.parse(key) as [string[], string[]];
    if (conn !== "open" || !paths.length || !projects.length) return;
    let live = true;
    let later: ReturnType<typeof setTimeout> | undefined;
    const read = singleFlight(async () => {
      readAt.current = Date.now();
      // An answer that fails leaves the last one standing.
      const statuses = await bridge.invoke<WorkspaceGitStatus[]>("git_status_summary", { paths }).catch(() => null);
      if (!live || !statuses) return;
      const next = worktreeBranches(statuses, projects);
      setBranches((before) => JSON.stringify(before) === JSON.stringify(next) ? before : next);
      remember(KEY, JSON.stringify(next));
    });
    const soon = () => {
      if (later) return;
      later = setTimeout(() => { later = undefined; void read(); }, Math.max(0, readAt.current + REREAD_MS - Date.now()));
    };
    void read();
    window.addEventListener("focus", soon);
    const off = bridge.on("git-status-changed", soon);
    return () => { live = false; clearTimeout(later); window.removeEventListener("focus", soon); off(); };
  }, [conn, key]);
  return branches;
}
