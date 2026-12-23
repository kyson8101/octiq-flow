import { describe, expect, it } from "vitest";
import { openPlaceFor, placeChosen, teamProjectIds } from "./workPlace";

describe("the projects an agent's team works in", () => {
  it("reaches down through its reports and no further", () => {
    const roster = [
      { id: "head" },
      { id: "lead", reportsTo: "head", projectId: "web" },
      { id: "dev", reportsTo: "lead", projectId: "api" },
      { id: "floating", reportsTo: "head" },
      { id: "peer", projectId: "site" },
    ];
    expect([...teamProjectIds(roster, "head")]).toEqual(["web", "api"]);
    expect(teamProjectIds(roster, "peer").size).toBe(0);
  });

  it("ends when two agents report to each other", () => {
    const loop = [{ id: "a", reportsTo: "b", projectId: "x" }, { id: "b", reportsTo: "a", projectId: "y" }];
    expect([...teamProjectIds(loop, "a")]).toEqual(["y"]);
  });
});

describe("where a new chat works", () => {
  it("is not chosen until the person says so", () => {
    expect(placeChosen({ projectId: null, picked: null, offered: "general" })).toBe(false);
    expect(placeChosen({ projectId: "p", picked: null, offered: "general" })).toBe(true);
    expect(placeChosen({ projectId: null, picked: "general", offered: "general" })).toBe(true);
  });

  // Its list was empty and every send was held: no chat could be started.
  it("is General, with nothing to ask, for an agent whose project is General", () => {
    const offered = openPlaceFor({ withHead: false, agentProjectId: "general", inGeneral: true });
    expect(offered).toBe("general");
    expect(placeChosen({ projectId: null, picked: null, offered, inGeneral: true })).toBe(true);
  });

  it("is asked again when the choice was for another kind of agent", () => {
    // "All projects" with the head is not "General" with someone else.
    expect(openPlaceFor({ withHead: true })).toBe("all");
    expect(openPlaceFor({ withHead: false })).toBe("general");
    expect(placeChosen({ projectId: null, picked: "all", offered: "general" })).toBe(false);
    // An agent of one project has no open place at all.
    const offered = openPlaceFor({ withHead: false, agentProjectId: "p" });
    expect(offered).toBeNull();
    expect(placeChosen({ projectId: null, picked: "general", offered })).toBe(false);
  });
});
