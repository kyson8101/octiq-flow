// Where a new chat works is the person's choice, made before its first send.
//
// A chat nobody placed used to start in General, and one project's files were
// saved in another's repository. So "nothing chosen" is a state of its own:
// it is shown, it holds the send, and it is never read as General.

/** The places that are no one project: General, or, with the head agent, all
 *  of them. Kept apart, so choosing one is never taken for the other when the
 *  person changes who the chat is with. */
export type OpenPlace = "general" | "all";

export const OPEN_PLACE_LABEL: Record<OpenPlace, string> = {
  general: "General (no project)",
  all: "All projects",
};

export const CHOOSE_PLACE = "Choose where this chat works first.";

/** Which open place this chat may be given. None for an agent that works in
 *  one project only, unless that project is General itself (`inGeneral`). */
export function openPlaceFor(input: { withHead: boolean; agentProjectId?: string | null; inGeneral?: boolean }): OpenPlace | null {
  if (input.withHead) return "all";
  if (input.inGeneral) return "general";
  return input.agentProjectId ? null : "general";
}

/** The projects an agent's team is registered to: its reports', theirs, and
 *  so on. What the list puts first for an agent with no project of its own.
 *  A guide only: such an agent may still be given any project. */
export function teamProjectIds(
  roster: readonly { id: string; projectId?: string | null; reportsTo?: string | null }[],
  agentId: string | null | undefined,
): Set<string> {
  const projects = new Set<string>();
  if (!agentId) return projects;
  const team = new Set([agentId]);
  // A set that is walked while it grows: an agent is added once, so a loop in
  // who reports to whom ends.
  for (const manager of team) {
    for (const agent of roster) {
      if (agent.reportsTo !== manager || team.has(agent.id)) continue;
      team.add(agent.id);
      if (agent.projectId) projects.add(agent.projectId);
    }
  }
  return projects;
}

/** Has the person said where this chat works? A project does; so does the
 *  open place on offer, once picked. Picking an agent of one project picks
 *  its project, and General is no different (`inGeneral`): it is the only
 *  place that agent has. */
export function placeChosen(input: {
  projectId: string | null;
  picked: OpenPlace | null;
  offered: OpenPlace | null;
  inGeneral?: boolean;
}): boolean {
  return !!input.projectId || !!input.inGeneral || (!!input.picked && input.picked === input.offered);
}
