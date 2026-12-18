// The suggested next message: ghost text in the empty box, or a bubble above
// the composer on a touch screen. Presses the real handlers (see
// lib/__fixtures__/pressTree).
import type { ComponentProps } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));
// The bridge opens a socket as its module loads; nothing here talks to it.
vi.mock("../lib/bridge", () => ({ bridge: { invoke: async () => [], on: () => () => {}, state: "open" } }));
vi.mock("../lib/useCommittedCallback", () => ({ useCommittedCallback: (fn: unknown) => fn }));
// Reads a context, which a component called outside React cannot.
vi.mock("./Background", () => ({ BackgroundNote: () => null, useHasRunningJob: () => false }));
vi.stubGlobal("requestAnimationFrame", () => 0);

import { Composer, MODELS } from "./Composer";
import { buttonLabels, byLabel, byTag, draw, elements, key, press, sets } from "../lib/__fixtures__/pressTree";

const suggestion = { text: "run the tests", uuid: "s1" };
/** The box's words are the composer's first state. */
const TEXT = 0;
const filled = () => sets.filter((set) => set.index === TEXT).map((set) => set.value);

const baseProps = () => ({
  choice: MODELS.find((m) => m.agent === "claude")!, onChoice: () => {}, access: "auto", onAccess: () => {},
  effort: "high", onEffort: () => {}, lite: false, onLite: () => {}, onSend: () => {}, onStop: () => {},
  busy: false, suggestion,
}) as ComponentProps<typeof Composer>;

function box(over: Partial<ComponentProps<typeof Composer>> = {}, words = "") {
  const onSend = vi.fn();
  const props = { ...baseProps(), onSend, ...over } as ComponentProps<typeof Composer>;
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

  it("is put in the box by the desktop ghost button, and not sent", () => {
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

describe("a suggestion on a touch screen", () => {
  const onGlass = () => vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(pointer: coarse)" }));
  afterEach(() => { vi.stubGlobal("matchMedia", undefined); });

  it("is a bubble, with nothing drawn over the field", () => {
    onGlass();
    const { field, ghost, tree } = box();
    expect(ghost()).toBe(false);
    expect(field.props.placeholder).not.toBe("");
    expect(field.props["aria-describedby"]).toBeTruthy();
    expect(buttonLabels(tree)).toContain("Dismiss suggestion");
  });

  it("is sent by a press on the bubble, once, and the box stays empty", () => {
    onGlass();
    const { tree, onSend } = box();
    const bubble = byLabel(tree, `Send suggestion: ${suggestion.text}`);
    // The press must not take the focus from the field, or the keyboard drops.
    const down = { preventDefault: vi.fn() };
    (bubble.props.onPointerDown as (e: unknown) => void)(down);
    expect(down.preventDefault).toHaveBeenCalled();
    press(bubble);
    expect(onSend).toHaveBeenCalledTimes(1);
    expect(onSend).toHaveBeenCalledWith(suggestion.text, []);
    expect(filled()).toEqual([]);
    // Marked used, so the bubble is gone once drawn again.
    const [{ index, value }] = sets.filter((set) => set.value === suggestion.uuid);
    expect(buttonLabels(draw(Composer, baseProps(), { [index]: value }))).not.toContain("Dismiss suggestion");
  });

  it("sends nothing when the chat takes nothing", () => {
    onGlass();
    const { tree, onSend } = box({ disabled: true });
    expect(buttonLabels(tree)).not.toContain("Dismiss suggestion");
    expect(onSend).not.toHaveBeenCalled();
  });

  it("is turned down by the ×, and the bubble is then gone", () => {
    onGlass();
    const { tree, onSend } = box();
    press(byLabel(tree, "Dismiss suggestion"));
    const turnedDown = sets.filter((set) => set.value === suggestion.uuid);
    expect(turnedDown).toHaveLength(1);
    expect(filled()).toEqual([]);
    expect(onSend).not.toHaveBeenCalled();
    // Drawn again holding what the press set.
    const [{ index, value }] = turnedDown;
    const labels = buttonLabels(draw(Composer, baseProps(), { [index]: value }));
    expect(labels).not.toContain("Dismiss suggestion");
    expect(labels).not.toContain(`Send suggestion: ${suggestion.text}`);
  });

  it("is still taken by a hardware Tab", () => {
    onGlass();
    const { press: pressKey } = box();
    expect(pressKey("Tab").preventDefault).toHaveBeenCalled();
    expect(filled()).toEqual([suggestion.text]);
  });

  it.each([
    ["words are in the box", {}, "my own"],
    ["a turn is running", { busy: true }, ""],
  ] as const)("has no bubble when %s", (_why, over, words) => {
    onGlass();
    expect(buttonLabels(box(over, words).tree)).not.toContain("Dismiss suggestion");
  });
});
