import { afterEach, describe, expect, it, vi } from "vitest";
import { isUnread, readStamp } from "./unread";
import type { Conversation } from "./store";

const conversation = (over: Partial<Conversation> = {}): Conversation => ({
  id: "c1",
  projectId: "p1",
  title: "a chat",
  messages: [],
  createdAt: 100,
  updatedAt: 100,
  ...over,
});

describe("readStamp", () => {
  // The device's own clock, behind and ahead of the host's 5,000.
  afterEach(() => vi.useRealTimers());

  it.each([4_000, 11_000])("reads exactly what was shown with the device at %i", (now) => {
    vi.useFakeTimers({ now });
    const watched = conversation({ updatedAt: 5_000 });
    const readAt = readStamp(watched.updatedAt);
    // Short of it: a mark written again every render.
    expect(isUnread({ ...watched, readAt }, null)).toBe(false);
    // Past it: a later turn the host ends would arrive already read.
    expect(isUnread({ ...watched, readAt, updatedAt: 5_001 }, null)).toBe(true);
  });
});

describe("isUnread", () => {
  it("is unread when activity moved past the last read mark", () => {
    expect(isUnread(conversation({ readAt: 100, updatedAt: 200 }), null)).toBe(true);
  });

  it("is not unread once the read mark has caught up", () => {
    expect(isUnread(conversation({ readAt: 200, updatedAt: 200 }), null)).toBe(false);
  });

  it("falls back to when the chat started for one never marked read", () => {
    // A chat from before this field shipped, or simply never opened.
    expect(isUnread(conversation({ createdAt: 100, updatedAt: 100 }), null)).toBe(false);
    expect(isUnread(conversation({ createdAt: 100, updatedAt: 200 }), null)).toBe(true);
  });

  it("never reads the chat on screen as unread, whatever its readAt says", () => {
    // The race `lib/unread.ts` documents: `updatedAt` can outrun a queued
    // read mark while this exact chat is the one being watched.
    expect(isUnread(conversation({ id: "open", readAt: 100, updatedAt: 999 }), "open")).toBe(
      false,
    );
  });

  it("still reads a DIFFERENT chat as unread while another one is open", () => {
    expect(isUnread(conversation({ id: "c1", readAt: 100, updatedAt: 200 }), "c2")).toBe(true);
  });
});
