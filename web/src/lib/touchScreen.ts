/** Whether the screen is worked by a finger, where there is no Tab key: the
 *  main pointer is coarse, or there is a coarse pointer and nothing that can
 *  hover (a tablet that reports a fine pointer for a stylus). A touch laptop
 *  with a mouse or trackpad is not one.
 *
 *  `matchMedia` is asked at each call, so a pointer plugged in later counts. */
export function isTouchScreen(
  matches: (query: string) => boolean = (query) =>
    typeof globalThis.matchMedia === "function" && globalThis.matchMedia(query).matches,
): boolean {
  return matches("(pointer: coarse)") || matches("(any-pointer: coarse) and (hover: none)");
}
