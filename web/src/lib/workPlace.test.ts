import { describe, expect, it } from "vitest";
import { openPlaceFor, placeChosen } from "./workPlace";

describe("where a new chat works", () => {
  it("is not chosen until the person says so", () => {
    expect(placeChosen({ projectId: null, picked: null, offered: "general" })).toBe(false);
    expect(placeChosen({ projectId: "p", picked: null, offered: "general" })).toBe(true);
    expect(placeChosen({ projectId: null, picked: "general", offered: "general" })).toBe(true);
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
