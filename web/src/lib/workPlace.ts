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
 *  one project only. */
export function openPlaceFor(input: { withHead: boolean; agentProjectId?: string | null }): OpenPlace | null {
  if (input.withHead) return "all";
  return input.agentProjectId ? null : "general";
}

/** Has the person said where this chat works? A project does; so does the
 *  open place on offer, once picked. */
export function placeChosen(input: {
  projectId: string | null;
  picked: OpenPlace | null;
  offered: OpenPlace | null;
}): boolean {
  return !!input.projectId || (!!input.picked && input.picked === input.offered);
}
