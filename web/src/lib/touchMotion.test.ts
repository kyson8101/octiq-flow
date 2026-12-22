import { describe, expect, it } from "vitest";
import { GLIDE_REACH, glideFrom, pressScale } from "./touchMotion";

describe("pressScale", () => {
  it("takes about the same two pixels off a chat row as off a button, and never crushes a small one", () => {
    expect((1 - pressScale(300, 56)) * 300).toBeCloseTo(4);
    expect((1 - pressScale(80, 32)) * 80).toBeCloseTo(4);
    expect(pressScale(28, 28)).toBe(0.92);
    expect(pressScale(0, 0)).toBe(0.92);
  });
});

describe("glideFrom", () => {
  it("travels a near distance whole and a far one only its last stretch, from the right side", () => {
    expect(glideFrom(-58)).toBe(-58);
    expect(glideFrom(GLIDE_REACH + 1)).toBe(GLIDE_REACH);
    expect(glideFrom(-4000)).toBe(-GLIDE_REACH);
  });
});
