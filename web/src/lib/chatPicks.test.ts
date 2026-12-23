import { describe, expect, it } from "vitest";
import { chatPicks } from "./chatPicks";

const row = { chat: "a", title: "Fix login", agent: "claude", access: "edits", state: "idle", message: "wrap up" };

describe("the rows of a card that messages other chats", () => {
  it("says what each chat's agent may do in the words the composer uses", () => {
    expect(chatPicks({ batch: "b", chatMessages: [row] })).toEqual([
      { chat: "a", title: "Fix login", facts: "idle · Accept edits", message: "wrap up" },
    ]);
  });

  // The rows replace the card's text: a part the card cannot draw would be
  // approved unseen, so the text is drawn instead.
  it.each([
    ["no batch to answer for", { chatMessages: [row] }],
    ["a field it does not draw", { batch: "b", chatMessages: [{ ...row, also: "delete it" }] }],
    ["a row with no message", { batch: "b", chatMessages: [{ ...row, message: undefined }] }],
    ["one chat twice", { batch: "b", chatMessages: [row, { ...row, message: "other" }] }],
    ["no rows", { batch: "b", chatMessages: [] }],
  ])("draws no rows for %s", (_, input) => {
    expect(chatPicks(input)).toBeNull();
  });
});
