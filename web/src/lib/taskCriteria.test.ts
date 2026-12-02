import { describe, expect, it } from "vitest";
import { taskCriteria } from "./taskCriteria";

const card = { problem: "p", goal: "g", acceptance: ["Badges show", "Tests pass", "Docs say it"] };
const says = (id: string, passes: boolean, evidence = `saw ${id}`) => ({ id, passes, evidence });

describe("a card's criteria beside what an attempt reported", () => {
  it("gives no summary when nothing was reported", () => {
    for (const attempt of [undefined, {}, { criteria: [] }]) {
      const result = taskCriteria(card, attempt);
      expect(result.rows.map((row) => [row.id, row.text, row.state])).toEqual([
        ["A1", "Badges show", "unreported"], ["A2", "Tests pass", "unreported"], ["A3", "Docs say it", "unreported"],
      ]);
      expect(result.summary).toBeUndefined();
    }
  });

  it("counts every criterion passed", () => {
    const result = taskCriteria(card, { criteria: [says("A1", true), says("A2", true), says("A3", true)] });
    expect(result.rows.map((row) => row.state)).toEqual(["passed", "passed", "passed"]);
    expect(result.summary).toEqual({ passed: 3, total: 3 });
  });

  it("matches by id in any order, and keeps an unreported line in the total", () => {
    const result = taskCriteria(card, { criteria: [says("A3", false, "  no docs  "), says("A1", true, "   ")] });
    expect(result.rows).toEqual([
      { id: "A1", text: "Badges show", state: "passed" },
      { id: "A2", text: "Tests pass", state: "unreported" },
      { id: "A3", text: "Docs say it", state: "failed", evidence: "no docs" },
    ]);
    expect(result.summary).toEqual({ passed: 1, total: 3 });
  });

  it("ignores an id the card does not have", () => {
    const result = taskCriteria(card, { criteria: [says("A0", true), says("B1", true)] });
    expect(result.rows.every((row) => row.state === "unreported")).toBe(true);
    expect(result.summary).toBeUndefined();
  });

  it("never counts past the card's own criteria", () => {
    const result = taskCriteria(card, { criteria: ["A1", "A2", "A3", "A4", "A5"].map((id) => says(id, true)) });
    expect(result.rows).toHaveLength(3);
    expect(result.summary).toEqual({ passed: 3, total: 3 });
  });

  it("has no rows for a task with no card", () => {
    expect(taskCriteria(undefined, { criteria: [says("A1", true)] })).toEqual({ rows: [] });
  });
});
