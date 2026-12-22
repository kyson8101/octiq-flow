// The move of a chat into a new worktree cannot be undone, so it is pressed
// through its real handlers, in the panel and above the composer, and what
// goes out is checked.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));

const invoke = vi.fn();
vi.mock("../lib/bridge", () => ({
  bridge: { invoke: (...args: unknown[]) => invoke(...args), on: () => () => {}, onState: () => () => {} },
}));

import { byTag, childOf, draw, elements, press, sets } from "../lib/__fixtures__/pressTree";
import { emptyChat, reduceChat } from "../lib/chat";
import { inFlight, worktreeMoveFlight } from "../lib/inFlight";
import { ChatTaskBar, ChatTaskBarView } from "./ChatTaskBar";
import { MoveToWorktree, type WorktreeOffer } from "./MoveToWorktree";
import { WorktreeRow } from "./WorktreeRow";

/** Let what a press sent settle, so the next test starts with nothing out. */
const settled = () => new Promise((done) => setTimeout(done));

beforeEach(() => {
  invoke.mockReset().mockResolvedValue({});
});
afterEach(async () => {
  await settled();
});

const held = (offer: WorktreeOffer) => ({ 0: { chatId: "one", offer } });
const panel = (offer: WorktreeOffer, busy = false) => draw(MoveToWorktree, { chatId: "one", busy }, held(offer));
const row = (offer: WorktreeOffer, busy = false) =>
  draw(WorktreeRow, { chatId: "one", busy, running: busy, connected: true }, held(offer));
const move = [["chat_move_to_worktree", { chatId: "one" }]];
const ready: WorktreeOffer = { state: "ready", branch: "main" };
const words = (tree: ReturnType<typeof row>) =>
  elements(tree).map((element) => element.props.children).filter((child) => typeof child === "string");

describe.each([["the task panel", panel], ["the row above the composer", row]] as const)("Move to a new worktree, in %s", (_, drawn) => {
  it("sends the move for this chat", () => {
    press(byTag(drawn(ready), "button"));
    expect(invoke.mock.calls).toEqual(move);
  });

  it("sends nothing during a turn", () => {
    press(byTag(drawn(ready, true), "button"));
    expect(invoke).not.toHaveBeenCalled();
  });

  it("is not drawn for a chat that has its worktree", () => {
    // Not an empty row either: the group draws a rule between its rows.
    expect(elements(drawn({ state: "none" })).filter((element) => typeof element.type === "string")).toEqual([]);
  });

  it("says why instead of offering a button it would refuse", () => {
    const tree = drawn({ state: "refused", reason: "A Pi chat cannot be moved." });
    expect(elements(tree).some((element) => element.type === "button")).toBe(false);
    expect(words(tree)).toContain("A Pi chat cannot be moved.");
  });
});

describe("the move is made once", () => {
  it("is in the task panel of the chat it is for", () => {
    const view = childOf(draw(ChatTaskBar, { chatId: "one", connected: true }), ChatTaskBarView);
    expect(childOf(view.props.move, MoveToWorktree).props.chatId).toBe("one");
  });

  it("whichever of the two controls is pressed, and however often", async () => {
    let answer: (value: unknown) => void = () => {};
    invoke.mockReturnValue(new Promise((done) => { answer = done; }));

    press(byTag(row(ready), "button"));
    press(byTag(row(ready), "button"));
    press(byTag(panel(ready), "button"));
    expect(invoke.mock.calls).toEqual(move);

    // While it is out both say so and neither takes a press.
    for (const tree of [row(ready), panel(ready)]) {
      expect(byTag(tree, "button").props.disabled).toBe(true);
      expect(words(tree)).toContain("Moving…");
    }
    answer({});
    await settled();
    expect(inFlight(worktreeMoveFlight("one"))).toBe(false);
  });

  it("takes the offer away when it has run", async () => {
    press(byTag(row(ready), "button"));
    await settled();
    expect(sets).toContainEqual({ index: 0, value: { chatId: "one", offer: { state: "none" } } });
  });

  it("says what the host answered when it did not, and can be pressed again", async () => {
    invoke.mockRejectedValueOnce("This chat is still working.");
    press(byTag(row(ready), "button"));
    await settled();
    expect(sets).toContainEqual({ index: 1, value: { chatId: "one", text: "This chat is still working." } });
    expect(sets.some((set) => set.index === 0)).toBe(false);
    const failed = draw(WorktreeRow, { chatId: "one", busy: false, running: false, connected: true },
      { ...held(ready), 1: { chatId: "one", text: "This chat is still working." } });
    expect(elements(failed).find((element) => element.props.role === "alert")?.props.children).toBe("This chat is still working.");
    press(byTag(failed, "button"));
    expect(invoke.mock.calls).toHaveLength(2);
  });

  it("is not offered to a chat by what was asked about another", () => {
    const tree = draw(WorktreeRow, { chatId: "two", busy: false, running: false, connected: true }, held(ready));
    expect(elements(tree).some((element) => element.type === "button")).toBe(false);
  });

  it("leaves the chat's later turns in the new folder", () => {
    const moved = reduceChat({ ...emptyChat(), cwd: "/repos/app" }, {
      type: "octiq_chat_moved", cwd: "/repos/.worktrees/app/one", text: "This chat moved to its own worktree.",
    });
    expect(moved.cwd).toBe("/repos/.worktrees/app/one");
    expect(moved.messages.at(-1)?.blocks).toEqual([{ kind: "notice", text: "This chat moved to its own worktree." }]);
  });
});
