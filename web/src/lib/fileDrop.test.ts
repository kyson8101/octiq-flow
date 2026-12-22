import { describe, expect, it, vi } from "vitest";

vi.mock("react", async (original) =>
  (await import("./__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));

import { droppedFiles, guardFileDrops } from "./fileDrop";
import { useFileDrop } from "./useFileDrop";
import { draw, sets } from "./__fixtures__/pressTree";

/** A page as far as its listeners go. */
function page() {
  const listeners = new Map<string, (event: unknown) => void>();
  const undo = guardFileDrops({
    addEventListener: (type: string, fn: unknown) => listeners.set(type, fn as (event: unknown) => void),
    removeEventListener: (type: string) => listeners.delete(type),
  } as never);
  const send = (type: string, types: string[], defaultPrevented = false) => {
    const event = { defaultPrevented, preventDefault: vi.fn(), dataTransfer: { types, dropEffect: "copy" } };
    listeners.get(type)?.(event);
    return event;
  };
  return { send, undo, listeners };
}

describe("a file dropped beside the composer", () => {
  it("is refused, so the browser does not open it", () => {
    const { send } = page();
    const over = send("dragover", ["Files"]);
    expect(over.preventDefault).toHaveBeenCalled();
    expect(over.dataTransfer.dropEffect).toBe("none");
    expect(send("drop", ["Files"]).preventDefault).toHaveBeenCalled();
  });

  it("is not taken from a box that already claimed it", () => {
    expect(page().send("dragover", ["Files"], true).dataTransfer.dropEffect).toBe("copy");
  });

  it("leaves a drag with no file alone", () => {
    const { send } = page();
    expect(send("dragover", ["text/plain"]).preventDefault).not.toHaveBeenCalled();
    expect(send("drop", ["text/uri-list"]).preventDefault).not.toHaveBeenCalled();
  });

  it("stops listening when undone", () => {
    const { undo, listeners } = page();
    undo();
    expect(listeners.size).toBe(0);
  });
});

it("reads the plain file list where a browser gives no items", () => {
  const file = new File(["1"], "one.txt");
  expect(droppedFiles({ items: [], files: [file] } as never)).toEqual({ files: [file], folders: [] });
});

describe("the drop state", () => {
  const box = { left: 10, top: 100, right: 210, bottom: 200 };
  /** The leave events that put the drop state out. */
  function leaves(over: { relatedTarget: unknown; clientX?: number; clientY?: number }) {
    let handlers!: ReturnType<typeof useFileDrop>["handlers"];
    draw(() => { handlers = useFileDrop(() => {}).handlers; return null; }, {});
    handlers.onDragLeave({
      clientX: 50, clientY: 150, ...over,
      currentTarget: { contains: (node: unknown) => node === "child", getBoundingClientRect: () => box },
    } as never);
    return sets.some((set) => set.value === false);
  }

  it("stays while the drag crosses from one child to the next", () => {
    expect(leaves({ relatedTarget: "child" })).toBe(false);
    // A browser that names nowhere: the pointer is still inside the box.
    expect(leaves({ relatedTarget: null })).toBe(false);
  });

  it("goes when the drag leaves the box", () => {
    expect(leaves({ relatedTarget: "elsewhere" })).toBe(true);
    expect(leaves({ relatedTarget: null, clientY: 100 })).toBe(true);
    expect(leaves({ relatedTarget: null, clientX: 210 })).toBe(true);
  });
});
