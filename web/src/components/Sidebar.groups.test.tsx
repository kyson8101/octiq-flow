// Folding a project's chats, pressed through the real handler: effects do not
// run here, so what is checked is the state the press asks for.
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));

import { byLabel, childOf, draw, press, sets } from "../lib/__fixtures__/pressTree";
import { ChatProjectGroupHead } from "./ChatProjectGroupHead";
import { Sidebar } from "./Sidebar";

const chats = [["a", "p1"], ["b", "p2"]].map(([id, projectId]) => ({ id, projectId, title: `Task ${id}`, messages: [], createdAt: 1, updatedAt: 1 }));
const sidebar = (conversations = chats) => draw(Sidebar, {
  projects: [{ id: "p1", name: "octiq-flow" }, { id: "p2", name: "starfall" }], shelved: [], conversations,
  currentConversation: null, running: new Set<string>(), busy: new Set<string>(),
  onPickConversation: () => {}, onNewChat: () => {}, onDelete: () => {}, onPin: () => {}, onToggleDone: () => {}, onRename: () => {},
});

describe("the fold-all button", () => {
  afterEach(() => { vi.unstubAllGlobals(); });
  const folded = (...keys: string[]) => vi.stubGlobal("localStorage", {
    getItem: (key: string) => key === "octiq.chat.collapsed-projects" ? JSON.stringify(keys) : null, setItem: () => {}, removeItem: () => {},
  });
  const pressed = (label: string, before: string[]) => {
    press(byLabel(sidebar(), label));
    return [...(sets.at(-1)!.value as (before: ReadonlySet<string>) => Set<string>)(new Set(before))].sort();
  };

  it("folds every listed project while one is open, then opens them all, leaving an unlisted one as it was", () => {
    folded("p1", "unlisted");
    expect(pressed("Collapse all projects", ["p1", "unlisted"])).toEqual(["p1", "p2", "unlisted"]);
    folded("p1", "p2", "unlisted");
    expect(pressed("Expand all projects", ["p1", "p2", "unlisted"])).toEqual(["unlisted"]);
  });

  it("is not offered for a single project", () => {
    expect(() => byLabel(sidebar(chats.slice(0, 1)), "Collapse all projects")).toThrow("found 0");
  });
});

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
