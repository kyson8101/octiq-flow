import { describe, expect, it } from "vitest";
import { applyScheduledEvent, applyScheduledRead, NO_SCHEDULED, scheduledTurnBubble, scheduledWhen } from "./scheduled";
import { emptyChat, reduceChat } from "./chat";

const turn = (id: string, chatKey: string) => ({ id, chatKey, runAt: 5, message: id, sending: false });

describe("the schedule the page holds", () => {
  it("keeps what an event said while the list read was out", () => {
    const asked = NO_SCHEDULED.rev;
    // Cancelled while the read was out: the read's answer still has it.
    const after = applyScheduledEvent(NO_SCHEDULED, { chatKey: "chat:a", turns: [] });
    const read = applyScheduledRead(after, [turn("old", "chat:a"), turn("other", "chat:b")], asked);
    expect(Object.keys(read.byChat)).toEqual(["chat:b"]);
  });

  it("drops on the next read what the host no longer has", () => {
    const held = applyScheduledEvent(NO_SCHEDULED, { chatKey: "chat:a", turns: [turn("t", "chat:a")] });
    expect(applyScheduledRead(held, [], held.rev).byChat).toEqual({});
  });
});

describe("when a turn fires, in words", () => {
  const now = new Date(2026, 11, 22, 23, 0).getTime();
  const at = (day: number, hour: number) => scheduledWhen(new Date(2026, 11, day, hour, 0).getTime(), now, "en-GB");

  it("names the day only when it is not today", () => {
    expect(at(22, 23)).toBe("23:00");
    expect(at(23, 0)).toBe("Tomorrow 00:00");
    expect(at(28, 9)).toBe("Mon 09:00");
    expect(at(29, 9)).toBe("29 Dec 09:00");
    expect(at(21, 9)).toBe("21 Dec 09:00");
  });
});

describe("the delivered turn", () => {
  const now = new Date(2026, 11, 22, 12, 0).getTime();
  const sent = (lateSeconds: number) =>
    `[OctiqFlow scheduled turn] {"id":"x","dueAt":"${new Date(2026, 11, 22, 9, 0).toISOString()}","lateSeconds":${lateSeconds}}\nThis is a note.\n\nCheck the build`;

  it("says when it was due, and how late only from a minute on", () => {
    expect(scheduledTurnBubble(sent(59), now, "en-GB")).toEqual({ label: "Scheduled turn", detail: "due 09:00", text: "This is a note.\n\nCheck the build" });
    expect(scheduledTurnBubble(sent(60), now, "en-GB").detail).toBe("due 09:00 · 1 min late");
  });

  it("leaves a lead's brief out of the words", () => {
    const briefed = `${sent(0)}\n\n=== OctiqFlow agents mode ===\nLead: Head`;
    expect(scheduledTurnBubble(briefed, now, "en-GB").text).toBe("This is a note.\n\nCheck the build");
  });
});

describe("words that came from another chat", () => {
  it("are named by where they came from, not as the chat's own note", () => {
    const from = scheduledTurnBubble('[OctiqFlow message from another chat] {"id":"msg-1","fromTitle":"Head"}\nNot the person.\n\nWrap up', 0);
    expect(from).toEqual({ label: "Message from another chat", detail: "Head", text: "Not the person.\n\nWrap up" });
    const back = scheduledTurnBubble('[OctiqFlow answers from other chats] {"id":"replies-1","answered":1,"chats":2}\nWhat became of it.', 0);
    expect([back.label, back.detail]).toEqual(["Answers from other chats", "1 of 2 answered"]);
  });

  it("wait in a row that says whose they are instead of a time", () => {
    const held = applyScheduledEvent(NO_SCHEDULED, { chatKey: "chat:a", turns: [
      { ...turn("m", "chat:a"), between: { kind: "message", fromKey: "chat:h", fromTitle: "Head" } },
      { ...turn("r", "chat:a"), between: { kind: "replies", chats: [] } },
      turn("own", "chat:a"),
    ] });
    expect(held.byChat["chat:a"].map((row) => row.name)).toEqual(["From Head", "Other chats", undefined]);
  });
});

describe("a turn that will not be sent", () => {
  it("is said in the chat once", () => {
    const event = { type: "octiq_scheduled_turn_cancelled", id: "x", text: "Scheduled turn cancelled: cancelled by you." };
    const once = reduceChat(emptyChat(), event);
    expect(reduceChat(once, event).messages.map((message) => message.blocks)).toEqual([[{ kind: "notice", text: event.text }]]);
  });
});
