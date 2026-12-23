import type { Ref } from "react";
import { projectSlug } from "../lib/projectSlug";
import { CHOOSE_PLACE, OPEN_PLACE_LABEL, type OpenPlace } from "../lib/workPlace";

export type WorkLocationProject = {
  id: string;
  name: string;
  /** Its main folder, for the tooltip. */
  primary_path?: string;
};

/** The open place's value in the list. No project id looks like it. */
const OPEN = "@open";

export type WorkLocationBranches = {
  isRepo: boolean;
  current: string;
  branches: string[];
  isWorktree: boolean;
  loading?: boolean;
  error?: string;
};

const EMPTY: WorkLocationBranches = {
  isRepo: false,
  current: "",
  branches: [],
  isWorktree: false,
};

/** The execution context chosen before a new chat starts. */
export function WorkLocation({
  projects,
  projectId,
  onProject,
  teamProjects,
  openPlace = "general",
  chosen = true,
  asked = false,
  selectRef,
  branch,
  branches = EMPTY,
  onBranch,
  newWorktree,
  onNewWorktree,
  placeOnly,
  branchHidden,
}: {
  projects: readonly WorkLocationProject[];
  projectId: string | null;
  /** A project, or `null` for the open place. */
  onProject: (id: string | null) => void;
  /** Listed first, under their own heading: where the chosen agent's team
   *  works (`teamProjectIds`). */
  teamProjects?: ReadonlySet<string>;
  /** The choice that is no one project, when there is one (lib/workPlace). */
  openPlace?: OpenPlace | null;
  /** False until the person has said where the chat works. */
  chosen?: boolean;
  /** A send was held because nothing is chosen. */
  asked?: boolean;
  selectRef?: Ref<HTMLSelectElement>;
  branch: string;
  branches?: WorkLocationBranches;
  onBranch: (branch: string) => void;
  newWorktree: boolean;
  onNewWorktree: (enabled: boolean) => void;
  /** Agents mode with no project: there is no branch or worktree to choose. */
  placeOnly?: boolean;
  /** Agents mode with Advanced closed: the branch is automatic, the project
   *  and the worktree stay the person's to choose. */
  branchHidden?: boolean;
}) {
  const offeredProjects = projects.filter((project) => projectSlug(project.name) !== "general");
  const first = offeredProjects.filter((project) => teamProjects?.has(project.id));
  const rest = offeredProjects.filter((project) => !teamProjects?.has(project.id));
  const projectOption = (project: WorkLocationProject) => (
    <option key={project.id} value={project.id}>{project.name}</option>
  );
  const branchOptions = branch && !branches.branches.includes(branch)
    ? [branch, ...branches.branches]
    : branches.branches;
  const branchText = branches.loading
    ? "Finding branches…"
    : branches.error
      ? "Branches unavailable"
      : !branches.isRepo
        ? "No Git repository"
        : branch || branches.current || "No branch";

  const worktree = (
    <label
      className={`worktree-choice ${branches.isWorktree ? "is-active" : ""}`}
      title={branches.isWorktree ? "This chat runs in a linked worktree" : "Create a task branch in a new linked worktree"}
    >
      <input
        type="checkbox"
        checked={newWorktree}
        disabled={!branches.isRepo}
        onChange={(event) => onNewWorktree(event.target.checked)}
      />
      <WorktreeIcon />
      <span>New worktree</span>
    </label>
  );
  const folder = projects.find((project) => project.id === projectId)?.primary_path;

  return (
    <div className={`work-location enter-gated${placeOnly || branchHidden ? " is-place" : ""}`} aria-label="Work location">
      <label className={`work-location-field${chosen ? "" : " is-unchosen"}`} title={chosen ? folder || "Project" : CHOOSE_PLACE}>
        <FolderIcon />
        <span className="sr-only">Project</span>
        <select
          ref={selectRef}
          aria-label="Project"
          aria-invalid={!chosen && asked ? true : undefined}
          value={projectId ?? (chosen ? OPEN : "")}
          onChange={(event) => onProject(event.target.value === OPEN ? null : event.target.value)}
        >
          {!chosen && <option value="" disabled>Choose a project</option>}
          {openPlace && <option value={OPEN}>{OPEN_PLACE_LABEL[openPlace]}</option>}
          {first.length > 0 && rest.length > 0
            ? <>
              <optgroup label="Its team's projects">{first.map(projectOption)}</optgroup>
              <optgroup label="Other projects">{rest.map(projectOption)}</optgroup>
            </>
            : offeredProjects.map(projectOption)}
        </select>
      </label>

      {!placeOnly && !branchHidden && <>
      <span className="work-location-divider" aria-hidden="true" />

      <label
        className={`work-location-field is-branch ${!branches.isRepo ? "is-muted" : ""}`}
        title={newWorktree ? "Base branch" : "Branch"}
      >
        <BranchIcon />
        <span className="sr-only">{newWorktree ? "Base branch" : "Branch"}</span>
        <select
          aria-label={newWorktree ? "Base branch" : "Branch"}
          value={branch}
          disabled={branches.loading || !branches.isRepo}
          onChange={(event) => onBranch(event.target.value)}
        >
          {!branchOptions.length && <option value="">{branchText}</option>}
          {branchOptions.map((name) => <option key={name} value={name}>{name}</option>)}
        </select>
      </label>
      </>}

      <span className="work-location-spacer" />

      {!placeOnly && worktree}

      {!chosen && asked && <span className="work-location-ask" role="status">{CHOOSE_PLACE}</span>}

      {branches.error && <span className="work-location-error" role="status">{branches.error}</span>}
    </div>
  );
}

function FolderIcon() {
  return <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M3 7.5h7l2 2h9v9.5H3z" /><path d="M3 7.5V5h7l2 2h9v2.5" /></svg>;
}

function BranchIcon() {
  return <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><circle cx="6" cy="5" r="2" /><circle cx="18" cy="7" r="2" /><circle cx="6" cy="19" r="2" /><path d="M6 7v10M8 10h4a6 6 0 0 0 6-1" /></svg>;
}

function WorktreeIcon() {
  return <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><circle cx="6" cy="6" r="2" /><circle cx="18" cy="6" r="2" /><circle cx="12" cy="18" r="2" /><path d="M6 8v2a4 4 0 0 0 4 4h2M18 8v2a4 4 0 0 1-4 4h-2v2" /></svg>;
}
