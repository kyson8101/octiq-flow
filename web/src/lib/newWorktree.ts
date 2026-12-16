// Whether a new chat asks for its own worktree. It is the person's last choice
// for that project, and off until they have made one.
import { useCallback, useState } from "react";
import { recall, remember } from "./remember";

const key = (projectId: string) => `octiq.v2.newWorktree.${projectId}`;

/** The choice for this project, and the only way to change it. `null` (General,
 *  or no project picked) has nothing to choose. */
export function useNewWorktreeChoice(projectId: string | null): [boolean, (on: boolean) => void] {
  // Held for the page too, so a full store does not undo the press.
  const [pressed, setPressed] = useState<Record<string, boolean>>({});
  const on = projectId ? pressed[projectId] ?? recall(key(projectId)) === "1" : false;
  const choose = useCallback((next: boolean) => {
    if (!projectId) return;
    setPressed((before) => ({ ...before, [projectId]: next }));
    remember(key(projectId), next ? "1" : "0");
  }, [projectId]);
  return [on, choose];
}

/** A folder git has answered is no repository gets no worktree, whatever was
 *  chosen for the project. */
export function wantsNewWorktree(
  chosen: boolean,
  repo: { isRepo: boolean; loading?: boolean; error?: string },
): boolean {
  return chosen && (repo.isRepo || !!repo.loading || !!repo.error);
}
