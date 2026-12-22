import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
vi.mock("../lib/bridge", () => ({ bridge: { invoke: vi.fn() } }));
import { ChoiceCard, FallbackFields } from "./ProviderFallback";

const source = { agent: "claude" as const, model: "opus", effort: "high", access: "manual" as const };
const suggestion = { ...source, agent: "codex" as const, model: "gpt-5.6-terra", effort: "low" };

describe("provider-limit choices", () => {
  it("shows the saved backup and unchanged access, with a cancel action", () => {
    const html = renderToStaticMarkup(createElement(ChoiceCard, { choice: {
      id: "choice", key: "chat:a", label: "Finish the task", source, preferred: suggestion,
      options: [{ agent: "codex", installed: true, limited: false, suggestion }],
    }, onDone: () => {} }));
    expect(html).toContain("Finish the task");
    expect(html).toContain('value="low" selected=""');
    expect(html).toContain("Access stays <strong>manual</strong>");
    expect(html).toContain("aria-label=\"Cancel\"");
    expect(html).toContain("Continue with selection");
  });
  it("says it holds a turn the agent scheduled, with the whole note behind a disclosure", () => {
    const note = "Check the nightly build and report whether the Windows job passed this time.\nThen stop.";
    const html = renderToStaticMarkup(createElement(ChoiceCard, { choice: {
      id: "choice", key: "chat:a", label: "Continue this conversation", source, scheduled: note,
      options: [{ agent: "codex", installed: true, limited: false, suggestion }],
    }, onDone: () => {} }));
    expect(html).toContain("It will send the turn this agent scheduled: “Check the nightly build and report whether the…”");
    expect(html).toContain(`<summary>Full note</summary><p>${note}</p></details>`);
    expect(html).not.toContain("<details class=\"provider-choice-note\" open");
  });
  it("adds nothing to a card that holds the person's own turn", () => {
    const html = renderToStaticMarkup(createElement(ChoiceCard, { choice: {
      id: "choice", key: "chat:a", label: "Continue this conversation", source,
      options: [{ agent: "codex", installed: true, limited: false, suggestion }],
    }, onDone: () => {} }));
    expect(html).not.toContain("scheduled");
    expect(html).not.toContain("<details");
    expect(html.match(/<p[ >]/g)).toHaveLength(1);
  });
  it("keeps cancel available when all compatible alternatives are limited", () => {
    const html = renderToStaticMarkup(createElement(ChoiceCard, { choice: {
      id: "choice", key: "chat:a", label: "Finish the task", source,
      options: [{ agent: "codex", installed: true, limited: true, suggestion }],
    }, onDone: () => {} }));
    expect(html).toContain("No compatible provider is available");
    expect(html).toMatch(/disabled=""[^>]*aria-label="Continue with selection"[^>]*>/);
    expect(html).toMatch(/<button(?=[^>]*class="vault-button")(?=[^>]*aria-label="Cancel")[^>]*>/);
  });
  it("offers Fable for workers while reserving Astra for orchestration", () => {
    const fields = (agent: "claude" | "codex", model: string, worker: boolean) =>
      renderToStaticMarkup(createElement(FallbackFields, {
        value: { agent, model, effort: null }, worker, onChange: () => {},
      }));
    expect(fields("claude", "opus", true)).toContain('value="fable"');
    expect(fields("codex", "gpt-6.1-sol", true)).not.toContain('value="gpt-6-astra"');
    expect(fields("codex", "gpt-6.1-sol", false)).toContain('value="gpt-6-astra"');
  });
  it("uses model-encoded effort for Antigravity", () => {
    const html = renderToStaticMarkup(createElement(FallbackFields, {
      value: { agent: "antigravity", model: "gemini-3.1-pro-high", effort: null }, onChange: () => {},
    }));
    expect(html).toMatch(/Effort<select[^>]*disabled=""/);
    expect(html).toContain("Included in model");
  });
});
