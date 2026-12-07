// Where the live row is drawn: the end of the transcript, and nowhere else.
import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

vi.mock("./Thumb", () => ({ SentFiles: () => null }));
vi.mock("../lib/bridge", () => ({ bridge: { invoke: async () => [] } }));
vi.mock("../lib/pathStore", () => ({
  knownPath: () => undefined,
  askPaths: () => {},
  subscribePaths: () => () => {},
}));

import type { Message } from "../lib/chat";
import { MessageList } from "./MessageList";

const messages: Message[] = [
  { id: "m1", role: "assistant", blocks: [{ kind: "tool", id: "toolu_1", name: "Bash", argsJson: "", args: { command: "pnpm test", description: "Run the web tests" }, state: "running" }], streaming: true },
];
const liveTurn = { background: [], robot: "sonnet" as const };

describe("a running turn", () => {
  it("ends with the live row, and a turn that ended has none", () => {
    const running = renderToStaticMarkup(<MessageList messages={messages} busy liveTurn={liveTurn} />);
    expect(running.match(/class="live-row"/g)).toHaveLength(1);
    expect(running).toContain('<span class="live-label" title="Run the web tests">Run the web tests</span>');
    // The row names the call, so the styles hide the other two places that did.
    expect(running).toContain('data-live="call"');
    const ended = renderToStaticMarkup(<MessageList messages={messages} busy={false} />);
    expect(ended).not.toContain("live-row");
    expect(ended).not.toContain("data-live");
  });
});
