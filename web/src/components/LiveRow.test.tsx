import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

import type { Message } from "../lib/chat";
import type { Tool } from "../lib/toolGroups";
import { LiveRow } from "./LiveRow";

const bash: Tool = { kind: "tool", id: "toolu_1", name: "Bash", argsJson: "", args: { command: "pnpm test", description: "Run the web tests" }, state: "running" };
const messages: Message[] = [{ id: "m", role: "assistant", blocks: [bash], streaming: true }];
const base = { background: [], robot: "sonnet" as const, blocks: [bash], messages };

describe("the live row", () => {
  it("says what runs and how long the turn has taken, with a way into the call", () => {
    vi.spyOn(Date, "now").mockReturnValue(1_000_000);
    const html = renderToStaticMarkup(<LiveRow {...base} since={1_000_000 - 163_000} />);
    expect(html).toContain("Run the web tests");
    expect(html).toContain('<span class="live-time">2m 43s</span>');
    expect(html).toMatch(/<button type="button" class="live-row" aria-expanded="false"/);
    // Closed until asked: the call's card is not drawn a second time.
    expect(html).not.toContain("tool-head");
    vi.restoreAllMocks();
  });

  it("offers no chevron when there is no call to open", () => {
    const html = renderToStaticMarkup(<LiveRow {...base} blocks={[]} thinking />);
    expect(html).toContain("thinking…");
    expect(html).not.toContain("<button");
  });

  it("has one moving mark: the companion, or dots beside a registered agent", () => {
    const companion = renderToStaticMarkup(<LiveRow {...base} />);
    expect(companion).toContain('class="mascot');
    expect(companion).not.toContain("live-dots");
    const faced = renderToStaticMarkup(<LiveRow {...base} hasFace />);
    expect(faced).toContain("live-dots");
    expect(faced).not.toContain('class="mascot');
  });
});
