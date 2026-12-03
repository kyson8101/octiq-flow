import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
vi.mock("../lib/bridge", () => ({ bridge: { invoke: vi.fn() } }));
import { cleanupAsked, cleanupPartlyGone, cleanupSettled } from "../lib/__fixtures__/workspaceCleanup";
import { cleanupFlight, cleanupOutcome, folderRemoved, folderShare, type CleanupCard } from "../lib/workspaceCleanup";
import { once } from "../lib/inFlight";
import { WorkspaceCleanupCard } from "./WorkspaceCleanupCard";
import { ChatRequests } from "./ChatRequests";

const draw = (card: CleanupCard = cleanupAsked, startOpen = false) => renderToStaticMarkup(<WorkspaceCleanupCard card={card} onAnswer={async () => {}} startOpen={startOpen} />);
const rows = (html: string) => html.match(/<li class="cleanup-row[ "]/g)?.length ?? 0;
const receipt: CleanupCard = { id: cleanupAsked.id, chatKey: cleanupAsked.chatKey, request: cleanupAsked, result: cleanupSettled };

describe("the coordinator's cleanup card", () => {
  it("arrives folded, with the whole ask, count and both answers", () => {
    const html = draw();
    expect(html).toContain("Remove 3 finished worktrees and close 1 mission? Their work is merged.");
    expect(html).toContain("2 items");
    expect(html).toContain("Keep them");
    expect(html).toMatch(/class="ask-btn is-primary"[^>]*aria-label="Remove all"[^>]*>/);
    expect(html).toContain('aria-expanded="false"');
    expect(html.match(/aria-expanded=/g)).toHaveLength(1);
    expect(html).not.toContain("feature/client");
    expect(html).not.toContain("Finish the client");
  });

  it("opens every item and root whole, including unknown and nonzero ignored counts", () => {
    const html = draw(cleanupAsked, true);
    for (const item of cleanupAsked.items) {
      expect(html).toContain(item.title);
      for (const root of item.worktrees) for (const value of [root.branch, root.path, root.headCommit, root.baseBranch]) expect(html).toContain(value);
    }
    expect(html).toContain("Ignored files unknown");
    expect(html).toContain("2 ignored files at stake");
    expect(html).not.toContain("0 ignored");
    expect(html).toContain("is-bounded");
  });

  it("keeps long titles, branches, paths and results without cutting", () => {
    const long = "Complete words ".repeat(1500) + "END_OF_ITEM";
    const card = { ...cleanupAsked, items: Array.from({ length: 55 }, (_, i) => ({ ...cleanupAsked.items[0], id: `item-${i}`, title: `${i} ${long}` })) };
    const html = draw(card, true);
    expect(html.match(/END_OF_ITEM/g)).toHaveLength(55);
    expect(html).toContain("55 items");
    expect(html.match(/aria-expanded=/g)).toHaveLength(1);
    const result = { ...receipt, result: { ...cleanupSettled, items: [{ ...cleanupSettled.items[1], reason: long }] } };
    expect(draw(result, true)).toContain(long);
  });

  it("states that an empty mission closes only its record", () => {
    const card = { ...cleanupAsked, items: [{ ...cleanupAsked.items[1], worktrees: [] }] };
    expect(draw(card, true)).toContain("No worktrees · close the mission record only");
  });

  it("disables both answers while the host processes this batch", () => {
    expect(draw({ ...cleanupAsked, processing: true }).match(/disabled=""/g)).toHaveLength(2);
  });

  it("shows live progress with only the kept item and its reason", () => {
    const card = {
      ...cleanupAsked, processing: true, approved: true, results: cleanupSettled.items,
      items: [...cleanupAsked.items, { ...cleanupAsked.items[0], id: "task-2", title: "Another worktree" }],
    };
    const html = draw(card);
    expect(html).toContain("Removing 4 worktrees…");
    expect(html).toContain('role="status"');
    expect(html).toContain("2/3");
    expect(html).toContain("items completed");
    expect(html).toContain("is-processing");
    expect(rows(html)).toBe(1);
    expect(html).toContain(cleanupAsked.items[1].title);
    expect(html).toContain(cleanupSettled.items[1].reason);
    expect(html).not.toContain(cleanupAsked.items[0].title);
    expect(html).not.toContain("Another worktree");
    expect(html).toContain("Show all 3");
    expect(html).toContain('aria-expanded="false"');
    expect(html).not.toContain("ask-card-dot");
    expect(html.match(/disabled=""/g)).toHaveLength(2);
    const open = draw(card, true);
    expect(rows(open)).toBe(4);
    expect(open).toContain(">Removed</span>");
    expect(open).toContain(">Removing…</span>");
    expect(open).toContain("Another worktree");
    expect(open).not.toContain("feature/client");
  });

  it("stays one progress line over 146 items, with only the kept one as a row", () => {
    const items = Array.from({ length: 146 }, (_, i) => ({ ...cleanupAsked.items[0], id: `item-${i}`, title: `Worktree ${i}` }));
    const results = [
      ...items.slice(0, 42).map((item) => ({ id: item.id, status: "removed" as const, reason: "Done." })),
      { id: "item-42", status: "kept" as const, reason: "It has uncommitted changes." },
    ];
    const card = { ...cleanupAsked, processing: true, approved: true, items, results };
    const html = draw(card);
    expect(html).toContain("43/146");
    expect(html).toContain(`style="width:${(43 / 146) * 100}%"`);
    expect(html).toContain("Show all 146");
    expect(rows(html)).toBe(1);
    expect(html).toContain("Worktree 42");
    expect(html).toContain("It has uncommitted changes.");
    expect(html).not.toContain(">Removed</span>");
    expect(html).not.toContain(">Removing…</span>");
    expect(rows(draw(card, true))).toBe(147);
    const settled: CleanupCard = { id: card.id, chatKey: card.chatKey, request: card, result: { id: card.id, approved: true, items: [
      ...results, ...items.slice(43).map((item) => ({ id: item.id, status: "removed" as const, reason: "Done." })),
    ] } };
    const open = draw(settled, true);
    expect(open).toContain("145 removed · 1 kept");
    expect(open).toContain(">145 removed</p>");
    expect(open.match(/<strong>/g)).toHaveLength(1);
    expect(open).toContain("Kept · It has uncommitted changes.");
    expect(open).toContain("feature/client");
    expect(open).not.toContain("Done.");
  });

  it("shows zero progress before the first item and keeps denial in view", () => {
    expect(draw({ ...cleanupAsked, processing: true, approved: true })).toContain("0/2");
    const denied = { ...cleanupAsked, processing: true, approved: false };
    expect(draw(denied)).toContain("Keeping them…");
    const open = draw(denied, true);
    expect(open.match(/>Keeping…<\/span>/g)).toHaveLength(2);
    expect(open).not.toContain("Removing…");
  });

  it("restores the host's partial results on reload", () => {
    const card = { ...cleanupAsked, processing: true, approved: true, results: [cleanupSettled.items[0]] };
    expect(draw(card)).toContain("Removing 3 worktrees…");
    expect(draw(card)).toContain("1/2");
    expect(draw(card, true)).toContain(">Removed</span>");
    expect(draw(card, true)).toContain(">Removing…</span>");
  });

  it("uses neutral progress on reload when the host has not supplied the answer", () => {
    const card = { ...cleanupAsked, processing: true, results: [cleanupSettled.items[0]] };
    const html = draw(card, true);
    expect(html).toContain("Working…");
    expect(html).toContain("1/2");
    expect(html).toContain(">Removed</span>");
    expect(html).toContain(">Waiting…</span>");
    expect(html).not.toContain("Removing");
    expect(html).not.toContain("Keeping");
    expect(html.match(/disabled=""/g)).toHaveLength(2);
  });

  it("stays disabled after remount while the same request's answer is out", async () => {
    let resolve!: () => void;
    const pending = once(cleanupFlight(cleanupAsked.id), () => new Promise<void>((done) => { resolve = done; }));
    try { expect(draw().match(/disabled=""/g)).toHaveLength(2); }
    finally { resolve(); await pending; }
    expect(draw()).not.toContain('disabled=""');
  });

  it("settles to a quiet folded line, removed items counted and kept ones with their reasons", () => {
    const html = draw(receipt);
    expect(html).toContain("1 removed · 1 kept");
    expect(html).toContain("is-settled");
    expect(html).not.toContain("Remove all");
    expect(html).not.toContain("ask-card-dot");
    expect(html).toContain('aria-expanded="false"');
    const open = draw(receipt, true);
    expect(open).toContain(">1 removed</p>");
    expect(open).not.toContain(cleanupSettled.items[0].reason);
    expect(open).not.toContain(cleanupAsked.items[0].title);
    expect(open).toContain(cleanupSettled.items[1].reason);
    expect(open).toContain(cleanupAsked.items[1].title);
  });

  it("offers a dismiss on a settled result only", () => {
    const onDismiss = () => {};
    const settled = renderToStaticMarkup(<WorkspaceCleanupCard card={receipt} onAnswer={async () => {}} onDismiss={onDismiss} />);
    expect(settled).toContain('aria-label="Dismiss cleanup result"');
    expect(settled).not.toContain("2 results");
    const asked = renderToStaticMarkup(<WorkspaceCleanupCard card={cleanupAsked} onAnswer={async () => {}} onDismiss={onDismiss} />);
    expect(asked).not.toContain("Dismiss cleanup result");
  });

  it("keeps the complete all-removed outcome in the visible settled heading", () => {
    const items = Array.from({ length: 5 }, (_, i) => ({ id: `task-${i}`, status: "removed" as const, reason: "Done." }));
    const html = draw({ ...receipt, result: { ...cleanupSettled, items } });
    expect(html).toContain('class="ask-card-title">5 removed</span>');
    expect(html).not.toContain("Done.");
  });

  it("shows nothing removed for a denial, including all kept reasons", () => {
    const denied = { ...receipt, result: { ...cleanupSettled, approved: false, items: cleanupSettled.items.map((item) => ({ ...item, status: "kept" as const, reason: "You chose to keep this worktree." })) } };
    expect(draw(denied)).toContain("Nothing removed · kept them all");
    expect(draw(denied, true)).not.toContain("Removed ·");
    expect(draw(denied, true).match(/You chose to keep this worktree./g)).toHaveLength(2);
  });

  it("draws a remote result even when its proposal was never read", () => {
    const html = draw({ id: cleanupAsked.id, chatKey: cleanupAsked.chatKey, result: cleanupSettled }, true);
    expect(html).toContain(">1 removed</p>");
    expect(html).toContain(cleanupSettled.items[1].id);
    expect(html).toContain(cleanupSettled.items[1].reason);
  });

  it("never offers or reports a removal for records whose folders are already gone", () => {
    const swept = { ...cleanupAsked.items[0], worktrees: [{ ...cleanupAsked.items[0].worktrees[0], folderPresent: false }] };
    const keptWorktrees = [{ runId: "run-1", title: "Dirty task", path: "/repos/dirty", reason: "It has uncommitted changes." }];
    const card = { ...cleanupAsked, items: [swept], keptWorktrees };
    const folded = draw(card);
    expect(folded).toContain('aria-label="Close all"');
    expect(folded).not.toContain("Remove all");
    expect(folded).toContain("1 other folder still on disk");
    expect(folded).not.toContain("/repos/dirty");
    const open = draw(card, true);
    expect(open).toContain("Folder already gone · only the record closes");
    expect(open).toContain("/repos/dirty");
    expect(open).toContain("It has uncommitted changes.");
    expect(draw({ ...card, processing: true, approved: true }, true)).toContain(">Closing…</span>");

    const results = [{ id: swept.id, status: "already-gone" as const, reason: "The folder was already gone." }];
    expect(draw({ ...card, processing: true, approved: true, results }, true)).toContain(">Already gone</span>");
    const settled = draw({ id: card.id, chatKey: card.chatKey, request: card, result: { id: card.id, approved: true, items: results, keptWorktrees } }, true);
    expect(settled).toContain("Nothing removed · 1 already gone · 1 other folder still on disk");
    expect(settled).toContain("1 already gone · no folder removed for it");
    expect(settled).toContain("/repos/dirty");
    expect(settled).not.toContain("Kept ·");
  });

  it("shows a partly removed mission as partial, never as nothing removed", () => {
    const [part] = cleanupPartlyGone.items;
    const share = folderShare(part.folders!);
    const settled = draw({ ...receipt, result: cleanupPartlyGone }, true);
    expect(settled).toContain(cleanupOutcome(cleanupPartlyGone));
    expect(settled).toContain(share);
    expect(settled).toContain(cleanupAsked.items[1].title);
    expect(settled).not.toContain("Nothing removed");
    expect(settled).not.toContain("no folder removed");

    const kept = { ...part, status: "kept" as const, reason: "The second root is in use." };
    const open = draw({ ...receipt, result: { ...cleanupSettled, items: [kept] } }, true);
    expect(open).toContain(folderShare(kept.folders!));
    expect(open).toContain(kept.reason);

    const running = { ...cleanupAsked, processing: true, approved: true };
    expect(draw({ ...running, results: [part] }, true)).toContain(`>${folderRemoved(part.folders!)}</span>`);
    expect(draw({ ...running, results: [part] }, true)).not.toContain(">Already gone</span>");
    expect(draw({ ...running, results: [kept] })).toContain(folderShare(kept.folders!));
  });

  it("carries the same pending identity that the badge reveals", () => {
    const html = renderToStaticMarkup(<ChatRequests asks={[]} safetyBlocks={[]} onPermissionAnswered={() => {}} onSafetyAnswered={() => {}} onContinue={() => {}} cleanupRequests={[cleanupAsked]} onCleanupAnswer={async () => {}} />);
    expect(html).toContain('data-pending-keys="cleanup:batch-1"');
    expect(html).toContain("Remove all");
  });
});
