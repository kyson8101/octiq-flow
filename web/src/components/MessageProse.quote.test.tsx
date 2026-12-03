// Pressing a quote's Copy: what lands on the clipboard is the quote's own
// text, blank lines, emoji, CJK and hashtags included.
import { describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));
vi.mock("../lib/bridge", () => ({
  bridge: { invoke: vi.fn(), on: () => () => {}, onState: () => () => {} },
}));
const copyText = vi.fn(async (_text: string) => true);
vi.mock("../lib/clipboard", () => ({ copyText: (text: string) => copyText(text) }));

import { byTag, childOf, draw, press } from "../lib/__fixtures__/pressTree";
import { CopyBit } from "./CopyBit";
import { QuoteBlock } from "./MessageProse";

describe("a quote's Copy", () => {
  it("hands copyText the quote's text as it reads", async () => {
    const quote = draw(QuoteBlock, { children: null });
    const body = byTag(quote, "div").props.ref as { current: unknown };
    body.current = { innerText: "🚀 We shipped.\n\n今天发布了。\n\n#buildinpublic #AI\n" };

    const bit = childOf(quote, CopyBit);
    press(byTag(draw(CopyBit, bit.props), "button"));

    await vi.waitFor(() => expect(copyText).toHaveBeenCalled());
    expect(copyText.mock.calls).toEqual([["🚀 We shipped.\n\n今天发布了。\n\n#buildinpublic #AI"]]);
  });
});
