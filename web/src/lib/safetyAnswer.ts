// The host takes one turn per safety card (`safety_block.rs`). This reads its
// refusals of a second one, so a page neither offers the turn again nor calls
// it a failure.

/** "answered": there is nothing left to decide, so the card leaves. "busy":
 *  another copy's answer is on its way and may still fail, so the card stays. */
export type CardRefusal = "answered" | "busy";

export function cardRefusal(error: unknown): CardRefusal | null {
  const text = String((error as Error)?.message ?? error);
  if (/This safety card was already answered|This (safety request|card) is no longer pending/.test(text)) return "answered";
  return text.includes("This safety card is already being answered") ? "busy" : null;
}
