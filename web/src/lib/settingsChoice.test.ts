import { describe, expect, it } from "vitest";
import { createChatSettings } from "./settingsChoice";
import { NOT_RAISED } from "./accessRaise";

const host = (answer: (cmd: string) => unknown = () => null) => {
  const sent: Record<string, unknown>[] = [];
  return { sent, settings: createChatSettings(async (cmd, args) => { sent.push(args); return answer(cmd); }) };
};

describe("what a choice says it saw", () => {
  it("is the level heard when the control showed a narrower one for this provider", async () => {
    const { sent, settings } = host();
    settings.hear("c", "auto");
    await settings.chooseAccess("c", "chat:c", "pi", "edits", "full");
    expect(sent[0]).toMatchObject({ seen: "auto" });
  });

  it("is what the control showed when that is not what was last heard", async () => {
    const { sent, settings } = host();
    settings.hear("c", "read");
    await settings.chooseAccess("c", "chat:c", "claude", "full", "full");
    expect(sent[0]).toMatchObject({ seen: "full" });
  });

  it("is the choice before it, not the row, for two choices in a row", async () => {
    const { sent, settings } = host();
    settings.hear("c", "full");
    const first = settings.chooseAccess("c", "chat:c", "claude", "full", "edits");
    const second = settings.chooseAccess("c", "chat:c", "claude", "edits", "read");
    await Promise.all([first, second]);
    expect(sent[1]).toMatchObject({ seen: "edits" });
  });

  it("goes back after a raise that could not be recorded", async () => {
    let fail = true;
    const { sent, settings } = host(() => { if (fail) throw new Error(`${NOT_RAISED}away`); return null; });
    settings.hear("c", "read");
    await expect(settings.chooseAccess("c", "chat:c", "claude", "read", "full")).rejects.toThrow();
    fail = false;
    await settings.chooseAccess("c", "chat:c", "pi", "read", "full");
    expect(sent[1]).toMatchObject({ seen: "read" });
  });
});

describe("what a row changes on the page", () => {
  it("is only a level that changed there, and not while one is being chosen", async () => {
    let release = () => {};
    const settings = createChatSettings(() => new Promise((resolve) => { release = () => resolve(null); }));
    expect(settings.hear("c", "full")).toBe("full");
    expect(settings.hear("c", "full")).toBeNull();
    const choosing = settings.chooseAccess("c", "chat:c", "claude", "full", "read");
    expect(settings.hear("c", "edits")).toBeNull();
    release();
    await choosing;
    expect(settings.hear("c", "edits")).toBe("edits");
  });
});
