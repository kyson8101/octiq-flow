// A press or a key in the action drawer that was aimed at what stood there a
// moment ago.
//
// The drawer is a list: a card that is answered leaves, and the next one
// slides up under the pointer. `lib/pressGuard` already drops a repeat of a
// noted press; this notes every press in the list, and ignores pointer
// presses on a card for a moment after it appears or moves, whoever answered
// the card that was there.
import { shifted } from "./drawerCards";
import { heldKey, notePress } from "./pressGuard";

/** How long a card that just appeared or moved ignores the pointer. */
export const SETTLE_MS = 600;

const CONTROL = "button, [role=button], summary, a, label, input[type=checkbox], input[type=radio]";

type Click = {
  detail: number; clientX: number; clientY: number;
  /** When the press was made, on the clock `now` reads. A busy page handles
   *  it later, so it is judged by this, not by when it is handled. */
  timeStamp: number;
  target: EventTarget; preventDefault: () => void; stopPropagation: () => void;
};
type Key = { key: string; repeat: boolean; target: EventTarget; preventDefault: () => void };

const closest = (target: EventTarget, selector: string): Element | null =>
  (target as Element).closest?.(selector) ?? null;

export function settleGuard(now: () => number = () => performance.now()) {
  let before: string[] | null = null;
  const moved = new Map<string, number>();
  const settling = (key: string, at = now()) => at - (moved.get(key) ?? -Infinity) < SETTLE_MS;
  return {
    /** The list as just drawn: each card's key, and whether it has its card
     *  (a row that gains one is a new thing under the pointer). */
    drawn(cards: readonly { key: string; ready: boolean }[]) {
      const after = cards.map((card) => `${card.ready ? "1" : "0"}${card.key}`);
      for (const id of before ? shifted(before, after) : after) moved.set(id.slice(1), now());
      before = after;
    },
    settling,
    /** `onClickCapture` of the list. A key's click (`detail` 0) has no spot. */
    click(event: Click) {
      const control = closest(event.target, CONTROL);
      if (!control) return;
      const card = closest(control, "[data-drawer-card]")?.getAttribute("data-drawer-card");
      if (event.detail !== 0 && card && settling(card, event.timeStamp)) {
        event.preventDefault();
        event.stopPropagation();
      }
      notePress({ detail: event.detail, clientX: event.clientX, clientY: event.clientY, currentTarget: control });
    },
    /** `onKeyDownCapture` of the list: a held key answers once. In a text box
     *  only its Enter is dropped, so a held space still types. */
    key(event: Key) {
      if (!heldKey(event)) return;
      const typing = closest(event.target, "textarea, input:not([type=checkbox]):not([type=radio])");
      if (!typing || event.key === "Enter") event.preventDefault();
    },
  };
}
