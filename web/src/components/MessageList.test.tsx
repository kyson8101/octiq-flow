import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

// The bubble's attachment strip talks to the server, and that module opens the
// socket the moment it is imported — which there is no point doing to render
// some markup. Nothing here sends a file.
vi.mock("./Thumb", () => ({ SentFiles: () => null }));
// Same for the socket itself, which a reply's clickable paths now reach
// through to ask whether a file exists. Rendered on the server, none of them
// gets as far as asking.
vi.mock("../lib/bridge", () => ({ bridge: { invoke: async () => [] } }));
// Which paths "exist", for the tests below. The real store answers over the
// socket and only after an effect has run, neither of which a server render
// does — so the answers are put in by hand.
const resolved = vi.hoisted(() => new Map<string, string>());
vi.mock("../lib/pathStore", () => ({
  knownPath: (raw: string) => resolved.get(raw),
  askPaths: () => {},
  subscribePaths: () => () => {},
}));
import type { Message } from "../lib/chat";
import { TerminalRunContext } from "./RunCommand";
import { AgentTranscript, MessageList } from "./MessageList";

const said = (text: string): Message => ({
  id: "u0",
  role: "user",
  blocks: [{ kind: "text", text }],
  streaming: false,
});

const render = (...messages: Message[]) =>
  renderToStaticMarkup(<MessageList messages={messages} busy={false} />);

/** A pasted json, the case this exists for. */
const json = JSON.stringify(
  { items: Array.from({ length: 40 }, (_, i) => ({ id: i, name: `row ${i}` })) },
  null,
  2,
);

describe("a long message of your own", () => {
  it("is cut, with a way to see the rest", () => {
    const html = render(said(json));

    expect(html).toContain("show more");
    expect(html).not.toContain("row 39");
  });

  it("is cut on its own, not together with the message next to it", () => {
    const html = render(said(json), said(json));

    expect(html.match(/show more/g)).toHaveLength(2);
  });

  it("leaves a short message alone", () => {
    const html = render(said("what does this do?"));

    expect(html).toContain("what does this do?");
    expect(html).not.toContain("show more");
  });
});

describe("copying a message of your own", () => {
  it("offers a copy, the same one a reply has", () => {
    const html = render(said("what does this do?"));

    expect(html).toContain("msg-copy");
    expect(html).toContain("Copy this message");
  });

  it("still offers it on a message too long to be shown whole", () => {
    // The button takes the WHOLE message, not the head the bubble is cut to,
    // which is the case a copy is worth most: a pasted log you cannot select.
    const html = render(said(json));

    expect(html).toContain("show more");
    expect(html).toContain("msg-copy");
  });

  it("sits under the bubble rather than inside it", () => {
    // Inside the tinted bubble it reads as part of what you said. The bubble
    // is .msg-body, so the row has to come after that element has closed.
    const html = render(said("what does this do?"));
    const bubble = html.indexOf('class="msg-body"');
    const foot = html.indexOf('class="message-delivery"');

    expect(bubble).toBeGreaterThan(-1);
    expect(foot).toBeGreaterThan(-1);
    expect(html.slice(bubble, foot)).toContain("</div>");
  });

  it("says nothing to copy when there are no words to take", () => {
    expect(render(said(""))).not.toContain("msg-copy");
  });
});

describe("the working dots", () => {
  const at = (busy: boolean) =>
    renderToStaticMarkup(<MessageList messages={[said("read that file")]} busy={busy} />);

  it("do not sit at the foot of the transcript, busy or not", () => {
    // The status line above the composer says "still going" already, with the
    // time and the token count attached. A second pulse a few pixels under it
    // was the same news twice, and it is the half with less to say.
    expect(at(true)).not.toContain('aria-label="working"');
    expect(at(false)).not.toContain('aria-label="working"');
  });

  it("take no row with them, so the transcript cannot jump", () => {
    // The slot existed to stop the transcript stepping as the dots came and
    // went once per tool call. Nothing comes or goes there now.
    expect(at(true)).not.toContain("dots-slot");
    expect(at(false)).not.toContain("dots-slot");
  });

  it("still fill a streaming bubble that has arrived empty", () => {
    // The one place they are not redundant: a bubble that exists with nothing
    // in it yet. This never overlapped the foot-of-transcript pair — that one
    // required no message to be streaming at all.
    const opening: Message = { id: "a0", role: "assistant", blocks: [], streaming: true };
    expect(renderToStaticMarkup(<MessageList messages={[opening]} busy />)).toContain(
      'aria-label="working"',
    );
  });
});

describe("Codex progress", () => {
  it("shows only the latest update live and folds the earlier ones", () => {
    const message: Message = {
      id: "a-progress",
      role: "assistant",
      blocks: [],
      progress: ["Started the review.", "Found the affected handler."],
      codexCandidate: "The targeted tests are running.",
      streaming: true,
    };
    const html = renderToStaticMarkup(<MessageList messages={[message]} busy />);

    expect(html).toContain('role="status"');
    expect(html).toContain("The targeted tests are running.");
    expect(html).toContain("2 earlier progress updates");
    expect(html).toContain("Oldest first");
    expect(html).toContain("Latest update");
    expect(html.indexOf("Started the review.")).toBeLessThan(
      html.indexOf("The targeted tests are running."),
    );
    expect(html).not.toContain('<details class="agent-progress-log" open=""');
  });

  it("folds every settled progress update while keeping the final answer", () => {
    const message: Message = {
      id: "a-progress", role: "assistant", streaming: false,
      blocks: [{ kind: "text", text: "Updated and verified." }],
      progress: ["Started the review.", "The targeted tests are running."],
    };
    const html = renderToStaticMarkup(<MessageList messages={[message]} busy={false} />);
    expect(html).toContain('class="turn-work-head" aria-expanded="false"');
    expect(html).not.toContain("Started the review.");
    expect(html).not.toContain("The targeted tests are running.");
    expect(html).not.toContain('role="status"');
    expect(html).toContain("Updated and verified.");
  });

  it("folds a lone settled progress update", () => {
    const message: Message = {
      id: "a-progress",
      role: "assistant",
      blocks: [{ kind: "text", text: "Done." }],
      progress: ["Checked the config."],
      streaming: false,
    };
    const html = renderToStaticMarkup(<MessageList messages={[message]} busy={false} />);

    expect(html).not.toContain("<details");
    expect(html).toContain("turn-work-head");
    expect(html).not.toContain("Checked the config.");
  });

  it("makes an opened progress history its own keyboard-scrollable region", () => {
    const message: Message = {
      id: "a-progress",
      role: "assistant",
      blocks: [{ kind: "text", text: "Done." }],
      progress: Array.from({ length: 20 }, (_, index) => `Progress update ${index + 1}.`),
      streaming: true,
    };
    const html = renderToStaticMarkup(<MessageList messages={[message]} busy />);

    expect(html).toContain('<ol class="agent-progress-list"');
    expect(html).toContain('class="agent-progress-items"');
    expect(html).toContain('role="region"');
    expect(html).toContain('aria-label="Progress history, oldest first"');
    expect(html).toContain('tabindex="0"');
  });
});

describe("a Task card", () => {
  const started: Message = {
    id: "a-task",
    role: "assistant",
    blocks: [
      {
        kind: "tool",
        id: "tool-task",
        name: "Task",
        argsJson: "",
        args: { description: "Review the change" },
        state: "done",
      },
    ],
    streaming: false,
  };

  it("opens its matching read-only agent run instead of an inline transcript", () => {
    const html = renderToStaticMarkup(
      <MessageList
        messages={[started]}
        busy={false}
        agentByTool={new Map([["tool-task", "agent-run"]])}
        onOpenAgent={() => {}}
      />,
    );

    expect(html).toContain('aria-label="Open read-only agent chat"');
    expect(html).not.toContain("tool-agent");
  });
});

describe("a turn the reader stopped", () => {
  const answered = (id: string, text: string): Message => ({
    id,
    role: "assistant",
    blocks: [{ kind: "text", text }],
    streaming: false,
  });

  const transcript = (stoppedAt?: string) =>
    renderToStaticMarkup(
      <MessageList
        messages={[{ ...said("read that file"), id: "u1" }, answered("a1", "Let me look at")]}
        busy={false}
        stoppedAt={stoppedAt}
      />,
    );

  it("draws the line the answer stops on, once, and says who stopped it", () => {
    const html = transcript("a1");

    expect(html).toContain("You stopped this");
    expect(html.match(/stopmark-label/g)).toHaveLength(1);
  });

  it("draws nothing at all when the turn ran to its own end", () => {
    expect(transcript()).not.toContain("stopmark");
  });
});

describe("a file path in a reply", () => {
  const replied = (text: string): Message => ({
    id: "a1",
    role: "assistant",
    blocks: [{ kind: "text", text }],
    streaming: false,
  });

  const reply = (text: string) =>
    renderToStaticMarkup(<MessageList messages={[replied(text)]} busy={false} />);

  it("is marked, and the marker is a component rather than a stray tag", () => {
    const html = reply("I changed web/src/lib/files.ts today");

    // The plugin's marker element must never reach the page. Seeing it here
    // would mean react-markdown rendered the tag name instead of ProsePath.
    expect(html).not.toContain("octiq-path");
    expect(html).toContain("web/src/lib/files.ts");
  });

  it("stays plain words until the backend says the file exists", () => {
    // A path nothing has resolved is still only a guess, and a guess must not
    // look clickable.
    expect(reply("look at nowhere/gone.rs")).not.toContain("prose-path");
  });

  it("becomes something to click once it has", () => {
    resolved.set("src/main.rs", "/repo/src/main.rs");
    const html = reply("look at src/main.rs");

    expect(html).toContain("prose-path");
    expect(html).toContain("/repo/src/main.rs");
    expect(html).toContain('aria-label="Copy path: /repo/src/main.rs"');
    expect(html).toContain('aria-label="Open in OctiqFlow: /repo/src/main.rs"');
    resolved.clear();
  });

  it("keeps a path written in backticks looking like code", () => {
    resolved.set("web/src/App.tsx", "/repo/web/src/App.tsx");
    expect(reply("see `web/src/App.tsx`")).toContain("prose-path is-code");
    resolved.clear();
  });

  it("draws the picture itself when the file is one", () => {
    resolved.set("bible/ref.png", "/repo/bible/ref.png");
    const html = reply("got it: bible/ref.png");

    // The name stays a link, and the picture goes under it.
    expect(html).toContain("prose-path");
    expect(html).toContain("prose-shot");
    resolved.clear();
  });

  it("cuts a picture's path down to its name, keeping the rest in reach", () => {
    const full = "/Users/kyson/lab/starfall-variants-archive/characters/aria-roster-v1-cut.png";
    resolved.set(full, full);
    const html = reply(`3 张随机 PNG: ${full}`);

    // Four centred lines of folders, for a file the reader can see.
    expect(html).toContain(">aria-roster-v1-cut.png<");
    expect(html).not.toContain(">/Users/kyson/lab/starfall-variants-archive");
    // Still the whole thing on a long press.
    expect(html).toContain(`title="${full}"`);
    resolved.clear();
  });

  it("leaves every other kind of file worded as the reply wrote it", () => {
    resolved.set("web/src/lib/files.ts", "/repo/web/src/lib/files.ts");
    expect(reply("I changed web/src/lib/files.ts")).toContain(">web/src/lib/files.ts<");
    resolved.clear();
  });

  it("draws no picture for a file that is not one", () => {
    resolved.set("src/main.rs", "/repo/src/main.rs");
    expect(reply("look at src/main.rs")).not.toContain("prose-shot");
    resolved.clear();
  });

  it("draws no picture for a name that turned out not to be a file", () => {
    expect(reply("something like screenshot.png would do")).not.toContain("prose-shot");
  });
});

describe("a visualization reference in a reply", () => {
  const reply = (text: string) =>
    renderToStaticMarkup(
      <MessageList
        messages={[
          { id: "a1", role: "assistant", blocks: [{ kind: "text", text }], streaming: false },
        ]}
        busy={false}
      />,
    );

  it("becomes one inline surface instead of showing protocol glyphs and a path button", () => {
    const reference =
      'visualize{"path":"/Users/kyson/lab/ch3-prose-review.html","title":"Review"}';
    const html = reply(reference);

    expect(html).toContain("visualization-link");
    expect(html).toContain("Review");
    expect(html).not.toContain("visualize");
    expect(html).not.toContain("prose-path");
  });

  it("keeps the prose before a reference and renders the reference separately", () => {
    const reference = 'visualize{"path":"/repo/review.html"}';
    const html = reply(`The review is ready.\n\n${reference}`);

    expect(html).toContain("The review is ready.");
    expect(html).toContain("visualization-link");
    expect(html).not.toContain("visualize");
  });

  it("leaves a malformed reference visible instead of guessing what it meant", () => {
    const html = reply('visualize{"path":"relative.html"}');

    expect(html).not.toContain("visualization-link");
    expect(html).toContain("visualize");
  });
});

describe("a table in a reply", () => {
  const replied = (text: string): Message => ({
    id: "a1",
    role: "assistant",
    blocks: [{ kind: "text", text }],
    streaming: false,
  });

  const reply = (text: string) =>
    renderToStaticMarkup(<MessageList messages={[replied(text)]} busy={false} />);

  const table = [
    "| file | lines | why |",
    "| --- | ---: | --- |",
    "| styles.css | 5020 | the whole look |",
    "| pty.rs | 900 | the bridge |",
  ].join("\n");

  it("sits in a box of its own, so a wide one can be scrolled to", () => {
    // The transcript scrolls one way only — `.msgs` is `overflow-x: hidden` —
    // so a table wider than the column is simply CUT unless it brings its own
    // sideways scroll. This wrapper is what brings it.
    const html = reply(table);
    const box = html.indexOf("prose-table");

    expect(box).toBeGreaterThan(-1);
    expect(html.indexOf("<table")).toBeGreaterThan(box);
  });

  it("keeps the alignment the markdown asked for", () => {
    // `---:` is how an agent says "this column is numbers". Losing it puts a
    // column of figures back on the left, where they no longer line up.
    expect(reply(table)).toContain("text-align:right");
  });
});


describe("Run on a reply's shell fence", () => {
  const reply = (text: string): Message => ({ id: "shell-reply", role: "assistant", streaming: false, blocks: [{ kind: "text", text }] });
  const withTerminal = (text: string) => renderToStaticMarkup(
    <TerminalRunContext.Provider value={{ folder: "/work/chat", run: () => {} }}>
      <MessageList messages={[reply(text)]} busy={false} />
    </TerminalRunContext.Provider>,
  );
  it("never inherits Run into a subagent's transcript", () => {
    const message = { ...reply("```sh\npwd\n```"), parent: "tool-agent" };
    const html = renderToStaticMarkup(<TerminalRunContext.Provider value={{ folder: "/work/chat", run: () => {} }}>
      <AgentTranscript messages={[message]} parent="tool-agent" />
    </TerminalRunContext.Provider>);
    expect(html).toContain("code-copy");
    expect(html).not.toContain("code-run");
  });
  it("checks closure for each fence inside blockquotes and lists", () => {
    for (const text of [
      "> ```bash\n> printf partial",
      "> > ~~~~sh\n> > pwd",
      "- step\n\n  ```bash\n  pwd",
      "> - step\n>\n>   ```zsh\n>   pwd",
      "> ```bash\n> pwd\n\nOutside",
      "> ```bash\n> echo \"```\"",
      "> ```bash\n> pwd\n> > ```",
    ]) expect(withTerminal(text)).not.toContain("code-run");
    for (const text of [
      "> ```bash\n> pwd\n> ```",
      "> > ~~~~sh\n> > pwd\n> > ~~~~",
      "- step\n\n  ```bash\n  pwd\n  ```",
      "> - step\n>\n>   ```zsh\n>   pwd\n>   ```",
      "> ```bash\r\n> pwd\r\n> ```",
    ]) expect(withTerminal(text)).toContain("code-run");
    const mixed = "> ```sh\n> pwd\n> ```\n>\n> ```bash\n> partial";
    expect(withTerminal(mixed).match(/code-run/g)).toHaveLength(1);
  });
  it("offers no Run for ambiguous console output", () => {
    expect(withTerminal("```console\npwd\n/tmp\n```")).not.toContain("code-run");
    expect(withTerminal("```console\n$ echo 'unfinished\n```")).not.toContain("code-run");
  });
  it("requires a closed shell fence and a terminal capability", () => {
    for (const lang of ["bash", "sh", "zsh", "shell", "console"]) {
      const text = `\`\`\`${lang}\n${lang === "console" ? "$ " : ""}printf hello\n\`\`\``;
      expect(withTerminal(text)).toContain("code-run");
      expect(render(reply(text))).not.toContain("code-run");
    }
    for (const text of ["```bash\nprintf hello", "```js\nprintf hello\n```", "```bash\n\n```"])
      expect(withTerminal(text)).not.toContain("code-run");
  });
  it("offers the same Run on a closed text or unlabelled fence that reads as shell", () => {
    for (const text of ["```text\ncd /srv/app\ngit status\n```", "```\ncd /srv/app\ngit status\n```"])
      expect(withTerminal(text)).toContain("code-run");
    for (const text of [
      "```text\ngit status",
      "```text\nBuild finished in 4s\n```",
      "```c++\ngit status\n```",
      "```python\ngit status\n```",
    ]) expect(withTerminal(text)).not.toContain("code-run");
  });
});

describe("a message of yours that starts with !", () => {
  it("is drawn as the command, without the !", () => {
    const html = render(said("! git status"));
    expect(html).toContain('class="user-command-text">git status</code>');
    expect(html).not.toContain("! git status");
  });
  it("leaves any other message as prose", () => {
    const html = render(said("hello !"));
    expect(html).toContain("hello !");
    expect(html).not.toContain("user-command");
  });
});

describe("finished work at desktop and phone widths", () => {
  it.each([1280, 390])("renders one folded row and the complete final reply at %ipx", (width) => {
    const messages: Message[] = [said("Review this"), {
      id: "work", role: "assistant", streaming: false,
      blocks: [{ kind: "text", text: "Interim update" }, {
        kind: "tool", id: "command", name: "Bash", argsJson: "", args: { command: "pnpm test" }, state: "error",
      }],
    }, {
      id: "answer", role: "assistant", streaming: false,
      turnEnd: { status: "completed", durationMs: 372000 },
      blocks: [{ kind: "notice", text: "Recovered chat notice" }, { kind: "compacted", text: "context" },
        { kind: "tool", id: "skill", name: "Skill", state: "done", args: { skill: "test-skill" }, argsJson: "" },
        { kind: "text", text: 'Final reply\n\n```octiq-diagram\n{"rows":[[{"title":"Visible result"}]]}\n```' }],
    }];
    const html = renderToStaticMarkup(<div style={{ width }}><MessageList messages={messages} busy={false} /></div>);
    expect(html.match(/class="turn-work-head"/g)).toHaveLength(1);
    expect(html).toContain("Worked 6m 12s · 1 command");
    expect(html).toContain("1 failed");
    expect(html).not.toContain("is-danger");
    expect(html).not.toContain("Interim update");
    expect(html).toContain("Recovered chat notice");
    expect(html).toContain("history summarised to make room");
    expect(html).toContain("test-skill");
    expect(html).toContain("Final reply");
    expect(html).toContain("Visible result");
  });
});

it("keeps the last progress prose visible when Codex ended without final text", () => {
  const html = renderToStaticMarkup(<MessageList messages={[{
    id: "empty-final", role: "assistant", streaming: false, blocks: [],
    progress: ["Earlier update", "Latest finding"], turnEnd: { status: "failed" },
  }]} busy={false} />);
  expect(html).toContain("turn-work-head");
  expect(html).not.toContain("Earlier update");
  expect(html).toContain("Latest finding");
});
