// The suggested next message (`prompt_suggestion`): kept only while the chat
// stays where the last result left it. Replayed against a real stream, where
// the one suggestion follows the second turn's result.
import { describe, expect, it } from "vitest";
import { addUserTurn, emptyChat, reduceChat, shownSuggestion, SUGGESTION_LIMIT, type ChatState } from "./chat";
import stream from "./__fixtures__/prompt-suggestion.jsonl?raw";

type Line = Record<string, unknown>;
const lines: Line[] = stream.split("\n").filter(Boolean).map((line) => JSON.parse(line));
const at = lines.findIndex((line) => line.type === "prompt_suggestion");
const suggestion = lines[at];
const nextEcho = lines.slice(at).find((line) => line.type === "user")!;
const fold = (events: Line[], start: ChatState = emptyChat()) =>
  events.reduce<ChatState>((state, event) => reduceChat(state, event), start);

const idle = fold(lines.slice(0, at));
const offered = fold([suggestion], idle);
const offer = { text: "What should the list command look like?", uuid: "3398a102-d65e-4852-a4a2-bee70d1ffb3c" };

describe("a suggested next message", () => {
  it("is offered after the result and changes nothing else about the chat", () => {
    expect(offered).toEqual({ ...idle, suggestion: offer });
    expect(shownSuggestion(offered)).toEqual(offer);
  });

  it("goes when the next turn starts", () => {
    expect(fold([lines[at + 1]], offered).suggestion).toBeUndefined();
    expect(fold(lines).suggestion).toBeUndefined();
  });

  it("goes when the person sends or queues, or another page's words arrive", () => {
    expect(addUserTurn(offered, "something else").suggestion).toBeUndefined();
    expect(fold([nextEcho], offered).suggestion).toBeUndefined();
  });

  it("goes when the session behind the chat changes", () => {
    expect(fold([{ type: "octiq_provider_switched", session_id: "another" }], offered).suggestion).toBeUndefined();
  });

  it("is not offered when read back after words nothing has answered", () => {
    expect(fold([nextEcho, suggestion], idle).suggestion).toBeUndefined();
    expect(fold([suggestion], addUserTurn(idle, "already asking")).suggestion).toBeUndefined();
  });

  it("is not shown while the chat is busy", () => {
    expect(shownSuggestion({ ...offered, busy: true })).toBeUndefined();
  });

  it("stays while a subagent writes in the background", () => {
    const inside = { type: "assistant", parent_tool_use_id: "toolu_1", message: { id: "sub", content: [{ type: "text", text: "…" }] } };
    expect(fold([inside], offered).suggestion).toEqual(offer);
  });

  it("is one trimmed line of bounded length, and never an empty one", () => {
    const said = (text: string) => fold([{ ...suggestion, suggestion: text }], idle).suggestion?.text;
    expect(said("  \n ")).toBeUndefined();
    expect(said(" run\nthe tests ")).toBe("run the tests");
    expect(said("a".repeat(SUGGESTION_LIMIT))).toHaveLength(SUGGESTION_LIMIT);
    expect(said("a".repeat(SUGGESTION_LIMIT + 1))).toHaveLength(SUGGESTION_LIMIT);
  });
});
