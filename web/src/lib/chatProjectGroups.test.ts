import { describe, expect, it } from "vitest";
import { chatProjectGroups, OTHER_CHATS } from "./chatProjectGroups";
import type { ChatNode } from "./chatTree";
import type { ConversationProjectInfo } from "./conversationProjects";

const node = (id: string): ChatNode => ({
  chat: { id, projectId: "general", title: id, messages: [], createdAt: 1, updatedAt: 1 }, children: [], descendants: [],
});
const home = (homeProjectId: string): ConversationProjectInfo =>
  ({ status: "home", destinations: [], taskCount: 0, unknownTaskCount: 0, homeProjectId });
const work = (...ids: string[]): ConversationProjectInfo => ({
  status: "projects", taskCount: ids.length, unknownTaskCount: 0,
  destinations: ids.map((projectId) => ({ projectId, projectName: projectId, repository: `/${projectId}` })),
});
const none = (status: "discussion" | "loading"): ConversationProjectInfo =>
  ({ status, destinations: [], taskCount: 0, unknownTaskCount: 0 });

const group = (infos: Record<string, ConversationProjectInfo>) =>
  chatProjectGroups(Object.keys(infos).map(node), (chat) => infos[chat.id], ["p1", "p2", "p3"])
    ?.map(({ key, nodes }) => [key, nodes.map((item) => item.chat.id)]) ?? null;

describe("chatProjectGroups", () => {
  it("keeps the person's project order whichever chat is newest, and each group's own order", () => {
    const settled = [["p1", ["b"]], ["p2", ["a", "c"]], [OTHER_CHATS, ["x"]]];
    expect(group({ x: home("removed"), a: home("p2"), b: home("p1"), c: home("p2") })).toEqual(settled);
    expect(group({ b: home("p1"), a: home("p2"), c: home("p2"), x: home("removed") })).toEqual(settled);
  });

  it("lists a coordinator where its tasks run, and beside no project when that is not one known project", () => {
    expect(group({ one: work("p1"), several: work("p1", "p2"), talk: none("discussion"), gone: home("removed") }))
      .toEqual([["p1", ["one"]], [OTHER_CHATS, ["several", "talk", "gone"]]]);
  });

  it("does not group while any chat's project is still being read", () => {
    expect(group({ a: home("p1"), b: none("loading") })).toBeNull();
  });
});
