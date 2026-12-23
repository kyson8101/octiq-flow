// A card that messages other chats: only what is left ticked may be sent.
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) => {
  const stubbed = (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>());
  return { ...stubbed, useContext: (context: { _currentValue: unknown }) => context._currentValue };
});

const invoke = vi.fn();
vi.mock("../lib/bridge", () => ({ bridge: { invoke: (...args: unknown[]) => invoke(...args) } }));

import { byLabel, draw, press, sets } from "../lib/__fixtures__/pressTree";
import { ChatPickRows, PermissionAsk } from "./PermissionAsk";

type RowsProps = { unticked: string[]; onToggle: (chat: string) => void };
function rowsIn(node: unknown): RowsProps | null {
  if (Array.isArray(node)) return node.map(rowsIn).find(Boolean) ?? null;
  if (!node || typeof node !== "object" || !("props" in node)) return null;
  const element = node as { type: unknown; props: RowsProps & { children?: unknown } };
  return element.type === ChatPickRows ? element.props : rowsIn(element.props.children);
}

const row = (chat: string) => ({ chat, title: `Chat ${chat}`, agent: "claude", access: "edits", state: "idle", message: `wrap up ${chat}` });

/** The card with these chats unticked. Which of its states that is, is found
 *  by where the value comes out, not by counting the card's hooks here. */
function card(unticked: string[]) {
  const props = {
    ask: {
      id: "ask_1", chatKey: "chat:head", toolName: "mcp__octiq__chats_send", once: true,
      toolInput: { change: "Send 2 messages", batch: "b", chatMessages: [row("a"), row("b")] },
    },
    onAnswered: vi.fn(),
  };
  for (let index = 0; index < 20; index += 1) {
    let tree;
    try { tree = draw(PermissionAsk, props, { [index]: unticked }); } catch { continue; }
    if (rowsIn(tree)?.unticked === unticked) return tree;
  }
  throw new Error("the card draws no rows");
}

beforeEach(() => { invoke.mockReset().mockResolvedValue(true); });

describe("answering a card that messages other chats", () => {
  it("sends the chats left ticked", () => {
    press(byLabel(card(["b"]), "Allow"));
    expect(invoke).toHaveBeenCalledWith("permission_decide", { id: "ask_1", decision: "allow", remember: false, chosen: ["a"] });
  });

  it("does not take an Allow with every chat unticked", () => {
    press(byLabel(card(["a", "b"]), "Allow"));
    expect(invoke).not.toHaveBeenCalled();
  });

  it("ticks and unticks one chat", () => {
    rowsIn(card(["b"]))!.onToggle("a");
    const change = sets.at(-1)!.value as (was: string[]) => string[];
    expect(change(["b"])).toEqual(["b", "a"]);
    expect(change(["a", "b"])).toEqual(["b"]);
  });
});
