// A new conversation is with whoever the person picks on its screen. The chip
// is pressed for real and what the first send asks the host for is checked.
// The send itself lives in App, which no test here can call, so the three
// lines that join the pick to it are read as text.
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn(async (..._args: unknown[]): Promise<unknown> => "briefed");
vi.mock("./bridge", () => ({ bridge: { invoke: (...args: unknown[]) => invoke(...args) } }));
vi.mock("react", async (original) =>
  (await import("./__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));

import appRaw from "../App.tsx?raw";
import { lf } from "./sourceText";
import { draw, elements, press } from "./__fixtures__/pressTree";
import { RecipientPicker } from "../components/AgentsSettingsBlocks";
import { conversationRecipient, conversationRecipients, taskBrief, type TeamAgent } from "./agentsMode";

const app = lf(appRaw);
const agent = (id: string, name: string, extra: Partial<TeamAgent> = {}): TeamAgent => ({
  id, name, role: "does work", agent: "claude", model: "opus", effort: "high", access: "auto", createdAt: 1, updatedAt: 1, ...extra,
});
const roster = [agent("head", "Potato"), agent("zoe", "Zoe"), agent("glen", "Glen", { reportsTo: "head" })];

beforeEach(() => invoke.mockClear());

describe("the new conversation screen", () => {
  it("starts the chat with the agent the person picked", async () => {
    const recipients = conversationRecipients(roster, "head");
    const lead = (pickedId: string | null) =>
      conversationRecipient({ recipients, pickedId, headId: "head", projectId: "flow" });
    // Before any pick the head is selected, so Send has a target.
    expect(lead(null)?.id).toBe("head");

    let pickedId: string | null = null;
    const tree = draw(RecipientPicker, {
      agents: recipients, selectedId: lead(null)!.id, projectName: () => undefined,
      onPick: (picked: TeamAgent) => { pickedId = picked.id; }, onManage: () => {}, showManage: false,
    });
    const chips = elements(tree).filter((element) => element.props.role === "radio");
    // Everyone who may be talked to is listed at once; a report is not.
    expect(chips.map((chip) => chip.key)).toEqual(["head", "zoe"]);
    press(chips[1]);

    await taskBrief("chat:new", "flow", lead(pickedId)!.id, "Fix the login bug");
    expect(invoke).toHaveBeenCalledWith("team_brief", {
      chatKey: "chat:new", projectId: "flow", leadId: "zoe", task: "Fix the login bug", crossProject: false, projectOnly: false,
    });
  });

  it("is joined to the send so", () => {
    expect(app).toMatch(/<RecipientPicker[^>]*?selectedId=\{lead\?\.id \?\? null\}[\s\S]{0,300}?onPick=\{pickRecipient\}/);
    expect(app).toMatch(/const pickRecipient = useCallback\(\(agent: TeamAgent\) => \{\n\s*setRecipientId\(agent\.id\);/);
    expect(app).toContain("conversationRecipient({ recipients, pickedId: recipientId, headId: head?.id, projectId: project?.id })");
    expect(app).toContain("const taskLead = agentsMode && !conversationId && text.trim() !== \"/clear\" ? lead : null;");
    expect(app).toContain("taskBrief(keyFor(id), targetProject.id, taskLead.id, text, crossProject, projectOnly)");
  });
});
