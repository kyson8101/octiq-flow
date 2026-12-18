import { expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
vi.mock("../lib/bridge", () => ({ bridge: { invoke: vi.fn(), on: () => () => {}, onState: () => () => {} } }));
import { WeeklyReviewBlock } from "./WeeklyReviewSettings";
import { lastRunText, minuteToTime, timeToMinute } from "../lib/weeklyReview";
import { byLabel, draw, press } from "../lib/__fixtures__/pressTree";

const lead = { id: "agent_a", name: "Ada", lastWeek: "2026-12-14", lastRunAt: Date.UTC(2026, 11, 14, 1, 0), chatId: "c1", skipped: null, pending: false };
const state = { settings: { enabled: true, weekday: 0, minute: 540 }, leads: [lead], rosterError: null, nextAt: Date.UTC(2026, 11, 21, 1, 0) };
const props = { state, unread: "", busy: false, running: null, error: "", results: {}, onChange: () => {}, onRun: () => {}, onOpenChat: () => {} };

it("shows every lead with its last run and a Run now beside it", () => {
  const html = renderToStaticMarkup(<WeeklyReviewBlock {...props} />);
  expect(html).toContain("Ada");
  expect(html).toContain("Week of 2026-12-14");
  expect(html).toContain("Run the review for Ada now");
  expect(html).toContain("Open chat");
});

it("says a roster that could not be read instead of saying there is no lead", () => {
  const html = renderToStaticMarkup(<WeeklyReviewBlock {...props} state={{ ...state, leads: [], rosterError: "team.json is away" }} />);
  expect(html).toContain("team.json is away");
  expect(html).not.toContain("No lead yet");
});

it("offers nothing to change when the settings could not be read", () => {
  const html = renderToStaticMarkup(<WeeklyReviewBlock {...props} state={null} unread="The profile folder is away." />);
  expect(html).toContain("The profile folder is away.");
  expect(html).not.toContain("Run now");
});

it("shows the host's reason when a run was skipped", () => {
  const html = renderToStaticMarkup(<WeeklyReviewBlock {...props} results={{ agent_a: { status: "skipped", reason: "No folder for Ada" } }} />);
  expect(html).toContain("Not opened: No folder for Ada");
});

it("names the pause, not a date, while a review is starting or skipped", () => {
  expect(lastRunText({ ...lead, pending: true })).toBe("Starting…");
  expect(lastRunText({ ...lead, skipped: "No folder" })).toBe("Skipped: No folder");
  expect(lastRunText({ ...lead, lastRunAt: null })).toBe("Not run yet");
});

it("reads a time only when it is complete", () => {
  expect(minuteToTime(540)).toBe("09:00");
  expect(timeToMinute("09:00")).toBe(540);
  expect(timeToMinute("9:00")).toBeNull();
  expect(timeToMinute("24:00")).toBeNull();
  expect(timeToMinute("")).toBeNull();
});

it("pressing Run now sends that lead, and the switch sends the whole settings", () => {
  const run = vi.fn();
  const change = vi.fn();
  const tree = draw(WeeklyReviewBlock, { ...props, onRun: run, onChange: change });
  press(byLabel(tree, "Run the review for Ada now"));
  expect(run).toHaveBeenCalledWith(lead);
  (byLabel(tree, "Weekly review", "input").props.onChange as (event: unknown) => void)({ target: { checked: false } });
  expect(change).toHaveBeenCalledWith({ enabled: false, weekday: 0, minute: 540 });
});

it("changes the day and the time without losing the other fields", () => {
  const change = vi.fn();
  const tree = draw(WeeklyReviewBlock, { ...props, onChange: change });
  (byLabel(tree, "Day of the week", "select").props.onChange as (event: unknown) => void)({ target: { value: "2" } });
  expect(change).toHaveBeenLastCalledWith({ enabled: true, weekday: 2, minute: 540 });
  (byLabel(tree, "Time of day", "input").props.onChange as (event: unknown) => void)({ target: { value: "18:30" } });
  expect(change).toHaveBeenLastCalledWith({ enabled: true, weekday: 0, minute: 1110 });
  change.mockClear();
  (byLabel(tree, "Time of day", "input").props.onChange as (event: unknown) => void)({ target: { value: "" } });
  expect(change).not.toHaveBeenCalled();
});
