// Run ONE component's own hooks without a DOM: state is kept, effects run.
//
// `pressTree` answers a hook once, which is enough for what a press sends. A
// rule about what a component holds AFTER something happened (a chat opened,
// a list read again) needs state that stays and effects that run. This does
// that for the component it is handed and the hooks it calls; its children
// are returned as elements and never drawn, so a test reaches them through
// their props.
//
// Used with a hoisted mock of "react" in the test file:
//
//   vi.mock("react", async (original) =>
//     (await import("./__fixtures__/runHooks")).withRunningHooks(await original<typeof import("react")>()));
//
// Not React: renders are not batched or interrupted, and a ref given to an
// element stays null.
import type { Context, ReactNode } from "react";

type Effect = { run: () => void | (() => void); deps?: unknown[]; cleanup?: () => void; due: boolean };

let cells: unknown[] = [];
let effects: Effect[] = [];
let next = 0;
let dirty = true;

const same = (a: unknown[] | undefined, b: unknown[] | undefined) =>
  !!a && !!b && a.length === b.length && a.every((value, index) => Object.is(value, b[index]));

function cell<T>(make: () => T): T {
  const index = next++;
  if (!(index in cells)) cells[index] = make();
  return cells[index] as T;
}

function state<S, A>(first: () => S, apply: (held: S, action: A) => S) {
  const held = cell(() => {
    const box = {
      value: first(),
      set: (action: A) => {
        const value = apply(box.value, action);
        if (!Object.is(value, box.value)) { box.value = value; dirty = true; }
      },
    };
    return box;
  });
  return [held.value, held.set] as const;
}

function memo<T>(make: () => T, deps?: unknown[]): T {
  const held = cell(() => ({ deps: undefined as unknown[] | undefined, value: undefined as T, made: false }));
  if (!held.made || !same(held.deps, deps)) Object.assign(held, { deps, value: make(), made: true });
  return held.value;
}

function effect(run: Effect["run"], deps?: unknown[]) {
  const held = cell(() => {
    const made: Effect = { run, due: true };
    effects.push(made);
    return made;
  });
  held.due = held.due || !same(held.deps, deps);
  held.run = run;
  held.deps = deps;
}

export function withRunningHooks<T extends object>(actual: T): T {
  return {
    ...actual,
    useState: (init: unknown) => state(
      () => (typeof init === "function" ? (init as () => unknown)() : init),
      (held: unknown, action: unknown) => (typeof action === "function" ? (action as (v: unknown) => unknown)(held) : action),
    ),
    useReducer: (reduce: (s: unknown, a: unknown) => unknown, arg: unknown, init?: (a: unknown) => unknown) =>
      state(() => (init ? init(arg) : arg), reduce),
    useRef: (value: unknown) => cell(() => ({ current: value })),
    useMemo: memo,
    useCallback: (fn: unknown, deps: unknown[]) => memo(() => fn, deps),
    useEffect: effect,
    useLayoutEffect: effect,
    useInsertionEffect: effect,
    useSyncExternalStore: (subscribe: (changed: () => void) => () => void, read: () => unknown) => {
      effect(() => subscribe(() => { dirty = true; }), [subscribe]);
      return read();
    },
    useContext: (context: Context<unknown> & { _currentValue?: unknown }) => context._currentValue,
    useDeferredValue: (value: unknown) => value,
    useTransition: () => [false, (run: () => void) => run()],
    useId: () => memo(() => `:r${next}:`, []),
    useImperativeHandle: () => {},
  } as T;
}

/** Mount the component and answer how to read it: `settle` renders until
 *  nothing it holds or waits for moves, and hands back the element tree. */
export function mount(component: () => ReactNode) {
  cells = [];
  effects = [];
  dirty = true;
  let tree: ReactNode = null;
  const render = () => {
    dirty = false;
    next = 0;
    tree = component();
    for (const each of effects.filter((e) => e.due)) {
      each.due = false;
      each.cleanup?.();
      each.cleanup = each.run() || undefined;
    }
  };
  return {
    async settle(): Promise<ReactNode> {
      for (let quiet = 0, renders = 0; quiet < 5;) {
        if (dirty) {
          if ((renders += 1) > 500) throw new Error("the component never stopped rendering");
          render();
          quiet = 0;
        } else quiet += 1;
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      return tree;
    },
    unmount() {
      for (const each of effects) each.cleanup?.();
      effects = [];
    },
  };
}
