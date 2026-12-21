// A safety card can be on the page twice: in its chat and in the action
// drawer. The host takes a second turn for a card that is already closed, so
// pressing both copies must send one.
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { byLabel, draw } from "../lib/__fixtures__/pressTree";
import { SafetyBlock, type Continue, type SafetyBlockNotice } from "./SafetyBlock";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));
vi.mock("../lib/bridge", () => ({
  bridge: { invoke: async () => true },
}));

const base = { chatKey: "chat:c1", title: "Blocked", summary: "Push.", detail: "Refused." };
const cards: [string, SafetyBlockNotice, string][] = [
  ["Codex", { ...base, id: "codex-1", kind: "high-risk-action" }, "Allow once"],
  ["Claude's judged", { ...base, id: "judged-1", provider: "claude", kind: "high-risk-action" }, "Use safer approach"],
  ["outage", { ...base, id: "outage-1", provider: "claude", kind: "outage", action: "git push" }, "Retry once"],
];

/** One copy of the card, as it draws now. */
function copy(block: SafetyBlockNotice, onContinue: Continue) {
  const card = draw(SafetyBlock, { block, onContinue, onAnswered: () => {} }) as ReactElement<object>;
  return draw(card.type as (props: object) => ReactNode, card.props);
}

/** The answer button of that copy, whether it is a plain button or a child
 *  component carrying the label. */
const answer = (block: SafetyBlockNotice, onContinue: Continue, label: string) =>
  byLabel(copy(block, onContinue), label).props as { disabled?: boolean; onClick: (event: object) => void };

const click = { detail: 0, clientX: 0, clientY: 0, currentTarget: {} };
const settled = () => new Promise((done) => setTimeout(done, 0));

describe("a safety card drawn twice", () => {
  it.each(cards)("sends one turn for the %s card while the first send is out", async (_, block, label) => {
    let release: (taken: boolean) => void = () => {};
    const onContinue = vi.fn(() => new Promise<boolean>((done) => { release = done; }));

    answer(block, onContinue, label).onClick(click);
    answer(block, onContinue, label).onClick(click);
    await settled();

    expect(onContinue).toHaveBeenCalledTimes(1);
    expect(answer(block, onContinue, label).disabled).toBe(true);

    release(true);
    await settled();
    expect(answer(block, onContinue, label).disabled).toBe(false);
  });
});
