// A chat's access level is its own. The app is run for real (its hooks and
// effects, not its children): a saved chat is opened by its link, the roster
// is read again, the person sends, and what is checked is what the page asks
// the host to start and to save.
import { afterEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => {
  const listeners = new Map<string, Set<(payload: unknown) => void>>();
  const calls: { cmd: string; args: Record<string, any> }[] = [];
  const answers: Record<string, (args: Record<string, any>) => unknown> = {};
  const store = new Map<string, string>();
  const storage = {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => { store.set(key, String(value)); },
    removeItem: (key: string) => { store.delete(key); },
    clear: () => store.clear(),
    key: (index: number) => [...store.keys()][index] ?? null,
    get length() { return store.size; },
  };
  const location = { hash: "", pathname: "/", search: "", protocol: "http:", host: "127.0.0.1:1421", hostname: "127.0.0.1", port: "1421", origin: "http://127.0.0.1:1421", href: "http://127.0.0.1:1421/", reload() {} };
  const target = () => ({ addEventListener() {}, removeEventListener() {}, dispatchEvent: () => true });
  const go = (_state: unknown, _title: string, url?: string) => {
    if (url) location.hash = String(url).includes("#") ? String(url).slice(String(url).indexOf("#")) : "";
  };
  const element = (): any => ({
    ...target(), style: { setProperty() {}, removeProperty() {} }, dataset: {}, classList: { add() {}, remove() {}, toggle() {}, contains: () => false },
    setAttribute() {}, removeAttribute() {}, getAttribute: () => null, appendChild() {}, append() {}, remove() {}, querySelector: () => null, querySelectorAll: () => [], focus() {}, blur() {}, contains: () => false,
  });
  const globals: Record<string, unknown> = {
    localStorage: storage,
    sessionStorage: storage,
    location,
    history: { state: null, pushState: go, replaceState: go, back() {} },
    navigator: { userAgent: "test", platform: "test", language: "en", onLine: true, maxTouchPoints: 0, clipboard: {} },
    document: { ...target(), hidden: false, visibilityState: "visible", title: "", documentElement: element(), body: element(), head: element(), activeElement: null, createElement: element, getElementById: () => null, querySelector: () => null, querySelectorAll: () => [], hasFocus: () => true },
    matchMedia: () => ({ ...target(), matches: false, addListener() {}, removeListener() {} }),
    requestAnimationFrame: (run: () => void) => setTimeout(run, 0),
    cancelAnimationFrame: (id: number) => clearTimeout(id),
    ResizeObserver: class { observe() {} unobserve() {} disconnect() {} },
    MutationObserver: class { observe() {} disconnect() {} takeRecords() { return []; } },
    IntersectionObserver: class { observe() {} unobserve() {} disconnect() {} },
    innerWidth: 1440,
    innerHeight: 960,
    ...target(),
  };
  for (const [name, value] of Object.entries(globals)) Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  Object.defineProperty(globalThis, "window", { value: globalThis, configurable: true, writable: true });
  return {
    calls, answers, location, store,
    emit: (event: string, payload: unknown) => { for (const run of listeners.get(event) ?? []) run(payload); },
    bridge: {
      state: "open",
      scopedChats: false,
      invoke: async (cmd: string, args: Record<string, any> = {}) => {
        calls.push({ cmd, args });
        return answers[cmd] ? answers[cmd](args) : null;
      },
      on: (event: string, run: (payload: unknown) => void) => {
        const set = listeners.get(event) ?? new Set();
        listeners.set(event, set.add(run));
        return () => set.delete(run);
      },
      onState: (run: (state: string) => void) => { run("open"); return () => {}; },
      watchChats: async () => {},
      chatsReady: async () => {},
      fileUrl: (path: string) => path,
      openFileInBrowser() {},
      useToken() {},
    },
  };
});

vi.mock("./bridge", () => ({ bridge: host.bridge }));
vi.mock("react", async (original) =>
  (await import("./__fixtures__/runHooks")).withRunningHooks(await original<typeof import("react")>()));

import App from "../App";
import { Composer } from "../components/Composer";
import { elements } from "./__fixtures__/pressTree";
import { mount } from "./__fixtures__/runHooks";

// A chat saved at read whose agent is registered at auto: anything that works
// a level out from the roster, the model or a default says something else.
const lead = { id: "lead", name: "STAR LEAD", role: "leads", agent: "claude", model: "opus", effort: "high", access: "auto", projectId: "starfall", createdAt: 1, updatedAt: 1 };
const saved = { id: "left-1", projectId: "starfall", title: "Talked through the pilot", modelId: "claude:opus", access: "read", createdAt: 1, updatedAt: 1 };

function answer() {
  Object.assign(host.answers, {
    list_workspaces: () => [{ id: "starfall", name: "starfall", primary_path: "/mock/Starfall" }],
    chat_index_list: () => [saved],
    chat_index_deleted: () => [],
    chat_page: () => ({ events: [], context: [], before: null }),
    chat_since: () => [],
    chat_list: () => [],
    chat_activity: () => [],
    chat_queue_state: () => ({ live: false, queuedTurnIds: [] }),
    orchestration_snapshot: () => ({ runs: [], tasks: [], attempts: [], gates: [], messages: [] }),
    permission_pending: () => [],
    team_list: () => [lead],
    team_head: () => lead,
    team_leads: () => [{ chatKey: `chat:${saved.id}`, leadId: lead.id, leadName: lead.name, projectId: "starfall", createdAt: 1 }],
    agent_team_list: () => [],
    handover_list: () => [],
    agent_installs: () => [{ id: "claude", installed: true, path: "/mock/claude" }],
    git_prepare_chat_workspace: (args: { path: string }) => ({ cwd: args.path, branch: "", is_repo: false, is_worktree: false }),
    git_status: () => ({ branch: "", files: [] }),
    git_local_branches: () => ({ is_repo: false, current: "", branches: [], is_worktree: false }),
  });
}

const of = (cmd: string) => host.calls.filter((call) => call.cmd === cmd).map((call) => call.args);
/** Every level the page asked the index to hold for the chat. */
const savedLevels = () => host.calls
  .filter((call) => call.cmd.startsWith("chat_index_save"))
  .flatMap((call) => call.args.entries ?? call.args.metas ?? [call.args.meta])
  .filter((meta) => meta?.id === saved.id && meta.access)
  .map((meta) => meta.access);

async function openSaved() {
  host.calls.length = 0;
  host.store.clear();
  host.store.set("octiq.agentsMode", "on");
  host.location.hash = `#/p/starfall/c/${saved.id}`;
  answer();
  const app = mount(App);
  const composer = async () => {
    const found = elements(await app.settle()).find((element) => element.type === Composer);
    if (!found) throw new Error("no composer on the page");
    return found.props as any;
  };
  expect((await composer()).session).toBe(saved.id);
  return { app, composer };
}

describe("a saved chat keeps its own access level", () => {
  let app: ReturnType<typeof mount> | undefined;
  afterEach(() => app?.unmount());

  it("is opened and sent to at the level it was saved at, after the roster is read again", async () => {
    const opened = await openSaved();
    app = opened.app;
    const reads = of("team_list").length;
    host.emit("team-changed", null);
    const composer = await opened.composer();
    expect(of("team_list").length).toBeGreaterThan(reads);
    expect(composer.access).toBe("read");
    expect(of("chat_start")).toEqual([]);

    composer.onSend("Yes, draft the colder open", []);
    await opened.app.settle();
    await new Promise((resolve) => setTimeout(resolve, 900));
    await opened.app.settle();

    expect(of("chat_start")).toMatchObject([{ key: `chat:${saved.id}`, access: "read" }]);
    expect(of("chat_set_access")).toEqual([]);
    expect(savedLevels().length).toBeGreaterThan(0);
    expect(new Set(savedLevels())).toEqual(new Set(["read"]));
  });
});
