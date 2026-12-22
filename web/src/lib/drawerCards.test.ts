import { describe, expect, it, vi } from "vitest";
import { drawerCard, shifted, staleDrafts, type CardSources } from "./drawerCards";
import { EMPTY_ORCHESTRATION } from "./orchestration";
import type { PendingAction } from "./pendingActions";

// Importing the real one opens a socket.
vi.mock("./bridge", () => ({ bridge: { invoke: vi.fn(), on: () => () => {} } }));

const action = (key: string, extra: Partial<PendingAction> = {}): PendingAction => ({
  key, kind: "permission", rowId: key, openChatId: "main", surface: "chat", ...extra,
});

const SOURCES: CardSources = {
  orchestration: EMPTY_ORCHESTRATION,
  asks: { worker: [{ id: "a1" } as never] },
  accessRequests: { main: [{ id: "x1" } as never] },
  safetyBlocks: { main: [{ id: "s1" } as never] },
  cleanupRequests: { main: [{ id: "c1" } as never] },
  questions: { main: [{ id: "q1", batch: "b1" } as never, { id: "q2", batch: "b1" } as never] },
  handovers: [{ id: "h1" } as never],
};

describe("the card that answers a listed action", () => {
  it("is found in the list of the card's own chat, a worker's included", () => {
    expect(drawerCard(action("permission:a1", { chatId: "worker" }), SOURCES))
      .toMatchObject({ kind: "permission", chatId: "worker", ask: { id: "a1" } });
    // The same id is not looked for in the row that lists it.
    expect(drawerCard(action("permission:a1"), SOURCES)).toBeNull();
  });

  it("is the chat's own kind of card for every chat-surface key", () => {
    const kinds = ["access:x1", "safety:s1", "cleanup:c1", "handover:h1"]
      .map((key) => drawerCard(action(key), SOURCES)?.kind);
    expect(kinds).toEqual(["access", "safety", "cleanup", "handover"]);
  });

  it("is the whole question batch, for a question and for an answer not delivered", () => {
    for (const key of ["question:b1", "delivery:b1"]) {
      const card = drawerCard(action(key), SOURCES);
      expect(card?.kind === "questions" && card.batch.questions.map((item) => item.id)).toEqual(["q1", "q2"]);
    }
  });

  it("is absent, never another card, when the page does not hold it", () => {
    expect(drawerCard(action("access:gone"), SOURCES)).toBeNull();
    expect(drawerCard(action("safety:s1", { cardMissing: true }), SOURCES)).toBeNull();
    expect(drawerCard(action("gate:run:1", { surface: "run", runId: "none" }), SOURCES)).toBeNull();
  });
});

describe("which cards are not where they were", () => {
  it("every card under one that left, and no card above it", () => {
    expect(shifted(["a", "b", "c"], ["a", "c"])).toEqual(["c"]);
    expect(shifted(["a", "b", "c"], ["b", "c"])).toEqual(["b", "c"]);
  });

  it("a new card, and what it pushed down", () => {
    expect(shifted(["a", "b"], ["a", "n", "b"])).toEqual(["n", "b"]);
    expect(shifted(["a", "b"], ["a", "b"])).toEqual([]);
  });
});

describe("the drafts to forget", () => {
  it("are those whose action is no longer listed", () => {
    const listed = [action("question:b1"), action("gate:r:1", { surface: "run", taskId: "t1" })];
    const kept = ["questions:b1", "value:gate:r:1", "spec:t1", "questions:b2", "value:gate:r:2", "spec:t2"];
    expect(staleDrafts(kept, listed)).toEqual(["questions:b2", "value:gate:r:2", "spec:t2"]);
  });
});
