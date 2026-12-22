// What a card does differently when it is the action drawer's copy of a card
// the chat may be showing too (`components/ActionDrawer`).
//
// The provider is the drawer, and it holds what has been typed into its cards
// for the life of the page: closing the drawer unmounts them, and nothing
// typed is lost. A card outside the drawer finds no provider and keeps its
// state as before.
import { createContext, useContext, useState, type Dispatch, type SetStateAction } from "react";

export type Drafts = Map<string, unknown>;

export const DrawerDrafts = createContext<Drafts | null>(null);

/** Whether this is the drawer's copy. Such a copy does not speak for the
 *  transcript: it registers no waiting block and moves no handover identity. */
export const useInDrawer = (): boolean => useContext(DrawerDrafts) !== null;

/** `useState`, kept by `key` while the card is in the drawer. */
export function useDraft<T>(key: string, initial: T): [T, Dispatch<SetStateAction<T>>] {
  const drafts = useContext(DrawerDrafts);
  const [value, setValue] = useState<T>(() => (drafts?.has(key) ? (drafts.get(key) as T) : initial));
  const set: Dispatch<SetStateAction<T>> = (next) => {
    if (typeof next !== "function") {
      // Written here, not on the next render: a card that leaves before it
      // renders again still has what was last said.
      drafts?.set(key, next);
      setValue(next);
      return;
    }
    setValue((before) => {
      const after = (next as (before: T) => T)(before);
      drafts?.set(key, after);
      return after;
    });
  };
  return [value, set];
}
