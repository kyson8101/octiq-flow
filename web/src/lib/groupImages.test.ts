import { describe, expect, it } from "vitest";

import { groupImages, groupSummary, type Tool } from "./toolGroups";

const call = (id: string, name: string, args: unknown, state: Tool["state"] = "done"): Tool =>
  ({ kind: "tool", id, name, argsJson: "", args, state });
const read = (path: string, state: Tool["state"] = "done") => call(path, "Read", { file_path: path }, state);

describe("the pictures of a run", () => {
  it("stops at three, each once", () => {
    const three = [read("/a/1.png"), read("/a/2.jpg"), read("/a/1.png"), read("/a/3.webp")];
    expect(groupImages(three)).toEqual(["/a/1.png", "/a/2.jpg", "/a/3.webp"]);
    expect(groupImages([...three, read("/a/4.gif")])).toEqual(["/a/1.png", "/a/2.jpg", "/a/3.webp"]);
  });

  it("takes pictures written or changed, not deleted, failed or still running ones", () => {
    expect(groupImages([
      call("w", "Write", { file_path: "/a/mark.svg" }),
      call("c", "file_change", { file_path: "/a/gone.png", changes: [{ path: "/a/gone.png", kind: "delete" }, { path: "/a/new.png", kind: { type: "add" } }] }),
      read("/a/missing.png", "error"),
      read("/a/pending.png", "running"),
      read("/a/notes.md"),
      call("b", "Bash", { command: "open /a/x.png" }),
    ])).toEqual(["/a/mark.svg", "/a/new.png"]);
  });
});

describe("naming the one picture a run read", () => {
  it("says its file name, from a Windows path too", () => {
    expect(groupSummary([read("C:\\Users\\k\\shots\\chk2.png")]).label).toBe("read chk2.png");
    expect(groupSummary([call("b", "Bash", { command: "ls" }), read("/tmp/chk2.png"), read("/tmp/chk2.png")]).label)
      .toBe("read chk2.png, ran a command");
  });

  it("keeps the usual words for two files or a file that is no picture", () => {
    expect(groupSummary([read("/a/1.png"), read("/a/2.png")]).label).toBe("read files");
    expect(groupSummary([read("/a/notes.md")]).label).toBe("read files");
  });
});
