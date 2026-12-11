import { describe, expect, it } from "vitest";
import { isTouchScreen } from "./touchScreen";

const screen = (...answers: string[]) => (query: string) => answers.includes(query);
const COARSE = "(pointer: coarse)";
const FINGER_ONLY = "(any-pointer: coarse) and (hover: none)";

describe("a touch screen", () => {
  it.each([
    ["a phone", [COARSE, FINGER_ONLY], true],
    ["a coarse main pointer that can hover", [COARSE], true],
    ["a fine main pointer with a finger and no hover", [FINGER_ONLY], true],
    // A touch laptop answers `any-pointer: coarse` but can hover.
    ["a desktop or a touch laptop", [], false],
  ] as const)("%s", (_what, answers, touch) => {
    expect(isTouchScreen(screen(...answers))).toBe(touch);
  });

  it("is not assumed where nothing can be asked", () => {
    expect(isTouchScreen()).toBe(false);
  });
});
