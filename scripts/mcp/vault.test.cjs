"use strict";
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const { spawn } = require("node:child_process");

function call(root, chatKey, method, params, flags = []) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [path.join(__dirname, "octiq-ask.cjs"), ...flags], {
      // Run from a worker's chat, this process carries that chat's attempt:
      // inherited, it would make the server under test a worker's.
      env: { ...process.env, OCTIQ_SESSION_KEY: "", OCTIQ_CHAT_CAPABILITY: "", OCTIQ_ORCHESTRATION_ATTEMPT: "", OCTIQ_ROOT: root, OCTIQ_CHAT_KEY: chatKey }, stdio: ["pipe", "pipe", "pipe"],
    });
    const timer = setTimeout(() => { child.kill(); reject(new Error("MCP timed out")); }, 5000);
    let out = "";
    child.on("error", reject);
    child.on("exit", () => { clearTimeout(timer); if (!out) reject(new Error("No MCP response")); });
    child.stdout.on("data", chunk => {
      out += chunk;
      if (out.includes("\n")) { clearTimeout(timer); resolve(JSON.parse(out.split("\n")[0]).result); child.stdin.end(); }
    });
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }) + "\n");
  });
}

test("both providers discover native vault tools without another MCP server", async () => {
  for (const flags of [[], ["--disable-ask-user"]]) {
    const result = await call("", "chat:current", "tools/list", {}, flags);
    const tools = result.tools.filter(tool => tool.name.startsWith("vault_"));
    assert.equal(tools.length, 13);
    assert.ok(tools.some(tool => tool.name === "vault_search"));
    assert.ok(tools.some(tool => tool.name === "vault_agent_memory_read"));
    assert.ok(tools.some(tool => tool.name === "vault_agent_memory_append"));
    assert.ok(tools.some(tool => tool.name === "vault_agent_memory_lessons"));
    assert.ok(tools.some(tool => tool.name === "vault_agent_memory_archive"));
    assert.ok(result.tools.some(tool => tool.name === "skill_propose"));
    assert.ok(tools.some(tool => tool.name === "vault_patch"));
    assert.ok(!tools.some(tool => /config|delete/.test(tool.name)));
    for (const tool of tools) {
      assert.equal(tool.inputSchema.additionalProperties, false);
      assert.ok(!("chatKey" in tool.inputSchema.properties));
      assert.ok(!("root" in tool.inputSchema.properties));
    }
  }
  const standalone = await call("", "", "tools/list", {});
  assert.ok(!standalone.tools.some(tool => tool.name.startsWith("vault_")));
  const rejected = await call("", "", "tools/call", { name: "vault_read", arguments: { path: "a.md" } });
  assert.equal(rejected.isError, true);
});

test("vault calls route to the native host with process identity and bounded schemas", async t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "octiq-vault-mcp-"));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const requests = [];
  let status = 200;
  let response = { result: { status: "saved", id: "receipt", revision: "new" } };
  const server = http.createServer(async (req, res) => {
    let body = "";
    for await (const chunk of req) body += chunk;
    requests.push({ url: req.url, body: JSON.parse(body) });
    res.writeHead(status, { "Content-Type": "application/json" });
    res.end(JSON.stringify(response));
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  // The person's token sits in web.json; the MCP must neither need nor send it.
  fs.writeFileSync(path.join(root, "web.json"), JSON.stringify({ port: server.address().port, token: "test-token" }));
  process.env.OCTIQ_HOOK_PORT = String(server.address().port);
  t.after(() => { delete process.env.OCTIQ_HOOK_PORT; });
  const write = args => call(root, "chat:current", "tools/call", { name: "vault_write", arguments: args });
  const args = { path: "project/progress.md", content: "共享 memory", mode: "append", expectedRevision: "old", requestId: "one" };
  const injected = await write({ ...args, chatKey: "chat:other", root: "/etc", writable: true, actor: "browser" });
  assert.equal(injected.isError, true);
  assert.match(injected.content[0].text, /Unknown field\(s\): chatKey, root, writable, actor\./);
  assert.equal(requests.length, 0);
  const saved = await write(args);
  assert.equal(saved.isError, undefined);
  assert.deepEqual(JSON.parse(saved.content[0].text), response.result);
  assert.deepEqual(requests[0], { url: "/hook/vault", body: { chatKey: "chat:current", action: "write", args } });
  response = { result: { status: "needs_review", id: "receipt" } };
  assert.equal((await write(args)).isError, true);
  status = 400; response = { error: "Revision conflict: read the current note before retrying." };
  const conflict = await write(args);
  assert.equal(conflict.isError, true);
  assert.match(conflict.content[0].text, /Revision conflict/);
  const count = requests.length;
  assert.equal((await call(root, "chat:current", "tools/call", { name: "vault_configure", arguments: { path: "/" } })).isError, true);
  assert.equal(requests.length, count);
});

test("an agent's memory append names only its words, and the host alone says whether it was saved", async t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "octiq-memory-mcp-"));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const requests = [];
  let status = 200;
  let response = { result: { agent: "Mango Juice", path: "agent-zone/agents/maya/memory.md", receipt: { id: "receipt", status: "saved" } } };
  const server = http.createServer(async (req, res) => {
    let body = "";
    for await (const chunk of req) body += chunk;
    requests.push({ url: req.url, body: JSON.parse(body) });
    res.writeHead(status, { "Content-Type": "application/json" });
    res.end(JSON.stringify(response));
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  process.env.OCTIQ_HOOK_PORT = String(server.address().port);
  t.after(() => { delete process.env.OCTIQ_HOOK_PORT; });

  const listed = await call(root, "chat:current", "tools/list", {});
  const tool = listed.tools.find(candidate => candidate.name === "vault_agent_memory_append");
  assert.deepEqual(Object.keys(tool.inputSchema.properties).sort(), ["date", "requestId", "text"]);
  assert.match(tool.description, /receipt status is saved/);
  assert.match(tool.description, /same requestId/);

  const append = args => call(root, "chat:current", "tools/call", { name: "vault_agent_memory_append", arguments: args });
  const args = { text: "Use the receipt.", date: "2026-09-28", requestId: "r1" };
  // Wrong field names fail locally, even when the provider ignores the schema.
  for (const [invalid, message] of [
    [{ content: args.text, date: args.date, requestId: args.requestId }, "Unknown field(s): content. Missing required field(s): text. vault_agent_memory_append takes: text, date, requestId."],
    [{ date: args.date, requestId: args.requestId }, "Missing required field(s): text. vault_agent_memory_append takes: text, date, requestId."],
    [{ text: args.text }, "Missing required field(s): requestId. vault_agent_memory_append takes: text, date, requestId."],
    [{ ...args, chatKey: "chat:other", agent: "Potato Juice", path: "../x.md" }, "Unknown field(s): chatKey, agent, path. vault_agent_memory_append takes: text, date, requestId."],
  ]) {
    const rejected = await append(invalid);
    assert.equal(rejected.isError, true);
    assert.equal(rejected._meta["octiq/outcome"].reasonClass, "validation");
    assert.equal(rejected.content[0].text, message);
    assert.equal(requests.length, 0, "invalid fields must not reach the hook");
  }
  const saved = await append(args);
  assert.equal(saved.isError, undefined);
  assert.deepEqual(requests[0], { url: "/hook/vault", body: { chatKey: "chat:current", action: "agent_memory_append", args } });
  // A refusal reaches the agent as an error, once: nothing retries it.
  status = 400; response = { error: "Vault writes are off. Enable them in Settings → Memory Vault." };
  const refused = await append(args);
  assert.equal(refused.isError, true);
  assert.match(refused.content[0].text, /writes are off/);
  assert.equal(requests.length, 2);

  // A proposed Lessons section carries this MCP's own card wait, never one
  // the model supplied.
  status = 200; response = { result: { status: "saved", text: "saved" } };
  const lessons = await call(root, "chat:current", "tools/call", {
    name: "vault_agent_memory_lessons", arguments: { lessons: "- Use worktrees." },
  });
  assert.equal(lessons.isError, undefined);
  assert.deepEqual(requests[2], {
    url: "/hook/vault",
    body: { chatKey: "chat:current", action: "agent_memory_lessons", args: { lessons: "- Use worktrees.", waitSeconds: 180 } },
  });
  // An archive for a report and a skill carry the same wait, and the skill
  // reaches the hook under its own name.
  await call(root, "chat:current", "tools/call", {
    name: "vault_agent_memory_archive", arguments: { agent: "Dev", before: "2026-11-01" },
  });
  assert.deepEqual(requests[3], {
    url: "/hook/vault",
    body: { chatKey: "chat:current", action: "agent_memory_archive", args: { agent: "Dev", before: "2026-11-01", waitSeconds: 180 } },
  });
  await call(root, "chat:current", "tools/call", {
    name: "skill_propose", arguments: { name: "weekly-digest", description: "d", body: "b" },
  });
  assert.deepEqual(requests[4], {
    url: "/hook/vault",
    body: { chatKey: "chat:current", action: "skill_propose", args: { name: "weekly-digest", description: "d", body: "b", waitSeconds: 180 } },
  });
  // A card left waiting for the person is not a failure, unlike any other
  // result that was not saved.
  response = { result: { status: "pending", proposal: "proposal-1", text: "Waiting for the person." } };
  const waiting = await call(root, "chat:current", "tools/call", {
    name: "vault_agent_memory_lessons", arguments: { lessons: "- Use worktrees." },
  });
  assert.equal(waiting.isError, undefined);
  assert.deepEqual(JSON.parse(waiting.content[0].text), response.result);
  assert.equal((await append(args)).isError, true);
});

test("an orchestration worker is not offered the Lessons rewrite", async () => {
  const run = (method, params) => new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [path.join(__dirname, "octiq-ask.cjs")], {
      env: { ...process.env, OCTIQ_SESSION_KEY: "", OCTIQ_CHAT_CAPABILITY: "", OCTIQ_ROOT: "", OCTIQ_CHAT_KEY: "chat:worker", OCTIQ_ORCHESTRATION_ATTEMPT: "attempt_1" },
      stdio: ["pipe", "pipe", "pipe"],
    });
    let out = "";
    child.on("error", reject);
    child.stdout.on("data", chunk => {
      out += chunk;
      if (out.includes("\n")) { resolve(JSON.parse(out.split("\n")[0]).result); child.stdin.end(); }
    });
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }) + "\n");
  });
  const listed = await run("tools/list", {});
  const vault = listed.tools.filter(tool => tool.name.startsWith("vault_")).map(tool => tool.name);
  assert.ok(vault.includes("vault_agent_memory_append"));
  assert.ok(!vault.includes("vault_agent_memory_lessons"));
  assert.ok(!vault.includes("vault_agent_memory_archive"));
  assert.ok(!listed.tools.some(tool => tool.name === "skill_propose"));
  const refused = await run("tools/call", { name: "vault_agent_memory_lessons", arguments: { lessons: "x" } });
  assert.equal(refused.isError, true);
  const noSkill = await run("tools/call", { name: "skill_propose", arguments: { name: "x", description: "d", body: "b" } });
  assert.equal(noSkill.isError, true);
});
