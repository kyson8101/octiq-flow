// The move of a chat into a new worktree cannot be undone, so it is pressed
// through its real handler and what goes out is checked.
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));

const invoke = vi.fn();
vi.mock("../lib/bridge", () => ({
  bridge: { invoke: (...args: unknown[]) => invoke(...args), on: () => () => {}, onState: () => () => {} },
}));

import { byTag, childOf, draw, elements, press } from "../lib/__fixtures__/pressTree";
import { emptyChat, reduceChat } from "../lib/chat";
import { ChatTaskBar, ChatTaskBarView } from "./ChatTaskBar";
import { MoveToWorktree, type WorktreeOffer } from "./MoveToWorktree";

beforeEach(() => {
  invoke.mockReset().mockResolvedValue({});
});

const offered = (offer: WorktreeOffer, moving = false, busy = false) =>
  draw(MoveToWorktree, { chatId: "one", busy }, { 0: { chatId: "one", offer }, 1: moving });

describe("Move to a new worktree", () => {
  it("is in the task panel of the chat it is for", () => {
    const view = childOf(draw(ChatTaskBar, { chatId: "one", connected: true }), ChatTaskBarView);
    expect(childOf(view.props.move, MoveToWorktree).props.chatId).toBe("one");
  });

  it("sends the move for this chat", () => {
    press(byTag(offered({ state: "ready", branch: "main" }), "button"));
    expect(invoke.mock.calls).toEqual([["chat_move_to_worktree", { chatId: "one" }]]);
  });

  it("sends nothing while a move or a turn runs", () => {
    press(byTag(offered({ state: "ready", branch: "main" }, true), "button"));
    press(byTag(offered({ state: "ready", branch: "main" }, false, true), "button"));
    expect(invoke).not.toHaveBeenCalled();
  });

  it("is not drawn for a chat that has its worktree", () => {
    expect(offered({ state: "none" })).toBeNull();
  });

  it("says why instead of offering a button it would refuse", () => {
    const tree = offered({ state: "refused", reason: "A Pi chat cannot be moved." });
    expect(elements(tree).some((element) => element.type === "button")).toBe(false);
    expect(elements(tree).find((element) => element.type === "p")?.props.children).toBe("A Pi chat cannot be moved.");
  });

  it("leaves the chat's later turns in the new folder", () => {
    const moved = reduceChat({ ...emptyChat(), cwd: "/repos/app" }, {
      type: "octiq_chat_moved", cwd: "/repos/.worktrees/app/one", text: "This chat moved to its own worktree.",
    });
    expect(moved.cwd).toBe("/repos/.worktrees/app/one");
    expect(moved.messages.at(-1)?.blocks).toEqual([{ kind: "notice", text: "This chat moved to its own worktree." }]);
  });
});
