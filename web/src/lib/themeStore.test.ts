import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MANAGED } from "./theme";
import { BUILT_IN, DARK_MODE, LIGHT_MODE, THEME_EVENT, THEMES } from "./themeStore";

describe("appearance switching", () => {
  let store: typeof import("./themeStore");
  let properties: Map<string, string>;
  let attributes: Map<string, string>;
  let storage: Map<string, string>;
  let dispatch: ReturnType<typeof vi.fn>;

  beforeEach(async () => {
    vi.resetModules();
    store = await import("./themeStore");
    properties = new Map();
    attributes = new Map();
    storage = new Map();
    dispatch = vi.fn();
    vi.stubGlobal("document", { documentElement: {
      style: {
        setProperty: (key: string, value: string) => properties.set(key, value),
        removeProperty: (key: string) => properties.delete(key),
      },
      setAttribute: (key: string, value: string) => attributes.set(key, value),
      removeAttribute: (key: string) => attributes.delete(key),
    } });
    vi.stubGlobal("window", { dispatchEvent: dispatch });
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => storage.set(key, value),
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("restores dark appearance without leaking the previous light palette", () => {
    store.applyTheme(LIGHT_MODE);
    expect(attributes.get("data-color-scheme")).toBe("light");
    expect(store.savedThemeId()).toBe(LIGHT_MODE);
    expect(properties.get("--bg-0")).toBe("#f7f7f7");
    store.applyTheme(BUILT_IN);
    expect(attributes.get("data-color-scheme")).toBe("dark");
    expect(attributes.has("data-theme")).toBe(false);
    for (const property of MANAGED) expect(properties.has(property)).toBe(false);
    expect(store.savedThemeId()).toBe(BUILT_IN);
    expect(dispatch.mock.calls.at(-1)?.[0].type).toBe(THEME_EVENT);
  });

  it("only exposes Light and Dark", () => {
    expect(THEMES.map(({ id }) => id)).toEqual([LIGHT_MODE, DARK_MODE]);
  });

  it("defaults each scheme to Light and Dark", () => {
    expect(store.lastThemeIdForScheme("light")).toBe(LIGHT_MODE);
    expect(store.lastThemeIdForScheme("dark")).toBe(DARK_MODE);
    expect(store.oppositeThemeId()).toBe(LIGHT_MODE);
    expect(store.oppositeThemeId(LIGHT_MODE)).toBe(DARK_MODE);
  });

  it("recalls the light choice from persistent storage after module reload", async () => {
    store.applyTheme(LIGHT_MODE);
    vi.resetModules();
    const reloaded = await import("./themeStore");
    expect(reloaded.lastThemeIdForScheme("light")).toBe(LIGHT_MODE);
    expect(reloaded.savedThemeId()).toBe(LIGHT_MODE);
  });

  it("preserves an existing saved scheme on the first toggle", () => {
    storage.set("octiq.theme", DARK_MODE);
    store.applyTheme(store.oppositeThemeId());
    expect(store.savedThemeId()).toBe(LIGHT_MODE);
    expect(store.oppositeThemeId()).toBe(DARK_MODE);
  });

  it("ignores retired or wrong-scheme history", () => {
    storage.set("octiq.theme.last-light", "retired");
    storage.set("octiq.theme.last-dark", LIGHT_MODE);
    expect(store.lastThemeIdForScheme("light")).toBe(LIGHT_MODE);
    expect(store.lastThemeIdForScheme("dark")).toBe(DARK_MODE);
  });

  it("still applies the palette and announces the change when storage is blocked", () => {
    vi.stubGlobal("localStorage", {
      getItem: () => { throw new Error("blocked"); },
      setItem: () => { throw new Error("quota"); },
    });
    expect(() => store.applyTheme(LIGHT_MODE)).not.toThrow();
    expect(attributes.get("data-theme")).toBe(LIGHT_MODE);
    expect(dispatch.mock.calls.at(-1)?.[0].type).toBe(THEME_EVENT);
  });

  it("toggles twice and preserves this visit's scheme history when storage writes exceed quota", () => {
    storage.set("octiq.theme", DARK_MODE);
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: () => { throw new DOMException("Full", "QuotaExceededError"); },
    });
    store.applyTheme(LIGHT_MODE);
    store.applyTheme(store.oppositeThemeId());
    expect(attributes.has("data-theme")).toBe(false);
    store.applyTheme(store.oppositeThemeId());
    expect(attributes.get("data-theme")).toBe(LIGHT_MODE);
    expect(store.currentThemeId()).toBe(LIGHT_MODE);
    expect(dispatch.mock.calls.at(-1)?.[0].detail).toBe(LIGHT_MODE);
    expect(store.lastThemeIdForScheme("dark")).toBe(DARK_MODE);
    expect(store.lastThemeIdForScheme("light")).toBe(LIGHT_MODE);
    expect(storage.get("octiq.theme")).toBe(DARK_MODE);
  });

  it("can switch both ways when storage reads and writes are blocked", () => {
    vi.stubGlobal("localStorage", {
      getItem: () => { throw new Error("blocked"); },
      setItem: () => { throw new Error("blocked"); },
    });
    store.applyTheme(LIGHT_MODE);
    store.applyTheme(store.oppositeThemeId());
    expect(attributes.get("data-color-scheme")).toBe("dark");
    store.applyTheme(store.oppositeThemeId());
    expect(attributes.get("data-theme")).toBe(LIGHT_MODE);
  });

  it("migrates retired theme ids to a supported mode", () => {
    storage.set("octiq.theme", "one-light");
    expect(store.savedThemeId()).toBe(LIGHT_MODE);
    // The retired light modes open in Light, the dark ones and anything
    // unknown in Dark.
    for (const id of ["manga", "comic", "xp"]) {
      storage.set("octiq.theme", id);
      expect(store.savedThemeId(), id).toBe(LIGHT_MODE);
    }
    for (const id of ["fun", "candyland", "guofeng", "cyberpunk", "octiq", "sage"]) {
      storage.set("octiq.theme", id);
      expect(store.savedThemeId(), id).toBe(DARK_MODE);
    }
  });
});
