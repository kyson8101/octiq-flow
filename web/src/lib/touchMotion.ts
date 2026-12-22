// The small answers the app gives a hand: a button dips while it is pressed,
// the chat list's highlight travels to the chat that was picked, the chat that
// opens fades in, and a project's chats slide shut and open.
//
// All of it eases out with no overshoot, inside the app's 90 to 220 ms, and
// none of it is waited for: the state has already changed when a move starts,
// so a press in the middle of one lands where it would have anyway. Reduced
// motion gets the end state at once.
import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { ROW_MOVE_EASE } from "./rowMotion";

export const PRESS_IN_MS = 90;
export const PRESS_OUT_MS = 180;
export const GLIDE_MS = 220;
export const FOLD_MS = 200;
export const SWITCH_MS = 160;

/** The furthest the highlight is seen to travel. From further off it starts
 *  this far away: a bar crossing the whole column in 220 ms is a flash. */
export const GLIDE_REACH = 180;

function still(): boolean {
  return typeof window === "undefined" || typeof Element === "undefined" || typeof Element.prototype.animate !== "function"
    || !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

/** How far a pressed button shrinks: about two pixels off each edge, whatever
 *  its size. One ratio for all would leave an icon still and make a whole
 *  chat row jump. */
export function pressScale(width: number, height: number): number {
  const longest = Math.max(width, height, 1);
  return Math.max(0.92, 1 - 4 / longest);
}

/** Every enabled button dips under the pointer, from one listener. `scale` is
 *  a property of its own, so a button that already uses `transform` keeps it. */
export function installPressMotion(root: Document = document): () => void {
  let held: { button: HTMLElement; dip: Animation; to: number } | null = null;
  const release = () => {
    if (!held) return;
    const { button, dip, to } = held;
    held = null;
    dip.cancel();
    button.animate([{ scale: to }, { scale: 1 }], { duration: PRESS_OUT_MS, easing: ROW_MOVE_EASE });
  };
  const press = (event: PointerEvent) => {
    release();
    if (event.button !== 0 || still()) return;
    const button = event.target instanceof Element ? event.target.closest<HTMLElement>("button") : null;
    if (!button || (button as HTMLButtonElement).disabled) return;
    const to = pressScale(button.offsetWidth, button.offsetHeight);
    held = { button, to, dip: button.animate([{ scale: 1 }, { scale: to }], { duration: PRESS_IN_MS, easing: "ease-out", fill: "forwards" }) };
  };
  const listen = { capture: true, passive: true } as const;
  root.addEventListener("pointerdown", press, listen);
  // A scroll that starts on a button cancels the press: it must not stay down.
  for (const end of ["pointerup", "pointercancel", "dragstart"]) root.addEventListener(end, release, listen);
  window.addEventListener("blur", release);
  return () => {
    root.removeEventListener("pointerdown", press, listen);
    for (const end of ["pointerup", "pointercancel", "dragstart"]) root.removeEventListener(end, release, listen);
    window.removeEventListener("blur", release);
  };
}

/** Where the highlight starts its travel, as an offset from where it ends. */
export function glideFrom(distance: number): number {
  return Math.max(-GLIDE_REACH, Math.min(GLIDE_REACH, distance));
}

/** The highlight of the chat list travels from the chat that was open to the
 *  one that is. What travels is a stand-in behind the rows, there only for the
 *  move: the highlight itself is the row's own, so nothing has to follow the
 *  list when it scrolls, folds or reorders. */
export function useHighlightGlide(root: RefObject<HTMLElement | null>, current: string | null): void {
  const was = useRef(current);
  useLayoutEffect(() => {
    const from = was.current;
    was.current = current;
    const list = root.current;
    if (!list || !from || !current || from === current || still()) return;
    const row = (id: string) => list.querySelector<HTMLElement>(`li[data-row="${CSS.escape(id)}"] > .chat-row-content > .chat`);
    const left = row(from);
    const now = row(current);
    if (!left || !now) return;
    const frame = list.getBoundingClientRect();
    const start = left.getBoundingClientRect();
    const end = now.getBoundingClientRect();
    const plate = document.createElement("div");
    plate.className = "chat-glide";
    plate.setAttribute("aria-hidden", "true");
    plate.style.cssText = `top:${end.top - frame.top + list.scrollTop}px;left:${end.left - frame.left}px;width:${end.width}px;height:${end.height}px;`;
    plate.style.setProperty("--chat-project-color", getComputedStyle(now).getPropertyValue("--chat-project-color"));
    list.append(plate);
    const timing = { duration: GLIDE_MS, easing: ROW_MOVE_EASE };
    const travel = plate.animate([{ transform: `translateY(${glideFrom(start.top - end.top)}px)` }, { transform: "none" }], timing);
    // Until it arrives, neither row draws a highlight of its own.
    const bare = { backgroundColor: "transparent", boxShadow: "none" };
    const quiet = [left, now].map((each) => each.animate([bare, bare], { duration: GLIDE_MS }));
    const done = () => { plate.remove(); for (const each of quiet) each.cancel(); };
    travel.onfinish = done;
    return () => { travel.cancel(); done(); };
  }, [current, root]);
}

/** The transcript that opens comes in with a short fade. The scroller, never
 *  what is in it: one window's worth of layer, however long the chat is. */
export function useSwitchFade(scroller: RefObject<HTMLElement | null>, id: string | undefined): void {
  const was = useRef(id);
  useLayoutEffect(() => {
    const from = was.current;
    was.current = id;
    if (!scroller.current || !from || !id || from === id || still()) return;
    const fade = scroller.current.animate([{ opacity: 0.25 }, { opacity: 1 }], { duration: SWITCH_MS, easing: ROW_MOVE_EASE });
    return () => fade.cancel();
  }, [id, scroller]);
}

/** Whether a folding thing is still drawn, and the box to fold. Shut, it is
 *  drawn until it has finished closing, and then not at all. A press in the
 *  middle turns it round from the height it had. */
export function useFoldMotion(open: boolean): { box: RefObject<HTMLDivElement | null>; drawn: boolean } {
  const box = useRef<HTMLDivElement>(null);
  const [drawn, setDrawn] = useState(open);
  if (open && !drawn) setDrawn(true);
  const was = useRef(open);
  const running = useRef<Animation | null>(null);
  useLayoutEffect(() => {
    const element = box.current;
    if (was.current === open) return;
    was.current = open;
    if (!element || still()) { if (!open) setDrawn(false); return; }
    const mid = running.current ? element.getBoundingClientRect().height : null;
    running.current?.cancel();
    const full = element.scrollHeight;
    const from = mid ?? (open ? 0 : full);
    const shut = { height: "0px", opacity: 0 };
    const whole = { height: `${full}px`, opacity: 1 };
    const start = { height: `${from}px`, opacity: full ? from / full : 1 };
    element.style.overflow = "clip";
    // Held at nothing until React has taken the rows away, or they would show
    // whole for the frame between.
    const move = element.animate([start, open ? whole : shut], { duration: FOLD_MS, easing: ROW_MOVE_EASE, fill: open ? "none" : "forwards" });
    running.current = move;
    move.onfinish = () => {
      if (running.current !== move) return;
      if (open) { running.current = null; element.style.overflow = ""; }
      else setDrawn(false);
    };
  }, [open]);
  useLayoutEffect(() => {
    if (drawn) return;
    running.current?.cancel();
    running.current = null;
    if (box.current) box.current.style.overflow = "";
  }, [drawn]);
  return { box, drawn };
}
