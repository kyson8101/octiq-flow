// Each acceptance criterion with what the worker reported of it: a mark and
// the criterion. The worker's evidence is behind a disclosure that says how
// much is in it. See lib/taskCriteria.
import { sizeLabel } from "../lib/cardFold";
import { notePress } from "../lib/pressGuard";
import type { CriterionRow } from "../lib/taskCriteria";
import "./TaskCriteriaList.css";

const STATE_LABEL: Record<CriterionRow["state"], string> = {
  passed: "Reported passed", failed: "Reported failed", unreported: "Not reported",
};

export function TaskCriteriaList({ rows }: { rows: readonly CriterionRow[] }) {
  return <ul className="task-criteria" aria-label="Acceptance criteria">
    {rows.map((row) => <li key={row.id} data-state={row.state}>
      <span className="task-criteria-mark" role="img" aria-label={STATE_LABEL[row.state]} title={STATE_LABEL[row.state]}>
        {row.state !== "unreported" && <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d={row.state === "passed" ? "m5 12 5 5 9-10" : "M6 6l12 12M18 6 6 18"} />
        </svg>}
      </span>
      <span>{row.text}</span>
      {row.evidence && <details className="task-criteria-evidence">
        <summary onClick={(event) => { notePress(event); }}>Evidence · {sizeLabel(row.evidence)}</summary>
        <p>{row.evidence}</p>
      </details>}
    </li>)}
  </ul>;
}
