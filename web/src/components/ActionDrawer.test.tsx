// The drawer's controls, pressed: what each one sends, and to which chat.
import { describe, expect, it, vi } from "vitest";
import { childOf, draw, byLabel, byText, byTag, press } from "../lib/__fixtures__/pressTree";
import type { DrawerCard } from "../lib/drawerCards";
import type { PendingAction } from "../lib/pendingActions";
import { DrawerCardBody, DrawerRow, WaitingEntry, type CardAbout, type DrawerHandlers } from "./ActionDrawer";
import { ChatRequests } from "./ChatRequests";
import { ChatRunDecisionCards } from "./ChatRunDecisionCards";
import { LooseBatch } from "./InlineQuestions";
import { WorkerRequests } from "./WorkerRequests";

vi.mock("react", async (original) =>
  (await import("../lib/__fixtures__/pressTree")).withStubbedHooks(await original<typeof import("react")>()));
// Importing the real one opens a socket.
vi.mock("../lib/bridge", () => ({ bridge: { invoke: vi.fn(), on: () => () => {} } }));

const action = (extra: Partial<PendingAction> = {}): PendingAction => ({
  key: "safety:s1", kind: "safety", rowId: "main", openChatId: "main", surface: "chat", ...extra,
});
const ABOUT: CardAbout = { projectName: "Second", chatTitle: "Ship it", workerTitle: "The reviewer" };

function handlers(): DrawerHandlers {
  return {
    recheck: vi.fn(), open: vi.fn(), permissionAnswered: vi.fn(), safetyAnswered: vi.fn(),
    continueTurn: vi.fn(async () => {}), accessAnswer: vi.fn(), cleanupAnswer: vi.fn(), cleanupDismiss: vi.fn(),
    questionsDone: vi.fn(), decide: vi.fn(),
  } as unknown as DrawerHandlers;
}

function body(card: DrawerCard, of = action(), h = handlers()) {
  const told = { onSent: vi.fn(), onFailed: vi.fn(), onOpen: vi.fn() };
  const tree = draw(DrawerCardBody, { action: of, card, about: ABOUT, handlers: h, ...told });
  return { tree, h, ...told };
}

const BLOCK = { id: "s1" } as never;

describe("a card in the drawer", () => {
  it("answers to the card's own chat, whatever chat is open", async () => {
    const { tree, h, onSent } = body({ kind: "safety", chatId: "main", block: BLOCK });
    const drawn = childOf(tree, ChatRequests);
    await expect(drawn.props.onContinue("try again", { safetyBlock: "s1" })).resolves.toBe(true);
    drawn.props.onSafetyAnswered("s1");
    expect(h.continueTurn).toHaveBeenCalledWith("main", "try again", { safetyBlock: "s1" });
    expect(h.safetyAnswered).toHaveBeenCalledWith("main", "s1");
    expect(onSent).toHaveBeenCalled();
  });

  it("of a worker settles the worker's card and follows up through its main chat", async () => {
    const h = handlers();
    const { tree } = body({ kind: "safety", chatId: "worker", block: BLOCK }, action({ chatId: "worker" }), h);
    const worker = childOf(tree, WorkerRequests);
    worker.props.onSafetyAnswered("s1");
    expect(h.safetyAnswered).toHaveBeenCalledWith("worker", "s1");
    // As `WorkerRequests` passes it on: the words, addressed to the worker.
    const relayed = childOf(draw(WorkerRequests, worker.props), ChatRequests);
    await relayed.props.onContinue("try again");
    expect(h.continueTurn).toHaveBeenCalledWith("main",
      expect.stringMatching(/^For your worker chat worker:\n\ntry again\n/), undefined);
  });

  it("of a cleanup or a question batch reports to the card's own chat", () => {
    const h = handlers();
    const cleanup = childOf(body({ kind: "cleanup", chatId: "main", card: { id: "c1" } as never }, action(), h).tree, ChatRequests);
    expect(cleanup.props.cleanupRequests).toEqual([{ id: "c1" }]);
    expect(cleanup.props.onCleanupAnswer).toBe(h.cleanupAnswer);
    expect(cleanup.props.onCleanupDismiss).toBe(h.cleanupDismiss);
    const batch = { key: "b1", questions: [] } as never;
    const questions = childOf(body({ kind: "questions", chatId: "worker", batch }, action(), h).tree, LooseBatch);
    expect(questions.props.batch).toBe(batch);
    questions.props.onDone(["q1"]);
    expect(h.questionsDone).toHaveBeenCalledWith("worker", ["q1"]);
  });

  it("keeps itself and says why when its turn did not go", async () => {
    const h = handlers();
    vi.mocked(h.continueTurn).mockRejectedValue(new Error("That chat is being completed."));
    const { tree, onFailed, onSent } = body({ kind: "safety", chatId: "main", block: BLOCK }, action(), h);
    await expect(childOf(tree, ChatRequests).props.onContinue("try again")).resolves.toBe(false);
    expect(onFailed).toHaveBeenCalledWith("That chat is being completed.");
    expect(onSent).not.toHaveBeenCalled();
  });

  it("of a run sends a chat-door answer to the run's chat, and opens it only on asking", async () => {
    const h = handlers();
    const of = action({ key: "gate:1", surface: "run" });
    const { tree, onOpen } = body({ kind: "run", chatId: "main", chatKey: "chat:main", snapshot: {} as never }, of, h);
    const cards = childOf(tree, ChatRunDecisionCards);
    expect(cards.props.only).toBe("gate:1");
    await cards.props.onOpenChat("chat:main", "Go with A");
    expect(h.continueTurn).toHaveBeenCalledWith("main", "Go with A");
    expect(onOpen).not.toHaveBeenCalled();
    cards.props.onOpenChat("chat:main");
    expect(onOpen).toHaveBeenCalled();
  });
});

describe("a row of the drawer", () => {
  const row = (extra: Partial<CardAbout> = {}) => {
    const h = handlers();
    const onClose = vi.fn();
    const tree = draw(DrawerRow, {
      action: action(), card: null, about: { ...ABOUT, ...extra }, handlers: h, onClose, onSent: vi.fn(), onFailed: vi.fn(),
    });
    return { tree, h, onClose };
  };

  it("opens its source card's chat from its heading", () => {
    const { tree, h, onClose } = row();
    press(byLabel(tree, "Open blocked action in Second, Ship it, The reviewer"));
    expect(onClose).toHaveBeenCalledWith(true);
    expect(h.open).toHaveBeenCalledWith(action());
  });

  it("with no card says so, and checks again on asking", () => {
    const { tree, h } = row();
    expect(byTag(tree, "p").props.children).toContain("Blocked action");
    press(byText(tree, "Check again"));
    expect(h.recheck).toHaveBeenCalled();
    press(byText(tree, "Open chat"));
    expect(h.open).toHaveBeenCalled();
  });

  it("offers no way into a chat that cannot be opened", () => {
    const { tree } = row({ unreachable: "This chat was deleted." });
    expect(byLabel(tree, "Open blocked action in Second, Ship it, The reviewer").props.disabled).toBe(true);
    expect(() => byText(tree, "Open chat")).toThrow();
  });
});

describe("the entry in the top bar", () => {
  const entry = (count: number, whole: "read" | "unread" | "gaveUp") => {
    const onOpen = vi.fn();
    const tree = draw(WaitingEntry, { count, whole, open: false, onOpen });
    const button = byTag(tree, "button");
    const badge = [button.props.children].flat(2).find((child) =>
      !!child && typeof child === "object" && (child as { type: string }).type === "span") as { props: { children: string } } | undefined;
    return { button, badge: badge?.props.children, onOpen };
  };

  it("counts what waits, and never reads as nothing before every source answered", () => {
    expect(entry(3, "read").badge).toBe("3");
    expect(entry(0, "read").badge).toBeUndefined();
    expect(entry(0, "unread").badge).toBe("…");
    expect(entry(0, "gaveUp").badge).toBe("!");
    expect(entry(0, "unread").button.props["aria-label"]).not.toMatch(/nothing/i);
  });

  it("opens the drawer", () => {
    const { button, onOpen } = entry(1, "read");
    press(button);
    expect(onOpen).toHaveBeenCalled();
  });
});
