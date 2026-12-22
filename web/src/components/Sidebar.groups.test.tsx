// Folding a project's chats, pressed through the real handler: effects do not
// run here, so what is checked is the state the press asks for.
import { describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));

import { byLabel, childOf, draw, press, sets } from "../lib/__fixtures__/pressTree";
import { ChatProjectGroupHead } from "./ChatProjectGroupHead";
import { Sidebar } from "./Sidebar";

describe("a project heading in the chat list", () => {
  it("folds its own project when pressed, and unfolds it when pressed again", () => {
    const tree = draw(Sidebar, {
      projects: [{ id: "p1", name: "octiq-flow" }], shelved: [],
      conversations: [{ id: "a", projectId: "p1", title: "Task a", messages: [], createdAt: 1, updatedAt: 1 }],
      currentConversation: null, running: new Set<string>(), busy: new Set<string>(),
      onPickConversation: () => {}, onNewChat: () => {}, onDelete: () => {}, onPin: () => {}, onToggleDone: () => {}, onRename: () => {},
    });
    const head = childOf(tree, ChatProjectGroupHead);
    press(byLabel(ChatProjectGroupHead(head.props), "octiq-flow, 1 chat"));
    expect(sets).toHaveLength(1);
    const next = sets[0].value as (before: ReadonlySet<string>) => Set<string>;
    expect([...next(new Set(["other"]))]).toEqual(["other", "p1"]);
    expect([...next(new Set(["other", "p1"]))]).toEqual(["other"]);
  });
});
