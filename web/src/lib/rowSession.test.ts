import { describe, expect, it } from "vitest";
import { emptyChat, reduceChat } from "./chat";
import { rowSession } from "./rowSession";

const claude = reduceChat(emptyChat(), { type: "system", subtype: "init", session_id: "claude-s" });
const codex = reduceChat(emptyChat(), { type: "thread.started", thread_id: "codex-s" });

describe("the session a chat's row takes", () => {
  it("is the live one, or else the one the row kept, with no switch pending", () => {
    expect(rowSession(false, "codex:default", claude, "kept")).toBe("claude-s");
    expect(rowSession(false, "codex:default", emptyChat(), "kept")).toBe("kept");
  });

  it("while a switch is pending, is a live one only from the picked model's provider", () => {
    expect(rowSession(true, "codex:default", claude, undefined)).toBeUndefined();
    expect(rowSession(true, "codex:default", claude, "codex-kept")).toBe("codex-kept");
    expect(rowSession(true, "claude:sonnet", claude, undefined)).toBe("claude-s");
    expect(rowSession(true, "codex:default", codex, undefined)).toBe("codex-s");
    // A session nothing says the provider of is not taken.
    expect(rowSession(true, "codex:default", { sessionId: "unsaid" }, undefined)).toBeUndefined();
    expect(rowSession(true, undefined, { sessionId: "unsaid" }, undefined)).toBeUndefined();
  });
});
