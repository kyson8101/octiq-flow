// Gates answered through their chat, by id. Such a gate stays open until its
// coordinator resolves it, so every copy of its card says the answer was sent.
// Page-local: a reload forgets it, and the chat's own history still shows it.
import { useSyncExternalStore } from "react";

const sent = new Set<string>();
const listeners = new Set<() => void>();

export function markGateAnswerSent(gateId: string): void {
  sent.add(gateId);
  listeners.forEach((listener) => listener());
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};

export function useGateAnswerSent(gateId: string | undefined): boolean {
  const read = () => !!gateId && sent.has(gateId);
  return useSyncExternalStore(subscribe, read, read);
}
