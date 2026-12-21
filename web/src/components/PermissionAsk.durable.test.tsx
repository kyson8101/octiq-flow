// A stored card (a weekly review's proposal) waits until it is answered, so
// what pressing it does when the answer is refused differs from a live ask.
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) => {
  const stubbed = (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>());
  return { ...stubbed, useContext: (context: { _currentValue: unknown }) => context._currentValue };
});

const invoke = vi.fn();
vi.mock("../lib/bridge", () => ({ bridge: { invoke: (...args: unknown[]) => invoke(...args) } }));

import { byLabel, draw, press, sets } from "../lib/__fixtures__/pressTree";
import { PermissionAsk } from "./PermissionAsk";

beforeEach(() => {
  invoke.mockReset();
});

const allow = async (durable: boolean) => {
  const onAnswered = vi.fn();
  const tree = draw(PermissionAsk, {
    ask: { id: "review_1", chatKey: "chat:lead", toolName: "mcp__octiq__vault_lessons_update", toolInput: {}, durable },
    onAnswered,
  });
  press(byLabel(tree, durable ? "Allow" : "Allow once"));
  await new Promise((resolve) => setTimeout(resolve));
  return onAnswered;
};

describe("answering a stored card", () => {
  it("sends the one answer and takes the card away", async () => {
    invoke.mockResolvedValue(true);
    const onAnswered = await allow(true);
    expect(invoke).toHaveBeenCalledWith("permission_decide", { id: "review_1", decision: "allow", remember: false });
    expect(onAnswered).toHaveBeenCalledWith("review_1");
  });

  it("keeps the card and says why when the answer could not be taken", async () => {
    invoke.mockRejectedValue(new Error("the record could not be saved"));
    const onAnswered = await allow(true);
    expect(onAnswered).not.toHaveBeenCalled();
    expect(sets.map((set) => set.value)).toContain("the record could not be saved");
  });

  it("still takes a live ask away: it has expired by then", async () => {
    invoke.mockRejectedValue(new Error("no such question"));
    expect(await allow(false)).toHaveBeenCalledWith("review_1");
  });
});
