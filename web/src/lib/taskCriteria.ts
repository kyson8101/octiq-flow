// A task card's acceptance criteria beside what an attempt reported of each.
// The card says what done means; the attempt says, criterion by criterion,
// whether it passed and on what evidence. Pass the attempt the surface
// already treats as the task's result.
import type { OrchestrationAttempt, OrchestrationTask } from "./orchestration";

export type CriterionRow = {
  /** "A1" is `card.acceptance[0]`. */
  id: string;
  text: string;
  state: "passed" | "failed" | "unreported";
  /** The worker's own words. Absent when it gave none. */
  evidence?: string;
};

export type TaskCriteria = {
  /** One row for each acceptance line of the card. */
  rows: CriterionRow[];
  /** Present only when at least one of the card's criteria was reported. */
  summary?: { passed: number; total: number };
};

export function taskCriteria(
  card: OrchestrationTask["card"],
  attempt: Pick<OrchestrationAttempt, "criteria"> | null | undefined,
): TaskCriteria {
  const reported = new Map((attempt?.criteria ?? []).map((item) => [item.id, item]));
  // The card's lines are walked, so an id the card does not have is ignored.
  const rows = (card?.acceptance ?? []).map((text, index): CriterionRow => {
    const id = `A${index + 1}`;
    const report = reported.get(id);
    if (!report) return { id, text, state: "unreported" };
    const evidence = report.evidence.trim();
    return { id, text, state: report.passes ? "passed" : "failed", ...(evidence ? { evidence } : {}) };
  });
  if (rows.every((row) => row.state === "unreported")) return { rows };
  return { rows, summary: { passed: rows.filter((row) => row.state === "passed").length, total: rows.length } };
}
