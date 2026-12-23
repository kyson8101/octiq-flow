// The compaction that is RUNNING, and the robot packing its history away.
//
// Its own file for the reason the sibling notice/room files give: the big
// `MessageList.test.tsx` belongs to other work in flight.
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

const compacted: Message = {
  id: "m1",
  role: "assistant",
  blocks: [{ kind: "compacted", text: "", trigger: "manual" }],
  streaming: false,
};

describe("a compaction while it runs", () => {
  it("draws the packing scene over the words", () => {
    // The one wait with nothing to report: no text, no tool card, no token
    // count. The robot at work is the whole of what the row can show.
    const html = renderToStaticMarkup(
      <MessageList messages={[]} busy={true} compactingSince={Date.now()} />,
    );

    expect(html).toContain("packing-scene");
    expect(html).toContain("summarising history to make room");
  });

  it("says a long wait in minutes, and never rolls the clock", () => {
    const html = renderToStaticMarkup(
      <MessageList messages={[]} busy={true} compactingSince={Date.now() - 70_000} />,
    );
    expect(html).toContain('<span class="compacted-facts">1m 10s</span>');
  });

  it("keeps it off the reader that cannot see it", () => {
    // Decoration on a row that already says what is happening in words.
    const html = renderToStaticMarkup(
      <MessageList messages={[]} busy={true} compactingSince={Date.now()} />,
    );

    expect(html).toMatch(/<canvas class="packing-scene"[^>]*aria-hidden="true"/);
  });
});

describe("a compaction that has finished", () => {
  it("leaves the rule behind without the scene", () => {
    // The boundary and the running row are one shape on purpose, so the only
    // thing that must not survive the end of the work is the movement.
    const html = renderToStaticMarkup(<MessageList messages={[compacted]} busy={false} />);

    expect(html).toContain("compacted-line");
    expect(html).not.toContain("packing");
  });
});
