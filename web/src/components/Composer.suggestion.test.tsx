// The ghost text in the empty box: what Tab, a tap and Enter send. Presses the
// real handlers (see lib/__fixtures__/pressTree).
import type { ComponentProps } from "react";
import { describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));
// The bridge opens a socket as its module loads; nothing here talks to it.
vi.mock("../lib/bridge", () => ({ bridge: { invoke: async () => [], on: () => () => {}, state: "open" } }));
vi.mock("../lib/useCommittedCallback", () => ({ useCommittedCallback: (fn: unknown) => fn }));
// Reads a context, which a component called outside React cannot.
vi.mock("./Background", () => ({ BackgroundNote: () => null, useHasRunningJob: () => false }));
vi.stubGlobal("requestAnimationFrame", () => 0);

import { Composer, MODELS } from "./Composer";
import { byLabel, byTag, draw, elements, key, press, sets } from "../lib/__fixtures__/pressTree";

const suggestion = { text: "run the tests", uuid: "s1" };
/** The box's words are the composer's first state. */
const TEXT = 0;
const filled = () => sets.filter((set) => set.index === TEXT).map((set) => set.value);

function box(over: Partial<ComponentProps<typeof Composer>> = {}, words = "") {
  const onSend = vi.fn();
  const props = {
    choice: MODELS.find((m) => m.agent === "claude")!, onChoice: () => {}, access: "auto", onAccess: () => {},
    effort: "high", onEffort: () => {}, onSend, onStop: () => {}, busy: false, suggestion, ...over,
  } as ComponentProps<typeof Composer>;
  const tree = draw(Composer, props, words ? { [TEXT]: words } : {});
  const field = byTag(tree, "textarea");
  const press_ = (name: string, extra: Record<string, unknown> = {}) => {
    const event = {
      ...key(name),
      nativeEvent: { isComposing: false },
      ...extra,
      currentTarget: { selectionStart: 0, selectionEnd: 0 },
    };
    (field.props.onKeyDown as (e: unknown) => void)(event);
    return event;
  };
  const ghost = () => elements(tree).some((element) => element.props.className === "composer-ghost");
  return { tree, field, press: press_, onSend, ghost };
}

describe("a suggestion in the empty box", () => {
  it("is read out with the field in place of the placeholder", () => {
    const { field, ghost } = box();
    expect(ghost()).toBe(true);
    expect(field.props.placeholder).toBe("");
    expect(field.props["aria-describedby"]).toBeTruthy();
  });

  it("is put in the box by Tab, and not sent", () => {
    const { press, onSend } = box();
    expect(press("Tab").preventDefault).toHaveBeenCalled();
    expect(filled()).toEqual([suggestion.text]);
    expect(onSend).not.toHaveBeenCalled();
  });

  it("is put in the box by a tap, and not sent", () => {
    const { tree, onSend } = box();
    press(byLabel(tree, `Use suggestion: ${suggestion.text}`));
    expect(filled()).toEqual([suggestion.text]);
    expect(onSend).not.toHaveBeenCalled();
  });

  it("is never what Enter sends", () => {
    const { press, onSend } = box();
    press("Enter");
    expect(onSend).not.toHaveBeenCalled();
    expect(filled()).toEqual([]);
  });

  // Safari ends composition before the key that confirmed it arrives, and
  // says so only with 229.
  it.each([
    ["composing", { nativeEvent: { isComposing: true }, keyCode: 229 }],
    ["confirming a composition", { keyCode: 229 }],
  ] as const)("is neither taken nor turned down while an input method is %s", (_why, extra) => {
    for (const name of ["Tab", "Escape"]) {
      const { press } = box();
      expect(press(name, extra).preventDefault).not.toHaveBeenCalled();
      expect(filled()).toEqual([]);
      expect(sets.some((set) => set.value === suggestion.uuid)).toBe(false);
    }
  });

  it("leaves Shift+Tab to move the focus", () => {
    const { press } = box();
    expect(press("Tab", { shiftKey: true }).preventDefault).not.toHaveBeenCalled();
    expect(filled()).toEqual([]);
  });

  it("is turned down by Esc", () => {
    const { press } = box();
    expect(press("Escape").preventDefault).toHaveBeenCalled();
    expect(sets.some((set) => set.value === suggestion.uuid)).toBe(true);
  });

  it.each([
    ["words are in the box", {}, "my own"],
    ["a turn is running", { busy: true }, ""],
    ["the chat takes nothing", { disabled: true }, ""],
    ["there is none", { suggestion: undefined }, ""],
  ] as const)("is not offered when %s, and Tab does what it did", (_why, over, words) => {
    const { press, ghost } = box(over, words);
    expect(ghost()).toBe(false);
    expect(press("Tab").preventDefault).not.toHaveBeenCalled();
    expect(filled()).toEqual([]);
  });
});
