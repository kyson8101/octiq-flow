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
    settings.hear("c", { access: "auto" });
    await settings.chooseAccess("c", "chat:c", "pi", "edits", "full");
    expect(sent[0]).toMatchObject({ seen: "auto" });
  });

  it("is what the control showed when that is not what was last heard", async () => {
    const { sent, settings } = host();
    settings.hear("c", { access: "read" });
    await settings.chooseAccess("c", "chat:c", "claude", "full", "full");
    expect(sent[0]).toMatchObject({ seen: "full" });
  });

  it("is the choice before it, not the row, for two choices in a row", async () => {
    const { sent, settings } = host();
    settings.hear("c", { modelId: "claude:opus" });
    const first = settings.chooseRuntime("c", "chat:c", { modelId: "claude:sonnet" }, { modelId: "claude:opus", effort: "high" });
    const second = settings.chooseRuntime("c", "chat:c", { modelId: "claude:haiku" }, { modelId: "claude:sonnet", effort: "high" });
    await Promise.all([first, second]);
    expect(sent[1]).toMatchObject({ seenModelId: "claude:sonnet" });
  });

  it("goes back after a raise that could not be recorded", async () => {
    let fail = true;
    const { sent, settings } = host(() => { if (fail) throw new Error(`${NOT_RAISED}away`); return null; });
    settings.hear("c", { access: "read" });
    await expect(settings.chooseAccess("c", "chat:c", "claude", "read", "full")).rejects.toThrow();
    fail = false;
    await settings.chooseAccess("c", "chat:c", "pi", "read", "full");
    expect(sent[1]).toMatchObject({ seen: "read" });
  });
});

describe("what a row changes on the page", () => {
  it("is only what changed there, and not the field being chosen", async () => {
    let release = () => {};
    const settings = createChatSettings(() => new Promise((resolve) => { release = () => resolve(null); }));
    expect(settings.hear("c", { access: "full", effort: "high" })).toEqual({ access: "full", effort: "high" });
    expect(settings.hear("c", { access: "full", effort: "high" })).toBeNull();
    const choosing = settings.chooseAccess("c", "chat:c", "claude", "full", "read");
    expect(settings.hear("c", { access: "edits", effort: "low" })).toEqual({ effort: "low" });
    release();
    await choosing;
    expect(settings.hear("c", { access: "edits" })).toEqual({ access: "edits" });
  });

  it("says nothing for a backend from before the command", async () => {
    const { settings } = host(() => { throw new Error("'chat_choose_runtime' is not available on this backend"); });
    await expect(settings.chooseRuntime("c", "chat:c", { effort: "low" }, { modelId: "claude:opus", effort: "high" })).resolves.toBeNull();
  });
});
