import { describe, expect, it } from "vitest";
import { labelLeft } from "./HoverLabel";

describe("labelLeft", () => {
  it("centres a label on its button, and keeps it inside the row at either end", () => {
    expect(labelLeft(200, 80, 1000)).toBe(160);
    expect(labelLeft(20, 80, 1000)).toBe(6);
    expect(labelLeft(990, 80, 1000)).toBe(914);
    // Wider than its row: the start of the words is what stays.
    expect(labelLeft(50, 400, 300)).toBe(6);
  });
});
