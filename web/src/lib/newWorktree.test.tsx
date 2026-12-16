import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ReactElement } from "react";
import { WorkLocation } from "../components/WorkLocation";
import { draw, elements } from "./__fixtures__/pressTree";
import { useNewWorktreeChoice, wantsNewWorktree } from "./newWorktree";

vi.mock("react", async (original) =>
  (await import("./__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));

const store = new Map<string, string>();
beforeEach(() => {
  store.clear();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => { store.set(key, value); },
    removeItem: (key: string) => { store.delete(key); },
  });
});

/** What a new chat in this project shows, and the press on its real checkbox. */
function newChat(projectId: string | null) {
  let on = false;
  const tree = draw(() => {
    const [chosen, choose] = useNewWorktreeChoice(projectId);
    on = chosen;
    return WorkLocation({
      projects: [], projectId, onProject: () => {}, branch: "", onBranch: () => {},
      newWorktree: chosen, onNewWorktree: choose,
    });
  }, {});
  const box = elements(tree).find((element) => element.props.type === "checkbox") as ReactElement<{
    onChange: (event: { target: { checked: boolean } }) => void;
  }>;
  return { on, press: (checked: boolean) => box.props.onChange({ target: { checked } }) };
}

describe("the New worktree toggle", () => {
  it("is off until the person chooses, then keeps the last choice for that project only", () => {
    expect(newChat("p-flow").on).toBe(false);
    newChat("p-flow").press(true);
    expect(newChat("p-flow").on).toBe(true);
    expect(newChat("p-other").on).toBe(false);
    newChat("p-flow").press(false);
    expect(newChat("p-flow").on).toBe(false);
  });

  it("asks for none in a folder that is no repository", () => {
    expect(wantsNewWorktree(true, { isRepo: false })).toBe(false);
    expect(wantsNewWorktree(true, { isRepo: false, loading: true })).toBe(true);
    expect(wantsNewWorktree(true, { isRepo: true })).toBe(true);
  });
});
