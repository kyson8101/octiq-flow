// Where the transcript draws a step list. Which list follows the bottom is
// decided and tested in lib/stepList; this is that it is asked.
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

const list = (id: string, status: string): Message => ({
  id, role: "assistant", streaming: false, blocks: [{
    kind: "tool", id: `call-${id}`, name: "TodoWrite", argsJson: "", state: "done",
    args: { todos: [{ content: "Build the panel", status }] },
  }],
});
const asked: Message = { id: "u1", role: "user", streaming: false, blocks: [{ kind: "text", text: "Where are we?" }] };
const running: Message = { id: "a2", role: "assistant", streaming: true, blocks: [
  { kind: "text", text: "Still building." },
  { kind: "tool", id: "bash", name: "Bash", argsJson: "", args: { command: "pnpm test" }, state: "running" },
] };
const liveTurn = { background: [], robot: "sonnet" as const };

const count = (html: string, part: string) => html.split(part).length - 1;

describe("the chat's step card", () => {
  const messages = [list("a1", "in_progress"), asked, running];
  const props = { messages, liveTurn, tail: <div className="tail-card">Allow?</div> };

  it("is drawn once, after the newest message, the tail cards and the live row", () => {
    const html = renderToStaticMarkup(<MessageList {...props} busy />);
    expect(count(html, "step-card")).toBe(1);
    const at = html.indexOf("step-card");
    for (const above of ["Still building.", "tail-card", 'class="live-row"']) {
      expect(html.indexOf(above)).toBeGreaterThan(-1);
      expect(at).toBeGreaterThan(html.indexOf(above));
    }
    expect(html).toContain("step-mark is-live");
  });

  it("does not spin while the chat waits on the person or has stopped", () => {
    for (const html of [
      renderToStaticMarkup(<MessageList {...props} busy waiting="approval" />),
      renderToStaticMarkup(<MessageList {...props} busy={false} />),
    ]) {
      expect(count(html, "step-card")).toBe(1);
      expect(html).not.toContain("is-live");
    }
  });

  it("stands at the turn that finished it, before what came after", () => {
    const html = renderToStaticMarkup(<MessageList messages={[list("a1", "completed"), asked]} busy={false} />);
    expect(count(html, "step-card")).toBe(1);
    expect(html.indexOf("step-card")).toBeLessThan(html.indexOf("Where are we?"));
  });

  it("stays at its call in a past window", () => {
    const html = renderToStaticMarkup(
      <MessageList messages={[list("a1", "in_progress"), asked]} busy={false} onLoadLatest={async () => {}} />);
    expect(count(html, "step-card")).toBe(1);
    expect(html.indexOf("step-card")).toBeLessThan(html.indexOf("Where are we?"));
  });
});
