import { describe, expect, it } from "vitest";
import { chatProjectGroups, OTHER_CHATS, placedInfo } from "./chatProjectGroups";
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
    .map(({ key, nodes }) => [key, nodes.map((item) => item.chat.id)]);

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

});

describe("placedInfo", () => {
  const registered = (id: string) => id === "p1";
  it("stands in only for a reading that has not come, and only with a project that still exists", () => {
    expect(placedInfo(none("loading"), "p1", registered)).toEqual(home("p1"));
    expect(placedInfo(none("loading"), "removed", registered)).toEqual(none("loading"));
    expect(placedInfo(none("loading"), undefined, registered)).toEqual(none("loading"));
    // A real answer is never overruled by what was remembered.
    expect(placedInfo(work("p2"), "p1", registered)).toEqual(work("p2"));
    expect(placedInfo(none("discussion"), "p1", registered)).toEqual(none("discussion"));
  });
});
