import { describe, expect, it, vi } from "vitest";
import { SETTLE_MS, settleGuard } from "./drawerGuard";

// Importing the real one opens a socket.
vi.mock("./bridge", () => ({ bridge: { invoke: vi.fn(), on: () => () => {} } }));

/** A control inside the card `card`. */
const control = (card: string, typing = false) => ({
  closest: (selector: string) => {
    if (selector === "[data-drawer-card]") return null;
    if (selector.startsWith("textarea")) return typing ? {} : null;
    return { closest: () => ({ getAttribute: () => card }), contains: () => false };
  },
}) as unknown as EventTarget;

const click = (card: string, timeStamp: number, detail = 1) => ({
  timeStamp, detail, clientX: 5, clientY: 5, target: control(card),
  preventDefault: vi.fn(), stopPropagation: vi.fn(),
});

const ready = (...keys: string[]) => keys.map((key) => ({ key, ready: true }));

describe("a press in the drawer", () => {
  it("does not land on the card that took an answered card's place", () => {
    let now = 0;
    const guard = settleGuard(() => now);
    guard.drawn(ready("one", "two"));
    now = SETTLE_MS;
    const answer = click("one", now);
    guard.click(answer);
    expect(answer.preventDefault).not.toHaveBeenCalled();
    // "one" is answered and leaves; "two" slides up under the pointer.
    guard.drawn(ready("two"));
    now += SETTLE_MS - 1;
    const second = click("two", now);
    guard.click(second);
    expect(second.preventDefault).toHaveBeenCalled();
    expect(second.stopPropagation).toHaveBeenCalled();
    now += 1;
    const meant = click("two", now);
    guard.click(meant);
    expect(meant.preventDefault).not.toHaveBeenCalled();
  });

  it("does not answer a card as the drawer opens under the pointer, or as it gains its card", () => {
    let now = 0;
    const guard = settleGuard(() => now);
    guard.drawn([{ key: "one", ready: false }]);
    const early = click("one", now);
    guard.click(early);
    expect(early.preventDefault).toHaveBeenCalled();
    now = SETTLE_MS * 2;
    guard.drawn(ready("one"));
    const loaded = click("one", now);
    guard.click(loaded);
    expect(loaded.preventDefault).toHaveBeenCalled();
  });

  it("judges a press by when it was made, not when a busy page got to it", () => {
    let now = 0;
    const guard = settleGuard(() => now);
    guard.drawn(ready("one"));
    // Pressed at once, handled well after the card had settled.
    now = SETTLE_MS * 3;
    const late = click("one", 1);
    guard.click(late);
    expect(late.preventDefault).toHaveBeenCalled();
    // And a press made before the card under it moved.
    guard.drawn(ready("two"));
    const before = click("two", now - 1);
    guard.click(before);
    expect(before.preventDefault).toHaveBeenCalled();
  });

  it("leaves a card that stayed where it was, and a key's own click, alone", () => {
    let now = 0;
    const guard = settleGuard(() => now);
    guard.drawn(ready("one", "two"));
    now = SETTLE_MS;
    guard.drawn(ready("one", "two", "three"));
    const above = click("two", now);
    guard.click(above);
    expect(above.preventDefault).not.toHaveBeenCalled();
    const keyed = click("three", now, 0);
    guard.click(keyed);
    expect(keyed.preventDefault).not.toHaveBeenCalled();
  });
});

describe("a key held in the drawer", () => {
  const press = (name: string, repeat: boolean, typing = false) => {
    const event = { key: name, repeat, target: control("one", typing), preventDefault: vi.fn() };
    settleGuard(() => 0).key(event);
    return event.preventDefault.mock.calls.length > 0;
  };

  it("answers once, and still types a held space", () => {
    expect([press("Enter", true), press(" ", true), press("Enter", false)]).toEqual([true, true, false]);
    expect([press("Enter", true, true), press(" ", true, true)]).toEqual([true, false]);
  });
});
