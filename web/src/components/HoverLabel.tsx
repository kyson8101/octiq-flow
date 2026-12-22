// What an icon-only button is, said under it as soon as a mouse rests on it or
// the keyboard reaches it.
//
// The words are the button's own `title`, so there is one wording to keep. The
// browser would show the same title about a second later, on top of this: it is
// taken off the button while the label is up and put back when it goes. The
// accessible name is `aria-label`, which nothing here touches.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type FocusEvent, type PointerEvent } from "react";
import "./HoverLabel.css";

/** Long enough that crossing the row on the way elsewhere shows nothing. */
export const LABEL_DELAY_MS = 180;

/** Where a label's left edge goes: centred on its button, inside its row. */
export function labelLeft(centre: number, width: number, room: number, margin = 6): number {
  return Math.max(margin, Math.min(centre - width / 2, room - width - margin));
}

/** The task details button is icon-only too, without the shared mark. */
const BUTTON = "[data-icon-action], .chat-task-action";

type Shown = { text: string; centre: number; top: number };

/** Handlers for the row, and the label to draw in it. The row must be
 *  positioned: the label is placed against it. */
export function useHoverLabel() {
  const [shown, setShown] = useState<Shown | null>(null);
  const label = useRef<HTMLSpanElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const taken = useRef<{ button: HTMLElement; title: string } | null>(null);

  const hide = useCallback(() => {
    clearTimeout(timer.current);
    const was = taken.current;
    taken.current = null;
    // React may have written a newer title in the meantime: that one stays.
    if (was && !was.button.hasAttribute("title")) was.button.setAttribute("title", was.title);
    setShown(null);
  }, []);
  useEffect(() => hide, [hide]);

  const show = (row: HTMLElement, target: EventTarget, delay: number) => {
    const button = target instanceof Element ? target.closest<HTMLElement>(BUTTON) : null;
    if (!button?.title || !row.contains(button) || button === taken.current?.button) return;
    // From one button straight to the next, there is nothing left to wait for.
    const wait = taken.current ? 0 : delay;
    hide();
    timer.current = setTimeout(() => {
      const text = button.getAttribute("title");
      if (!text || !button.isConnected) return;
      const box = button.getBoundingClientRect();
      const frame = row.getBoundingClientRect();
      taken.current = { button, title: text };
      button.removeAttribute("title");
      setShown({ text, centre: box.left + box.width / 2 - frame.left, top: box.bottom - frame.top + 6 });
    }, wait);
  };

  useLayoutEffect(() => {
    const element = label.current;
    const row = element?.offsetParent;
    if (!element || !row || !shown) return;
    element.style.left = `${labelLeft(shown.centre, element.offsetWidth, row.clientWidth)}px`;
  }, [shown]);

  return {
    handlers: {
      onPointerOver: (event: PointerEvent<HTMLElement>) => {
        if (event.pointerType === "mouse") show(event.currentTarget, event.target, LABEL_DELAY_MS);
      },
      onPointerOut: (event: PointerEvent<HTMLElement>) => {
        const from = event.target instanceof Element ? event.target.closest(BUTTON) : null;
        if (from && !(event.relatedTarget instanceof Node && from.contains(event.relatedTarget))) {
          // Kept for a move onto the next button, which hides it itself.
          const next = event.relatedTarget instanceof Element ? event.relatedTarget.closest(BUTTON) : null;
          if (!next || !event.currentTarget.contains(next)) hide();
        }
      },
      // The press answers for itself: what it opens may be right under here.
      onPointerDown: hide,
      onFocus: (event: FocusEvent<HTMLElement>) => {
        if (event.target.matches(":focus-visible")) show(event.currentTarget, event.target, 0);
      },
      onBlur: hide,
    },
    label: shown && <span ref={label} className="hover-label" style={{ top: shown.top }} aria-hidden="true">{shown.text}</span>,
  };
}
