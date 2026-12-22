import { describe, expect, it, vi } from "vitest";

vi.mock("./bridge", () => ({ bridge: { invoke: async () => [] } }));
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
import { readDeskRoute, readTaskBrief } from "./taskBrief";
import {
  conversationRecipient, conversationRecipients, leadOnly, leadSettings, sharedProject, teamModelLabel, teamModels,
  type TeamAgent,
} from "./agentsMode";
import { titleFrom } from "./store";
import { RecipientPicker } from "../components/AgentsSettings";
import type { Message } from "./chat";

const BRIEFED = "Fix the login bug\n\n=== OctiqFlow agents mode ===\nLead: Ada\n\nYou are Ada…";

const ada: TeamAgent = {
  id: "agent_1", name: "Ada", role: "reviews code", agent: "claude", model: "opus",
  effort: "high", access: "auto", createdAt: 1, updatedAt: 1,
};

describe("agents mode", () => {
  it("separates only the host route receipt at the end of the brief", () => {
    const receipt = "\n\n(Opened by Front desk, the person's front desk, once the person confirmed it.)";
    expect(readDeskRoute("Resume roadmap" + receipt)).toEqual({ text: "Resume roadmap", desk: "Front desk" });
    expect(readDeskRoute("Resume roadmap")).toBeUndefined();
    expect(readDeskRoute("Quoted" + receipt + " extra words")).toBeUndefined();
  });
  it("splits a task message into the words and the lead", () => {
    expect(readTaskBrief(BRIEFED)).toEqual({ task: "Fix the login bug", lead: "Ada" });
    expect(readTaskBrief("an ordinary message")).toBeUndefined();
  });

  it("names the chat after the task, not the brief", () => {
    const first: Message = { id: "u0", role: "user", blocks: [{ kind: "text", text: BRIEFED }], streaming: false };
    expect(titleFrom([first])).toBe("Fix the login bug");
  });

  it("starts a lead on its own model, effort and access", () => {
    const settings = leadSettings(ada);
    expect(settings?.choice.flag).toBe("opus");
    expect(settings?.effort).toBe("high");
    expect(settings?.access).toBe("auto");
    expect(leadSettings({ ...ada, model: "not-a-model" })).toBeNull();
  });

  it("leads on a Claude model only the host's catalog lists", () => {
    expect(leadSettings({ ...ada, model: "claude-opus-5-6" })?.choice)
      .toMatchObject({ flag: "claude-opus-5-6", model: "Opus 5.6" });
  });

  it("allows Fable workers, keeps Astra lead only, and never offers Default", () => {
    expect(leadOnly({ model: "fable" })).toBe(false);
    expect(leadOnly({ model: "claude-fable-5-1" })).toBe(false);
    expect(leadOnly({ model: "gpt-6-astra" })).toBe(true);
    expect(leadOnly({ model: "sonnet" })).toBe(false);
    for (const provider of ["claude", "codex", "antigravity"] as const) {
      expect(teamModels(provider).every((m) => m.flag)).toBe(true);
    }
  });

  it("names a registered agent's model the way a person reads it", () => {
    expect(teamModelLabel({ agent: "claude", model: "claude-sonnet-5-5" })).toBe("Sonnet 5.5");
    // An id the picker does not list yet is still spelled out, not printed raw.
    expect(teamModelLabel({ agent: "claude", model: "claude-opus-9-1" })).toBe("Opus 9.1");
    // Anything else keeps the stored id rather than guessing.
    expect(teamModelLabel({ agent: "codex", model: "gpt-9-unknown" })).toBe("gpt-9-unknown");
    expect(teamModelLabel({ agent: "claude", model: "my-proxy-model" })).toBe("my-proxy-model");
  });

  it("offers only agents reporting to the person, head first, whatever their scope", () => {
    const agent = (id: string, extra: Partial<TeamAgent> = {}): TeamAgent => ({ ...ada, id, name: id, ...extra });
    const roster = [
      agent("Zoe"), // global, at the top, not the head
      agent("Mango", { projectId: "flow", reportsTo: "Potato" }), // project report of the head
      agent("Vesper", { projectId: "site" }), // project agent at the top
      agent("Aria", { projectId: "site", reportsTo: "Vesper" }),
      agent("Glen", { reportsTo: "Potato" }), // a GLOBAL report is still a report
      agent("Orphan", { projectId: "flow", reportsTo: "gone" }), // its manager was removed
      agent("Potato"),
    ];
    expect(conversationRecipients(roster, "Potato").map((a) => a.id)).toEqual(["Potato", "Orphan", "Vesper", "Zoe"]);
    // A project agent whose project was removed has nowhere to work.
    expect(conversationRecipients(roster, "Potato", (id) => id !== "site").map((a) => a.id)).toEqual(["Potato", "Orphan", "Zoe"]);
    // No head configured: just by name.
    expect(conversationRecipients(roster, null).map((a) => a.id)).toEqual(["Orphan", "Potato", "Vesper", "Zoe"]);
    // A head someone manages is not offered, and is not the default either.
    const headUnder = conversationRecipients([...roster.filter((a) => a.id !== "Glen"), agent("Glen", { reportsTo: "Zoe" })], "Glen");
    expect(headUnder.map((a) => a.id)).not.toContain("Glen");
  });

  it("defaults a new conversation to the head, and keeps a pick only where it works", () => {
    const potato = { ...ada, id: "potato", name: "Potato" };
    const zoe = { ...ada, id: "zoe", name: "Zoe" };
    const vesper = { ...ada, id: "vesper", name: "Vesper", projectId: "site" };
    const recipients = [potato, vesper, zoe];
    const pick = (pickedId: string | null, projectId: string | null, headId: string | null = "potato") =>
      conversationRecipient({ recipients, pickedId, headId, projectId })?.id ?? null;
    expect(pick(null, null)).toBe("potato");
    expect(pick(null, "site")).toBe("potato"); // first load in Vesper's project still opens on the head
    expect(pick("vesper", "site")).toBe("vesper");
    expect(pick("zoe", "flow")).toBe("zoe");
    // Moved to another project, a project agent's pick lapses to the default.
    expect(pick("vesper", "flow")).toBe("potato");
    expect(pick("gone", null)).toBe("potato");
    // No head: the first global agent, then one that works in this project.
    expect(conversationRecipient({ recipients: [vesper, zoe], pickedId: null, headId: null, projectId: "site" })?.id).toBe("zoe");
    expect(conversationRecipient({ recipients: [vesper], pickedId: null, headId: null, projectId: "site" })?.id).toBe("vesper");
    expect(conversationRecipient({ recipients: [vesper], pickedId: null, headId: null, projectId: "flow" })).toBeNull();
  });

  it("draws the choice as a radio group, or a way to add an agent", () => {
    const noop = () => {};
    const names = (id: string) => (id === "site" ? "Website" : undefined);
    const render = (agents: TeamAgent[], selectedId: string | null) => renderToStaticMarkup(
      createElement(RecipientPicker, { agents, selectedId, projectName: names, onPick: noop, onManage: noop }),
    );
    expect(render([], null)).toContain("No agent reports to you yet");
    expect(render([ada], "agent_1")).toBe("");
    // One agent and no default (it works in another project): still pickable.
    expect(render([ada], null)).toContain('aria-checked="false" tabindex="0"');
    const vesper = { ...ada, id: "vesper", name: "Vesper", projectId: "site" };
    const two = render([ada, vesper], "vesper");
    expect(two).toContain('role="radiogroup" aria-label="Talk to"');
    expect(two).toMatch(/aria-checked="false" tabindex="-1"[^>]*>.*Ada/);
    expect(two).toMatch(/aria-checked="true" tabindex="0"[^>]*>.*Vesper.*Website/);
  });

  it("says a shared project once instead of on every row", () => {
    const lyra = { ...ada, id: "lyra", name: "Lyra", projectId: "site" };
    const vesper = { ...ada, id: "vesper", name: "Vesper", projectId: "site" };
    const mango = { ...ada, id: "mango", name: "Mango", projectId: "app" };
    expect(sharedProject([vesper, lyra])).toBe("site");
    expect(sharedProject([vesper, ada])).toBeNull();
    expect(sharedProject([vesper, mango])).toBeNull();
    expect(sharedProject([vesper])).toBeNull();
    const html = renderToStaticMarkup(createElement(RecipientPicker, {
      agents: [lyra, vesper], selectedId: null, projectName: () => "Website",
      onPick: () => {}, onManage: () => {}, showManage: false,
    }));
    expect(html).toContain("All in Website");
    expect(html).not.toContain("lead-chip-meta");
    expect(html).not.toContain("Manage agents");
  });
});
