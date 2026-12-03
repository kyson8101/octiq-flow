import { describe, expect, it } from "vitest";
import { bangCommand, opensCommand } from "./bangCommand";

describe("a message that starts with !", () => {
  it("is the command after the ! and one space", () => {
    expect(bangCommand("! git status")).toBe("git status");
    expect(bangCommand("  !git status\n")).toBe("git status");
    expect(bangCommand("!  indented")).toBe(" indented");
    expect(bangCommand("! cd /srv\r\ngit pull")).toBe("cd /srv\ngit pull");
  });
  it("is not a command with nothing to run, or when someone is only writing", () => {
    for (const text of ["!", "! ", "!\ngit status", "!! wow", "!= means not equal",
      "![shot](/tmp/a.png)", "hello !", "wait! no", ""]) expect(bangCommand(text)).toBeNull();
  });
  it("is announced from the ! on, before any command is typed", () => {
    expect(opensCommand("!")).toBe(true);
    expect(opensCommand("!!")).toBe(false);
    expect(opensCommand("say !")).toBe(false);
  });
});
