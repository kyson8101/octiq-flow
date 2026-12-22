// What the scheduled turn's rows show and what their Cancel sends.
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));

const invoke = vi.fn();
const heard: Record<string, (payload: unknown) => void> = {};
vi.mock("../lib/bridge", () => ({
  bridge: {
    invoke: (...args: unknown[]) => invoke(...args),
    on: (name: string, handler: (payload: unknown) => void) => { heard[name] = handler; return () => {}; },
    onState: () => () => {},
  },
}));

import { byLabel, childOf, draw, elements, hold, press, sets } from "../lib/__fixtures__/pressTree";
import { inFlight } from "../lib/inFlight";
import { scheduledOf } from "../lib/scheduledFeed";
import { ScheduledRow, ScheduledRows } from "./ScheduledRows";

const turn = (over: Record<string, unknown> = {}) => ({
  id: "t-1", chatKey: "chat:one", runAt: Date.now() + 3_600_000, message: "Check the build", sending: false, ...over,
});
const cancelButtons = (tree: unknown) =>
  elements(tree as never).filter((element) => element.type === "button" && element.props.children === "Cancel");
const label = (tree: unknown) => cancelButtons(tree)[0].props["aria-label"] as string;

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue({});
});

describe("the rows of one chat", () => {
  it("follow the host's event, and draw nothing for another chat", () => {
    scheduledOf("chat:one");
    heard["chat-scheduled"]({ chatKey: "chat:one", turns: [turn(), turn({ id: "t-2", message: "Again" })] });
    const rows = elements(draw(ScheduledRows, { chatKey: "chat:one" })).filter((element) => element.type === ScheduledRow);
    expect(rows.map((row) => (row.props.turn as { id: string }).id)).toEqual(["t-1", "t-2"]);
    expect(draw(ScheduledRows, { chatKey: "chat:two" })).toBeNull();

    heard["chat-scheduled"]({ chatKey: "chat:one", turns: [] });
    expect(draw(ScheduledRows, { chatKey: "chat:one" })).toBeNull();
    expect(() => childOf(draw(ScheduledRows, { chatKey: "chat:one" }), ScheduledRow)).toThrow();
  });
});

describe("a row's Cancel", () => {
  const drawn = (over: Record<string, unknown> = {}) =>
    draw(ScheduledRow, { turn: turn(over), now: Date.now() });

  it("sends the cancel for its own turn and chat, once", async () => {
    const tree = drawn({ id: "t-9", chatKey: "chat:nine" });
    press(byLabel(tree, label(tree)));
    press(byLabel(tree, label(tree)));
    await vi.waitFor(() => expect(inFlight("scheduled:t-9")).toBe(false));
    expect(invoke.mock.calls).toEqual([["scheduled_turn_cancel", { key: "chat:nine", id: "t-9" }]]);
  });

  it("says the host's refusal", async () => {
    invoke.mockRejectedValue(new Error("This scheduled turn is being sent now."));
    const tree = drawn({ id: "t-3" });
    press(byLabel(tree, label(tree)));
    await vi.waitFor(() => expect(sets).toContainEqual({ index: 1, value: "This scheduled turn is being sent now." }));
  });

  it("is not there once the send has begun", () => {
    expect(cancelButtons(drawn({ sending: true }))).toEqual([]);
  });

  it("is not pressed again by a held key", () => {
    const tree = drawn();
    expect(hold(byLabel(tree, label(tree)))).toBe(true);
  });
});
