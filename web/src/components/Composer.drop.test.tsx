// Files dropped on the composer, through the box's real handlers (see
// lib/__fixtures__/pressTree). Effects do not run there, so no receiver is
// bound and what arrives is read from the chat's draft.
import type { ComponentProps } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const refs = vi.hoisted(() => [] as { current: unknown }[]);
vi.mock("react", async (original) => {
  const stubbed = (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>());
  return { ...stubbed, useRef: (value: unknown) => { const ref = { current: value }; refs.push(ref); return ref; } };
});
const bridge = vi.hoisted(() => ({ invoke: vi.fn(), on: () => () => {}, state: "open" }));
vi.mock("../lib/bridge", () => ({ bridge }));
vi.mock("../lib/useCommittedCallback", () => ({ useCommittedCallback: (fn: unknown) => fn }));
vi.mock("./Background", () => ({ BackgroundNote: () => null, useHasRunningJob: () => false }));

import { Composer, MODELS, type Attachment } from "./Composer";
import { Drafts } from "../lib/drafts";
import { pasteSaveFor } from "../lib/pasteStore";
import { byTag, draw } from "../lib/__fixtures__/pressTree";

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 10));
const saved = () => bridge.invoke.mock.calls.filter(([cmd]) => cmd === "save_attachment").map(([, args]) => args.filename);

beforeEach(() => {
  refs.length = 0;
  bridge.state = "open";
  bridge.invoke.mockReset().mockImplementation(async (_cmd: string, args: { filename?: string }) => `/attachments/${args?.filename}`);
});

function box(over: Partial<ComponentProps<typeof Composer>> = {}) {
  const store = new Drafts<Attachment>();
  const props = {
    choice: MODELS.find((m) => m.agent === "claude")!, onChoice: () => {}, access: "auto", onAccess: () => {},
    effort: "high", onEffort: () => {}, lite: false, onLite: () => {}, onSend: () => {}, onStop: () => {},
    busy: false, session: "a", draftStore: store, ...over,
  } as ComponentProps<typeof Composer>;
  const tree = draw(Composer, props) as { props: Record<string, (event: unknown) => void> };
  /** The person opens another chat. */
  const move = () => refs.filter((ref) => ref.current === "a").forEach((ref) => { ref.current = "b"; });
  const attached = (chat: string) => {
    const draft = store.take(chat);
    store.keep(chat, draft);
    return draft.attached.map((a) => a.name);
  };
  return { tree, store, move, attached, error: () => pasteSaveFor(store, "a").error };
}

const drag = (files: File[], folders: string[] = []) => ({
  preventDefault: vi.fn(),
  dataTransfer: {
    types: ["Files"],
    files,
    items: [
      ...folders.map((name) => ({ kind: "file", webkitGetAsEntry: () => ({ isDirectory: true, name }), getAsFile: () => new File([], name) })),
      ...files.map((file) => ({ kind: "file", webkitGetAsEntry: () => ({ isDirectory: false }), getAsFile: () => file })),
    ],
  },
});

describe("files dropped on the composer", () => {
  it("are saved in the order dropped and put on the chat, a picture with its preview", async () => {
    const { tree, store, attached } = box();
    const event = drag([new File(["1"], "one.txt"), new File(["2"], "two.png", { type: "image/png" })]);
    tree.props.onDrop(event);
    await flush();
    expect(event.preventDefault).toHaveBeenCalled();
    expect(saved()).toEqual(["one.txt", "two.png"]);
    expect(attached("a")).toEqual(["one.txt", "two.png"]);
    expect(store.take("a").attached[1].url).toMatch(/^blob:/);
  });

  it("land on the chat they were dropped on after the person has moved to another, which holds its send until then", async () => {
    let finish!: (path: string) => void;
    bridge.invoke.mockImplementation(() => new Promise<string>((resolve) => { finish = resolve; }));
    const { tree, store, move, attached } = box();
    tree.props.onDrop(drag([new File(["1"], "slow.txt")]));
    await flush();
    expect(pasteSaveFor(store, "a").pending).toBe(1);
    move();
    finish("/attachments/slow.txt");
    await flush();
    expect(attached("a")).toEqual(["slow.txt"]);
    expect(attached("b")).toEqual([]);
    expect(pasteSaveFor(store, "a").pending).toBe(0);
  });

  it("keep files pasted with the keyboard on their own chat too", async () => {
    const { tree, move, attached } = box();
    const paste = byTag(tree as never, "textarea").props.onPaste as (event: unknown) => void;
    paste({ preventDefault: () => {}, clipboardData: { files: [new File(["1"], "clip.txt")] } });
    move();
    await flush();
    expect(attached("a")).toEqual(["clip.txt"]);
  });

  it("say which were refused and still attach the rest", async () => {
    const big = new File(["x"], "big.zip");
    Object.defineProperty(big, "size", { value: 12 * 1024 * 1024 + 1 });
    const { tree, attached, error } = box();
    tree.props.onDrop(drag([big, new File(["1"], "after.txt")], ["photos"]));
    await flush();
    expect(saved()).toEqual(["after.txt"]);
    expect(attached("a")).toEqual(["after.txt"]);
    // A file that did save does not wipe what was said about the ones before it.
    expect(error()).toContain("photos: a folder cannot be attached");
    expect(error()).toContain("big.zip: file is larger than 12 MB");
  });

  it("name a folder that came through looking like a file", async () => {
    const folder = new File([], "src");
    Object.defineProperty(folder, "arrayBuffer", { value: () => Promise.reject(new Error("NotFoundError")) });
    const { tree, error } = box();
    tree.props.onDrop(drag([folder]));
    await flush();
    expect(saved()).toEqual([]);
    expect(error()).toContain("src: could not be read (a folder cannot be attached)");
  });

  it.each([
    ["the chat cannot take messages", { disabled: true }, "open", "This chat is unavailable"],
    ["there is no connection", {}, "closed", "Connection is not open"],
  ])("save nothing and say why when %s", async (_why, over, state, words) => {
    bridge.state = state;
    const { tree, attached, error } = box(over);
    const event = drag([new File(["1"], "one.txt")]);
    tree.props.onDrop(event);
    await flush();
    expect(event.preventDefault).toHaveBeenCalled();
    expect(saved()).toEqual([]);
    expect(attached("a")).toEqual([]);
    expect(error()).toContain(words);
  });

  it("leave dragged words to the text box", async () => {
    const { tree } = box();
    const event = { preventDefault: vi.fn(), dataTransfer: { types: ["text/plain"], files: [], items: [] } };
    tree.props.onDragOver(event);
    tree.props.onDrop(event);
    await flush();
    expect(event.preventDefault).not.toHaveBeenCalled();
    expect(saved()).toEqual([]);
  });
});
