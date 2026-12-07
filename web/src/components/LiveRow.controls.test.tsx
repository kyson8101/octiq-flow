import { describe, expect, it, vi } from "vitest";

import type { Tool } from "../lib/toolGroups";
import { byTag, draw, sets } from "../lib/__fixtures__/pressTree";
import { LiveRow } from "./LiveRow";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));
vi.mock("./Background", () => ({ JobProgress: () => null, useJobCalls: () => new Map(), useRunningJobs: () => [] }));
vi.mock("../lib/useReadingState", () => ({ useReadingState: (_: string, initial: unknown) => [initial, (next: unknown) => opened.push(next)] }));
const opened: unknown[] = [];

const task: Tool = { kind: "tool", id: "toolu_1", name: "Task", argsJson: "", args: { description: "Review the diff" }, state: "running" };
const props = { background: [], robot: "sonnet" as const, blocks: [task], messages: [{ id: "m", role: "assistant" as const, blocks: [task], streaming: true }] };
const press = (over: object) => (byTag(draw(LiveRow, { ...props, ...over }), "button").props.onClick as () => void)();

describe("the live row's chevron", () => {
  it("opens the subagent it names", () => {
    const onOpenAgent = vi.fn();
    press({ agentByTool: new Map([["toolu_1", "run-1"]]), onOpenAgent });
    expect(onOpenAgent).toHaveBeenCalledWith("run-1");
    expect(opened).toEqual([]);
    expect(sets).toEqual([]);
  });

  it("opens the call itself when no agent view has it", () => {
    press({});
    expect(opened).toEqual(["toolu_1"]);
  });
});
