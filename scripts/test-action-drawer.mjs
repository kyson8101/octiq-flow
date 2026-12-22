// REAL SERVER + REAL APP, stub providers, isolated HOME. Never port 1421.
// node scripts/test-action-drawer.mjs /path/to/octiq-server
// OCTIQ_WEB_ROOT and PLAYWRIGHT_MODULE may point at an isolated client/tool install.
//
// Every kind of card is raised the way an agent raises it (the stub calls the
// host's own hooks, and the ledger's waits are seeded from host fixtures), and
// answered in the action drawer from a page that never opened its chat.
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { readFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer as netServer } from "node:net";
import { browserPaths } from "./browser-paths.mjs";
const { webRoot, require, moduleUrl } = browserPaths(import.meta.url);
const { build, preview } = await import(moduleUrl(require.resolve("vite")));
const { chromium } = await import(moduleUrl(process.env.PLAYWRIGHT_MODULE || "playwright"));
const binary = resolve(process.argv[2] || "src-tauri/target/debug/octiq-server");
const evidence = process.env.OCTIQ_EVIDENCE_DIR || await mkdtemp(join(tmpdir(), "octiq-action-drawer-evidence-"));
await mkdir(evidence, { recursive: true });
const widths = (process.env.OCTIQ_WIDTHS || "1280,390").split(",").map(Number);
const wait = async (label, read, timeout = 30_000) => {
  const until = Date.now() + timeout;
  while (Date.now() < until) { const result = await read(); if (result) return result; await new Promise(resolve => setTimeout(resolve, 80)); }
  throw new Error(`Timed out: ${label}`);
};

function stub() {
  const fs = require("node:fs");
  const chat = process.env.OCTIQ_CHAT_KEY || "";
  const log = entry => fs.appendFileSync(process.env.STUB_LOG, JSON.stringify({ chat, cwd: process.cwd(), ...entry }) + "\n");
  if (process.argv.includes("--version")) { console.log("stub 1.0.0"); return; }
  if (process.argv.includes("mcp") || process.argv.includes("models")) { console.log("[]"); return; }
  log({ argv: process.argv.slice(2).filter(arg => arg.length < 80), access: process.env.OCTIQ_ACCESS });
  const out = event => console.log(JSON.stringify(event));
  const session = `stub-${process.pid}`;
  const post = async (path, body) => {
    const response = await fetch(`http://127.0.0.1:${process.env.OCTIQ_HOOK_PORT}${path}`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-octiq-chat-capability": process.env.OCTIQ_CHAT_CAPABILITY },
      body: JSON.stringify({ chatKey: chat, sessionKey: process.env.OCTIQ_SESSION_KEY || chat, launchId: process.env.OCTIQ_LAUNCH_ID, ...body }),
    });
    log({ hook: path, status: response.status, reply: await response.text() });
  };
  const said = text => out({ type: "assistant", message: { role: "assistant", content: [{ type: "text", text }] } });
  const done = () => out({ type: "result", subtype: "success", is_error: false, session_id: session, result: "Ready" });
  const call = (id, name, input) => out({ type: "assistant", message: { role: "assistant", content: [{ type: "tool_use", id, name, input }] } });
  const scenes = {
    async permission() {
      const input = { command: "./scripts/migrate-billing.sh --apply --target staging --verify-rows" };
      call(`toolu_${process.pid}`, "Bash", input);
      await post("/hook/permission", { toolName: "Bash", toolInput: input, toolUseId: `toolu_${process.pid}`, cwd: process.cwd(), access: "manual" });
    },
    async ask() {
      await post("/hook/ask", { questions: [
        { question: "Which release plan should this follow?", options: [{ label: "Ship on Friday" }, { label: "Hold until the audit" }], recommended: 0 },
        { question: "What should the release note say? 发布说明要写什么？" },
      ] });
    },
    async access() {
      await post("/hook/access", { action: "request", args: { level: "full", reason: "The docs build writes outside the project folder." } });
    },
    async outage() {
      const id = `toolu_outage_${process.pid}`;
      call(id, "Bash", { command: "pnpm run index:rebuild --all" });
      out({ type: "system", subtype: "permission_denied", decision_reason_type: "classifier", decision_reason: "Classifier unavailable", tool_name: "Bash", tool_use_id: id, message: "Claude's safety check was unavailable." });
      out({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, is_error: true, content: "Claude's safety check was unavailable." }] } });
    },
    async handover() {
      await post("/hook/handover", { wait: false, args: { recipient: "self", requestId: `handover-${process.pid}`, brief: { objective: "Finish the access audit and write up what is left." } } });
    },
  };
  require("node:readline").createInterface({ input: process.stdin }).on("line", async line => {
    let message; try { message = JSON.parse(line); } catch { return; }
    if (message.type === "control_request") return out({ type: "control_response", response: { subtype: "success", request_id: message.request_id, response: {} } });
    if (message.type !== "user") return;
    log({ user: JSON.stringify(message.message?.content) });
    out({ type: "system", subtype: "init", session_id: session, model: "sonnet", tools: [] });
    const scene = /scene:([a-z]+)/.exec(line)?.[1];
    const marker = `${process.env.STUB_LOG}.${chat.replace(/\W/g, "_")}`;
    if (scene && scenes[scene] && !fs.existsSync(marker)) {
      fs.writeFileSync(marker, scene);
      try { await scenes[scene](); } catch (error) { log({ error: String(error) }); }
    }
    said("Noted by the stub provider.");
    done();
  });
}

/** The chats with a card, by project. `scene` is what the stub raises in one
 *  the script starts; the others come from the seeded ledger. */
const CHATS = [
  { id: "perm-atlas", project: "atlas", title: "Migrate billing 迁移账单数据表并逐行核对金额是否一致再切换读写流量", access: "manual", scene: "permission" },
  { id: "perm-borealis", project: "borealis", title: "Migrate ledger 迁移总账数据表并逐行核对金额是否一致再切换读写流量", access: "manual", scene: "permission" },
  { id: "ask-borealis", project: "borealis", title: "Choose the release plan", access: "auto", scene: "ask" },
  { id: "access-atlas", project: "atlas", title: "Publish the docs site", access: "manual", scene: "access" },
  { id: "outage-borealis", project: "borealis", title: "Nightly index rebuild", access: "auto", scene: "outage" },
  // A handover needs its folder to itself, so it is alone in its project.
  { id: "handover-cygnus", project: "cygnus", title: "Access audit", access: "auto", scene: "handover" },
  { id: "main-gate", project: "atlas", title: "Recover the failed task", access: "full" },
  { id: "main-failure", project: "borealis", title: "Retry the failed build", access: "full" },
  { id: "main-ask", project: "borealis", title: "Cut-over coordinator", access: "full" },
];
const OPEN_CHAT = { id: "notes-atlas", project: "atlas", title: "Notes with nothing waiting", access: "auto" };

// The built client, in a folder of its own: every page of this script loads
// the whole app, and `web/dist` is what a live server on this checkout serves.
const dist = await mkdtemp(join(tmpdir(), "octiq-action-drawer-dist-"));
await build({ root: webRoot, logLevel: "error", build: { outDir: dist, emptyOutDir: true, chunkSizeWarningLimit: 100_000 } });
const started = Date.now();
const step = text => console.log(`${Math.round((Date.now() - started) / 1000)}s ${text}`);
const browser = await chromium.launch({ headless: true, ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {}) });
const results = [];
try {
  for (const width of widths) {
    const scratch = await mkdtemp(join(tmpdir(), "octiq-action-drawer-"));
    const taskHome = join(scratch, "home"), bin = join(scratch, "bin");
    const repos = Object.fromEntries(["atlas", "borealis", "cygnus"].map(key => [key, join(scratch, key)]));
    const profile = join(taskHome, ".octiqflow/profiles/default");
    for (const folder of [taskHome, bin, profile, ...Object.values(repos)]) await mkdir(folder, { recursive: true });
    for (const repo of Object.values(repos)) {
      await writeFile(join(repo, "README.md"), "# Scratch action drawer\n");
      for (const args of [["init", "-q", "-b", "develop"], ["add", "README.md"], ["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-qm", "fixture"]]) execFileSync("git", args, { cwd: repo });
    }
    for (const cli of ["claude", "codex", "agy", "pi"]) await writeFile(join(bin, cli), `#!${process.execPath}\n(${stub.toString()})();\n`, { mode: 0o755 });
    const shell = join(bin, "fixture-shell");
    await writeFile(shell, '#!/bin/sh\nif [ "$1" = "-lc" ]; then shift; exec /bin/sh -c "$@"; fi\nif [ "$1" = "-l" ]; then shift; fi\nexec /bin/sh "$@"\n', { mode: 0o755 });
    const chat = id => CHATS.find(item => item.id === id);
    const workspace = key => ({ id: `project-${key}`, name: key[0].toUpperCase() + key.slice(1), primary_path: repos[key] });

    // The ledger's waits, derived from host fixtures: old disk paths and
    // provider settings are replaced only with the scratch repo and stub.
    const stored = { version: 1, runs: {}, tasks: {}, attempts: {}, gates: {} };
    const ledger = {};
    for (const [kind, file, id] of [["gate", "failure_escalated", "main-gate"], ["failure", "failure_awaits_person", "main-failure"]]) {
      const scene = JSON.parse(await readFile(join(webRoot, "src/lib/__fixtures__/host", `${file}.json`), "utf8"));
      const original = scene.runs[0].coordinatorChatKey;
      const source = JSON.parse(JSON.stringify(scene), (_, v) => v === original ? `chat:${id}` : v);
      const run = source.runs[0], cwd = repos[chat(id).project];
      Object.assign(run, { coordinatorChatKey: `chat:${id}`, rootPath: cwd, workspaceId: `project-${chat(id).project}`, workspaceMode: "direct", workerDefaults: null });
      for (const task of source.tasks) {
        delete task.workspaceProposal;
        delete task.workspace;
        task.title = kind === "gate" ? "Choose how to recover this task" : "Retry the failed build";
      }
      for (const attempt of source.attempts) Object.assign(attempt, { cwd, branch: "develop", isWorktree: false, agent: "claude", model: "sonnet", access: "full" });
      for (const key of Object.keys(stored).filter(key => key !== "version")) for (const item of source[key] ?? []) stored[key][item.id] = item;
      ledger[kind] = { run, task: source.tasks[0], gate: source.gates[0] };
    }
    const now = Date.now();
    const askRun = { ...ledger.gate.run, id: "run_cutover", coordinatorChatKey: "chat:main-ask", objective: "Cut over the database", rootPath: repos.borealis, workspaceId: "project-borealis" };
    const askGate = { id: "gate_cutover", runId: askRun.id, createdByChatKey: "chat:main-ask", targetChatKey: "chat:main-ask", question: "Cut over tonight or wait for the next window?", options: ["Tonight", "Next window"], status: "open", awaits: "person", createdAt: now, updatedAt: now };
    stored.runs[askRun.id] = askRun;
    stored.gates[askGate.id] = askGate;
    await writeFile(join(profile, "orchestrations.json"), JSON.stringify(stored));
    await writeFile(join(profile, "workspaces.json"), JSON.stringify({ workspaces: Object.keys(repos).map(workspace) }));

    const allocator = netServer(); await new Promise(resolve => allocator.listen(0, "127.0.0.1", resolve));
    const port = allocator.address().port; await new Promise(resolve => allocator.close(resolve));
    assert.notEqual(port, 1421);
    const token = "isolated-drawer-fixture";
    const stubLog = join(scratch, "stub.jsonl");
    const server = spawn(binary, [], { env: { ...process.env, HOME: taskHome, USERPROFILE: taskHome, SHELL: shell,
      PATH: `${bin}:${process.env.PATH}`, STUB_LOG: stubLog, OCTIQ_WEB_BIND: "127.0.0.1", OCTIQ_WEB_PORT: String(port), OCTIQ_WEB_TOKEN: token, OCTIQ_CHAT_IDLE_MINS: "0" }, stdio: ["ignore", "pipe", "pipe"] });
    let serverLog = "", socket, vite;
    const contexts = [], errors = [];
    server.stdout.on("data", data => { serverLog += data; }); server.stderr.on("data", data => { serverLog += data; });
    const logged = () => existsSync(stubLog) ? readFileSync(stubLog, "utf8").split("\n").filter(Boolean).map(JSON.parse) : [];
    const hooks = (id, path) => logged().filter(entry => entry.chat === `chat:${id}` && entry.hook === path);
    const turns = id => logged().filter(entry => entry.chat === `chat:${id}` && entry.user !== undefined);
    try {
      await wait("scratch server", async () => { try { return (await fetch(`http://127.0.0.1:${port}/healthz`)).ok; } catch { return false; } });
      socket = new WebSocket(`ws://127.0.0.1:${port}/ws?token=${token}`);
      await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
      let sequence = 0; const replies = new Map();
      socket.onmessage = ({ data }) => { const frame = JSON.parse(data); if (frame.t !== "reply") return; const pending = replies.get(frame.id); if (!pending) return; replies.delete(frame.id); frame.ok ? pending.resolve(frame.result) : pending.reject(new Error(frame.error)); };
      const invoke = (cmd, args = {}) => new Promise((resolve, reject) => { const id = ++sequence; replies.set(id, { resolve, reject }); socket.send(JSON.stringify({ t: "invoke", id, cmd, args })); });
      for (const item of [...CHATS, OPEN_CHAT]) await invoke("chat_index_save", { meta: { id: item.id, projectId: `project-${item.project}`, title: item.title, cwd: repos[item.project], modelId: "claude:sonnet", access: item.access, sessionId: `fixture-${item.id}`, coordinatesRun: item.id.startsWith("main-") } });
      vite = await preview({ root: webRoot, logLevel: "error", build: { outDir: dist }, preview: { host: "127.0.0.1", port: 0, proxy: {
        "/ws": { target: `ws://127.0.0.1:${port}`, ws: true },
        "/auth": `http://127.0.0.1:${port}`, "/token": `http://127.0.0.1:${port}`,
      } } });
      const base = `http://127.0.0.1:${vite.httpServer.address().port}`;
      const urlOf = item => `${base}/?token=${token}#/p/project-${item.project}/c/${item.id}`;
      const open = async ({ theme = "dark", height = 900, route } = {}) => {
        const context = await browser.newContext({ viewport: { width, height }, reducedMotion: "reduce", hasTouch: width < 700 });
        contexts.push(context);
        await context.addInitScript(([token, theme]) => {
          localStorage.setItem("octiq.web.token", token); localStorage.setItem("octiq.agentsMode", "on");
          localStorage.setItem("octiq.v2.gitColumn", "0"); localStorage.setItem("octiq.theme", theme);
        }, [token, theme]);
        const page = await context.newPage(); page.setDefaultTimeout(20_000);
        page.on("pageerror", error => errors.push(error.message));
        if (route) await route(page);
        return page;
      };
      const go = (page, item) => page.goto(urlOf(item), { waitUntil: "domcontentloaded", timeout: 120_000 });
      const entry = page => page.locator(".waiting-entry");
      const drawer = page => page.locator(".action-drawer");
      const count = async page => Number(await entry(page).locator(".waiting-count").innerText().catch(() => "0")) || 0;
      const openDrawer = async page => {
        await entry(page).click();
        await drawer(page).waitFor();
        // A card ignores the pointer for a moment after it appears.
        await page.waitForTimeout(800);
      };
      const rowOf = (page, key) => drawer(page).locator(`[data-drawer-card="${key}"]`);
      const rowFor = (page, id) => drawer(page).locator("[data-drawer-card]").filter({ has: page.locator(".action-drawer-where", { hasText: chat(id).title }) });

      // Each chat raises its card from a page that is then closed.
      // A permission card is denied by the host after three minutes, so those
      // are raised last.
      const scenes = CHATS.filter(item => item.scene)
        .sort((a, b) => (a.scene === "permission") - (b.scene === "permission"));
      for (const item of scenes) {
        const setup = await open({ height: 900 });
        await go(setup, item);
        const composer = setup.locator(".composer textarea").first();
        await composer.waitFor();
        await composer.fill(`scene:${item.scene}`);
        // On a phone the return key writes a new line.
        if (width < 700) await setup.locator(".composer button.send").click();
        else await composer.press("Enter");
        const card = { permission: ".permission-card", ask: ".qa-block", access: ".access-card", outage: ".is-outage", handover: "[data-pending-keys^='handover:']" }[item.scene];
        try { await setup.locator(card).first().waitFor(); }
        catch (error) {
          await setup.screenshot({ path: join(evidence, `missing-${item.id}-${width}.png`) });
          console.error("Stub log:", logged().filter(entry => entry.chat === `chat:${item.id}`));
          throw error;
        }
        await setup.context().close();
      }
      const total = CHATS.length;
      step(`${width}: cards raised`);

      // ── Both themes, before anything is answered ─────────────────────────
      for (const theme of ["dark", "light"]) {
        const shot = await open({ theme });
        await go(shot, OPEN_CHAT);
        await wait(`${theme}: entry counts every card`, async () => await count(shot) === total);
        await shot.screenshot({ path: join(evidence, `entry-${theme}-${width}.png`) });
        await openDrawer(shot);
        await shot.screenshot({ path: join(evidence, `drawer-${theme}-${width}.png`) });
        await shot.setViewportSize({ width, height: 3600 });
        await shot.waitForTimeout(300);
        await shot.screenshot({ path: join(evidence, `drawer-${theme}-${width}-whole.png`) });
        await shot.context().close();
      }

      // ── One tab answers, another watches ─────────────────────────────────
      step(`${width}: both themes drawn`);

      // ── A source that could not be read is said, never "nothing" ─────────
      let failing = true;
      const broken = await open({ route: page => page.routeWebSocket(/\/ws(\?|$)/, ws => {
        const host = ws.connectToServer();
        ws.onMessage(message => {
          const frame = JSON.parse(String(message));
          if (failing && frame.t === "invoke" && frame.cmd === "access_request_pending") ws.send(JSON.stringify({ t: "reply", id: frame.id, ok: false, error: "fixture failure" }));
          else host.send(message);
        });
      }) });
      await go(broken, OPEN_CHAT);
      await wait("the rest are counted", async () => await count(broken) === total - 1);
      await openDrawer(broken);
      await drawer(broken).getByText("Could not check every source.").waitFor({ timeout: 40_000 });
      assert.equal(await drawer(broken).getByText("Nothing is waiting on you.").count(), 0);
      await broken.screenshot({ path: join(evidence, `failed-source-${width}.png`) });
      failing = false;
      await drawer(broken).getByRole("button", { name: "Check again", exact: true }).click();
      await wait("the whole reading", async () => await count(broken) === total);
      await drawer(broken).getByText("Could not check every source.").waitFor({ state: "detached" });
      await broken.context().close();

      // ── The entry is on every page ───────────────────────────────────────
      const around = await open();
      await go(around, OPEN_CHAT);
      await wait("counted", async () => await count(around) === total);
      const reachable = async where => {
        await around.waitForTimeout(500);
        const on = await around.evaluate(() => {
          const button = document.querySelector(".waiting-entry");
          if (!button) return "missing";
          const box = button.getBoundingClientRect();
          const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
          return button.contains(hit) ? "reachable" : `covered by ${hit?.className}`;
        });
        await around.screenshot({ path: join(evidence, `page-${where.replaceAll(" ", "-").toLowerCase()}-${width}.png`) });
        assert.equal(on, "reachable", `the entry on ${where}`);
      };
      const showPlaces = async () => {
        const show = around.getByRole("button", { name: width < 700 ? "Show chats" : "Show sidebar" });
        if (await show.isVisible().catch(() => false)) await show.click();
      };
      for (const name of ["Search chats", "Projects", "Agents", "Disk", "Pull requests", "Settings"]) {
        await showPlaces();
        await around.locator("button.sidebar-place", { hasText: name }).click();
        await reachable(name);
      }
      await go(around, OPEN_CHAT);
      await around.reload({ waitUntil: "domcontentloaded" });
      await around.locator(".waiting-entry").waitFor();
      if (width < 700) { await showPlaces(); await reachable("the chat list"); }
      else { await around.getByRole("button", { name: "Hide sidebar" }).click(); await reachable("a hidden sidebar"); }
      await around.context().close();
      step(`${width}: pages walked`);
      // The socket of a tab, so a step can lose the host's change events or
      // hold the sends that answer a safety card until both tabs have pressed.
      const tapped = (wire) => page => page.routeWebSocket(/\/ws(\?|$)/, ws => {
        const host = ws.connectToServer();
        host.onMessage(message => {
          const frame = JSON.parse(String(message));
          if (wire.late && frame.t === "event" && frame.event === "chat-index-changed") return;
          ws.send(message);
        });
        ws.onMessage(message => {
          const frame = JSON.parse(String(message));
          if (frame.t === "invoke") wire.sent.push({ cmd: frame.cmd, args: frame.args });
          if (wire.together && frame.t === "invoke" && frame.args?.safetyBlock) wire.together(() => host.send(message));
          else host.send(message);
        });
      });
      const mine = { sent: [] }, theirWire = { sent: [] };
      const page = await open({ route: tapped(mine) });
      await go(page, OPEN_CHAT);
      await wait("entry counts every card", async () => await count(page) === total);
      const openUrl = page.url();
      const composer = page.locator(".composer textarea").first();
      await composer.fill("A draft the drawer must not touch");

      await openDrawer(page);
      assert.equal(await drawer(page).locator("[data-drawer-card]").count(), total, "one row per action");
      assert.equal(await drawer(page).locator(".action-drawer-total").innerText(), String(total));
      assert.equal(await drawer(page).locator(".action-drawer-missing").count(), 0, "every card has loaded");
      const order = await drawer(page).locator("[data-drawer-card]").evaluateAll(rows => rows.map(row => row.dataset.drawerCard));
      console.log(width, "order:", order.join(" "));
      const box = await drawer(page).boundingBox();
      if (width === 390) assert.equal(Math.round(box.width), 390, "full screen on a phone");
      else assert.ok(box.width >= 440 && box.width <= 480, `drawer is ${box.width} wide`);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, "no sideways scroll");
      assert.equal(await drawer(page).locator(".action-drawer-list").evaluate(list => list.scrollWidth <= list.clientWidth), true, "no sideways scroll in the list");
      assert.equal(await page.evaluate(() => !!document.activeElement?.closest("button, input, textarea")), false, "opening focuses no control");
      if (width === 390) {
        const small = await drawer(page).locator("button:visible").evaluateAll(all => all.filter(b => b.getBoundingClientRect().height < 43.5).map(b => `${b.className} ${b.getAttribute("aria-label") ?? b.textContent} ${b.getBoundingClientRect().height}`));
        assert.deepEqual(small, [], "44px touch targets");
      }

      // Focus is held, Escape closes, and the entry has the focus again.
      for (let i = 0; i < 40; i++) await page.keyboard.press("Tab");
      assert.equal(await page.evaluate(() => !!document.activeElement?.closest(".action-drawer")), true, "Tab stays in the drawer");
      await page.keyboard.press("Escape");
      await drawer(page).waitFor({ state: "detached" });
      assert.equal(await page.evaluate(() => document.activeElement?.classList.contains("waiting-entry")), true, "focus returns to the entry");
      assert.equal(page.url(), openUrl, "the page is where it was");

      const watcher = await open({ route: tapped(theirWire) });
      await go(watcher, OPEN_CHAT);
      await openDrawer(watcher);

      step(`${width}: double press`);
      // ── Double press: two permission cards, one answer ───────────────────
      const permissions = order.filter(key => key.startsWith("permission:"));
      assert.equal(permissions.length, 2);
      const first = rowOf(page, permissions[0]);
      // Where the first card's button will stand, learned from a first look.
      await openDrawer(page);
      const deny = await first.getByRole("button", { name: "Deny", exact: true }).boundingBox();
      await page.locator(".action-drawer-close").click();
      await drawer(page).waitFor({ state: "detached" });
      await page.waitForTimeout(800);
      // Pressed the moment the drawer is there: nothing was aimed at it.
      await page.evaluate(() => {
        window.__drawn = window.__pressed = null;
        const seen = new MutationObserver(() => { if (document.querySelector(".action-drawer")) { window.__drawn = performance.now(); seen.disconnect(); } });
        seen.observe(document.body, { childList: true });
        document.addEventListener("click", event => { if (event.target.closest(".action-drawer-list")) window.__pressed ??= performance.now(); }, { capture: true });
      });
      const bar = await entry(page).boundingBox();
      // Sent together, so a loaded machine cannot put a pause between them.
      await Promise.all([
        page.mouse.click(bar.x + bar.width / 2, bar.y + bar.height / 2),
        page.mouse.click(deny.x + deny.width / 2, deny.y + deny.height / 2),
      ]);
      const early = await page.evaluate(() => ({ after: window.__pressed - window.__drawn, hit: window.__pressed !== null }));
      console.log(width, "pressed", Math.round(early.after), "ms after opening");
      assert.ok(early.hit && early.after < 600, "the press landed inside the guarded moment");
      await page.waitForTimeout(900);
      assert.equal(await count(page), total, "a press as the drawer opens answers nothing");
      const at = await first.getByRole("button", { name: "Deny", exact: true }).boundingBox();
      const spot = [at.x + at.width / 2, at.y + at.height / 2];
      await page.mouse.click(...spot);
      await first.waitFor({ state: "detached" });
      await page.mouse.click(...spot);
      await page.mouse.click(...spot);
      await page.waitForTimeout(900);
      assert.equal(await count(page), total - 1, "the card that slid under the pointer was not answered");
      assert.equal(await rowOf(page, permissions[1]).count(), 1);
      const answeredPerms = () => [...hooks("perm-atlas", "/hook/permission"), ...hooks("perm-borealis", "/hook/permission")];
      await wait("one permission answered", () => answeredPerms().length >= 1);
      assert.equal(answeredPerms().length, 1, "one agent heard an answer");
      await rowOf(watcher, permissions[0]).waitFor({ state: "detached" });
      await wait("watcher count", async () => await count(watcher) === total - 1);

      // ── The second permission, by key ────────────────────────────────────
      const allow = rowOf(page, permissions[1]).getByRole("button", { name: "Allow once", exact: true });
      await allow.focus();
      await page.keyboard.press("Enter");
      await wait("second permission answered", () => answeredPerms().length === 2);
      await rowOf(page, permissions[1]).waitFor({ state: "detached" });
      assert.equal(answeredPerms().filter(entry => /allow/i.test(entry.reply)).length, 1, "one allowed");
      assert.equal(answeredPerms().filter(entry => /deny/i.test(entry.reply)).length, 1, "one denied");

      // ── A question with free text; the draft outlives closing ────────────
      // The cards have just moved up, and ignore the pointer for a moment.
      await page.waitForTimeout(800);
      const ask = rowFor(page, "ask-borealis");
      await ask.getByText("Hold until the audit").click();
      const free = ask.getByPlaceholder("Your answer").first();
      await free.fill("Say the audit moved it 审计后发布");
      await page.locator(".action-drawer-close").click();
      await drawer(page).waitFor({ state: "detached" });
      // × stands where the entry does: a repeat of that press is dropped.
      await page.waitForTimeout(800);
      await openDrawer(page);
      assert.equal(await ask.getByPlaceholder("Your answer").first().inputValue(), "Say the audit moved it 审计后发布", "typed words are kept");
      assert.equal(await ask.getByRole("radio", { name: /Hold until the audit/ }).isChecked(), true, "the pick is kept");

      // ── Answered in its own chat in another tab, while typing here ───────
      const elsewhere = await open();
      await go(elsewhere, chat("access-atlas"));
      const theirs = elsewhere.locator(".access-card");
      await theirs.waitFor();
      await ask.getByPlaceholder("Your answer").first().focus();
      await theirs.getByRole("button", { name: /^Raise to / }).click();
      await rowFor(page, "access-atlas").waitFor({ state: "detached" });
      assert.equal(await ask.getByPlaceholder("Your answer").first().inputValue(), "Say the audit moved it 审计后发布");
      assert.equal(await page.evaluate(() => document.activeElement?.closest("input, textarea")?.value ?? ""), "Say the audit moved it 审计后发布", "the focus stays in the box");
      // Raising ends the turn, so the agent's own hook never replies: the
      // chat's recorded level is what says it was raised.
      await wait("the access chat is raised", async () => (await invoke("chat_index_list")).find(row => row.id === "access-atlas")?.access === "full");
      await elsewhere.context().close();

      await page.waitForTimeout(800); // the card above just left
      await ask.locator(".qa-submit").click();
      await wait("the question's agent heard", () => hooks("ask-borealis", "/hook/ask").length === 1);
      const answers = hooks("ask-borealis", "/hook/ask")[0].reply;
      assert.match(answers, /Hold until the audit/);
      assert.match(answers, /审计后发布/);
      await ask.waitFor({ state: "detached" });

      // ── An outage retry pressed in two tabs at once: one turn ────────────
      const outage = rowFor(page, "outage-borealis");
      const before = turns("outage-borealis").length;
      const openBefore = turns(OPEN_CHAT.id).length;
      const retryIn = tab => rowFor(tab, "outage-borealis").getByRole("button", { name: "Retry once", exact: true });
      await retryIn(watcher).waitFor();
      await page.waitForTimeout(800); // the cards above have just left
      // Neither send reaches the host until both tabs have pressed.
      const held = [];
      mine.together = theirWire.together = send => {
        held.push(send);
        if (held.length === 2) for (const each of held) each();
      };
      await Promise.all([retryIn(page).click(), retryIn(watcher).click()]);
      await wait("both tabs sent their retry", () => held.length === 2);
      await wait("the retry reached its chat", () => turns("outage-borealis").length >= before + 1);
      await outage.waitFor({ state: "detached" });
      await rowFor(watcher, "outage-borealis").waitFor({ state: "detached" });
      await page.waitForTimeout(1500);
      mine.together = theirWire.together = undefined;
      const retried = turns("outage-borealis").slice(before);
      assert.equal(retried.length, 1, "one card, one provider turn");
      assert.match(retried[0].user, /Retry it once/);
      const retries = [...mine.sent, ...theirWire.sent].filter(frame => frame.args?.safetyBlock);
      assert.equal(new Set(retries.map(frame => frame.args.turnId)).size, 2, "two different turns were asked for");
      assert.equal(new Set(retries.map(frame => frame.args.safetyBlock)).size, 1, "both named one card");
      assert.equal(turns(OPEN_CHAT.id).length, openBefore, "nothing went to the open chat");

      // ── A gate answered through its own chat, never opened here, after its
      // level was lowered and this tab has not heard ────────────────────────
      const chatGate = rowOf(page, order.find(key => key === `gate:${askGate.id}`));
      assert.equal(turns("main-ask").length, 0, "that chat has never run");
      if (await chatGate.getByRole("button", { name: "Show details", exact: true }).count()) await chatGate.getByRole("button", { name: "Show details", exact: true }).click();
      await page.waitForTimeout(700);
      const askRow = async () => (await invoke("chat_index_list")).find(row => row.id === "main-ask");
      // Another tab, opened while the chat was at full, that hears no change.
      const oldWire = { sent: [], late: true };
      const old = await open({ route: tapped(oldWire) });
      await go(old, OPEN_CHAT);
      if (width < 700) await old.getByRole("button", { name: "Show chats" }).click();
      const oldRow = old.getByRole("button", { name: `Actions for ${chat("main-ask").title}`, exact: true });
      await oldRow.waitFor({ state: "attached" });
      const asItWas = await askRow();
      assert.equal(asItWas.access, "full");
      mine.late = true;
      // The person lowers it elsewhere.
      await invoke("chat_set_access", { key: "chat:main-ask", access: "read", seen: "full" });
      assert.equal((await askRow()).access, "read");
      // The old tab renames it, which saves the row as that tab holds it.
      await oldRow.scrollIntoViewIfNeeded();
      await old.waitForTimeout(700); // the row's menu closes on a scroll
      await oldRow.click();
      await old.getByRole("menuitem", { name: "Rename chat" }).click();
      const renamed = old.getByRole("textbox", { name: "Chat title" });
      await renamed.fill("Renamed from an old tab");
      await renamed.press("Enter");
      await wait("the rename is saved", async () => (await askRow()).title === "Renamed from an old tab");
      const stale = oldWire.sent.filter(frame => frame.cmd === "chat_index_save" && frame.args.meta.id === "main-ask");
      assert.ok(stale.length && stale.every(frame => frame.args.meta.access === "full"), "the old tab still held full");
      assert.equal((await askRow()).access, "read", "a rename does not raise the level back");
      // And a page older than this one, whose saves say nothing about it.
      await invoke("chat_index_save", { meta: asItWas });
      assert.equal((await askRow()).access, "read", "nor does an older page's save");
      await old.context().close();
      step(`${width}: an old tab saved`);
      await chatGate.locator("input").fill("Wait for the next window");
      await chatGate.getByRole("button", { name: "Send to main chat", exact: true }).click();
      await wait("the answer started its chat", () => turns("main-ask").length === 1);
      assert.match(turns("main-ask")[0].user, /Wait for the next window/);
      assert.equal(resolve(turns("main-ask")[0].cwd).endsWith("borealis"), true, "in its own folder");
      const launches = logged().filter(entry => entry.chat === "chat:main-ask" && entry.argv);
      assert.equal(launches.length, 1);
      assert.equal(launches[0].access, "read", "started at the host's level");
      assert.ok(!launches[0].argv.includes("--dangerously-skip-permissions"), "permissions are not bypassed");
      assert.ok(launches[0].argv.includes("fixture-main-ask"), "resumes the recorded session");
      assert.equal((await askRow()).access, "read", "the drawer did not write the old level back");
      const startArgs = mine.sent.filter(frame => frame.args?.key === "chat:main-ask" && /^chat_(send|start)/.test(frame.cmd));
      assert.deepEqual(startArgs.map(frame => frame.cmd), ["chat_start_recorded"]);
      assert.equal(startArgs[0].args.access, undefined, "the page names no level");
      assert.deepEqual(mine.sent.filter(frame => frame.cmd === "chat_index_save" && frame.args.meta.id === "main-ask"), [], "the page saves no row of it");
      mine.late = false;
      await writeFile(join(evidence, `host-decides-${width}.json`), JSON.stringify({ retries, retried, launch: launches[0], sent: startArgs }, null, 2));
      await chatGate.locator(".chat-run-decision-sent").waitFor();
      assert.equal(await chatGate.count(), 1, "it stays until the chat resolves it");
      await page.screenshot({ path: join(evidence, `gate-sent-${width}.png`) });
      assert.equal(turns(OPEN_CHAT.id).length, openBefore, "nothing went to the open chat");

      // ── A gate only the person may answer ────────────────────────────────
      const gate = rowOf(page, `gate:${ledger.gate.gate.id}`);
      if (await gate.getByRole("button", { name: "Show details", exact: true }).count()) await gate.getByRole("button", { name: "Show details", exact: true }).click();
      await page.waitForTimeout(700);
      await gate.locator("input").fill("Leave this task for review");
      await gate.getByRole("button", { name: "Answer", exact: true }).click();
      await wait("the person's answer resolves the gate", async () => (await invoke("orchestration_snapshot", { runId: ledger.gate.run.id })).gates.some(item => item.id === ledger.gate.gate.id && item.status === "resolved"));
      await gate.waitFor({ state: "detached" });

      // ── A failed task, retried ───────────────────────────────────────────
      const failure = rowOf(page, `failure:${ledger.failure.task.id}`);
      await page.waitForTimeout(800); // the card above just left
      await failure.getByRole("button", { name: "Start retry", exact: true }).click();
      await wait("the retry is reserved", async () => (await invoke("orchestration_snapshot", { runId: ledger.failure.run.id })).attempts.some(attempt => attempt.taskId === ledger.failure.task.id && attempt.number > 3));
      await failure.waitFor({ state: "detached" });

      // ── A handover ───────────────────────────────────────────────────────
      const handover = rowFor(page, "handover-cygnus").filter({ has: page.locator("[data-pending-keys^='handover:']") });
      await page.waitForTimeout(800); // the card above just left
      await handover.getByRole("button", { name: /^Hand over to / }).click();
      await handover.waitFor({ state: "detached" });
      const handovers = JSON.parse(await readFile(join(profile, "handovers.json"), "utf8")).handovers;
      assert.equal(Object.values(handovers)[0].status !== "pending", true, "the handover was decided");

      // Only the sent gate is left, here and in the other tab.
      await wait("only the sent gate waits", async () => await count(page) === 1);
      await wait("the other tab followed", async () => await count(watcher) === 1);
      // Settled elsewhere (not by either tab), and the last card leaves both tabs.
      await invoke("orchestration_gate_resolve", { gateId: askGate.id, actorChatKey: "chat:main-ask", resolution: "Next window" });
      for (const [name, tab] of [["this tab", page], ["the other tab", watcher]]) {
        await wait(`${name}: nothing waits`, async () => await count(tab) === 0);
        await drawer(tab).getByText("Nothing is waiting on you.").waitFor();
      }
      await page.screenshot({ path: join(evidence, `empty-${width}.png`) });

      // The open conversation, its draft and its address are as they were.
      await page.locator(".action-drawer-close").click();
      await drawer(page).waitFor({ state: "detached" });
      assert.equal(page.url(), openUrl);
      assert.equal(await composer.inputValue(), "A draft the drawer must not touch");

      assert.deepEqual(errors, []);
      results.push({ width, total, order });
      console.log("Verified", width);
    } catch (error) {
      await writeFile(join(evidence, `server-${width}.log`), serverLog);
      await writeFile(join(evidence, `stub-${width}.jsonl`), existsSync(stubLog) ? readFileSync(stubLog) : "");
      let index = 0;
      for (const context of contexts) for (const page of context.pages()) await page.screenshot({ path: join(evidence, `failed-${width}-${index++}.png`) }).catch(() => {});
      console.error("Evidence:", evidence, errors);
      throw error;
    } finally {
      for (const context of contexts) await context.close().catch(() => {});
      await vite?.close(); socket?.close(); server.kill("SIGTERM");
      if (server.exitCode === null) await new Promise(resolve => server.once("exit", resolve));
    }
  }
  await writeFile(join(evidence, "results.json"), JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ evidence }));
} finally { await browser.close(); }
