import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

import { StepCard } from "./StepCard";

const steps = [
  { title: "Read", state: "done" as const },
  { title: "Build", state: "active" as const },
  { title: "Ship", state: "pending" as const },
];

describe("the step card", () => {
  it("marks each step, and turns the active one only while the turn runs", () => {
    const live = renderToStaticMarkup(<StepCard steps={steps} live />);
    expect(live.match(/aria-label="(Done|In progress|Not started)"/g)).toEqual([
      'aria-label="Done"', 'aria-label="In progress"', 'aria-label="Not started"',
    ]);
    expect(live.match(/is-live/g)).toHaveLength(1);
    expect(renderToStaticMarkup(<StepCard steps={steps} />)).not.toContain("is-live");
  });
});
