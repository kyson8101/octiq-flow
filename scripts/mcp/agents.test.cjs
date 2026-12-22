"use strict";
const { test } = require("node:test");
const assert = require("node:assert/strict");
const http = require("node:http");
const path = require("node:path");
const { spawn } = require("node:child_process");

function call(env, method, params, flags = []) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [path.join(__dirname, "octiq-ask.cjs"), ...flags], {
      env: { ...process.env, OCTIQ_SESSION_KEY: "", OCTIQ_CHAT_CAPABILITY: "", OCTIQ_ORCHESTRATION_ATTEMPT: "", ...env },
      stdio: ["pipe", "pipe", "pipe"],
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

const isRosterTool = tool => tool.name.startsWith("agent_") || tool.name.startsWith("team_");
const agentTools = result => result.tools.filter(isRosterTool).map(tool => tool.name);

test("agent tools are offered to both providers, list-only for a worker, none outside a chat", async () => {
  for (const flags of [[], ["--disable-ask-user"]]) {
    const listed = await call({ OCTIQ_CHAT_KEY: "chat:lead" }, "tools/list", {}, flags);
    assert.deepEqual(agentTools(listed), ["agent_list", "agent_register", "agent_update", "agent_update_many", "agent_delete", "agent_policy_update", "team_create", "team_update"]);
    for (const tool of listed.tools.filter(isRosterTool)) {
      assert.equal(tool.inputSchema.additionalProperties, false);
      // Identity and the card's deadline are never the agent's to say.
      for (const key of ["chatKey", "waitSeconds", "avatar", "id"]) assert.ok(!(key in tool.inputSchema.properties), `${tool.name}: ${key}`);
    }
    const register = listed.tools.find(tool => tool.name === "agent_register");
    assert.deepEqual(register.inputSchema.required, ["name", "provider", "model"]);
    assert.equal(register.annotations.readOnlyHint, false);
    assert.match(register.description, /approves or declines it on a card/);
    // The standing instructions are proposed like any other field.
    assert.equal(register.inputSchema.properties.persistentPrompt.maxLength, 8000);
    // Browser and computer use for a Codex agent's workers is a boolean the
    // person approves on the card.
    assert.equal(register.inputSchema.properties.desktopTools.type, "boolean");
    // So are the extra MCP servers its workers get: names, at most 12.
    const servers = register.inputSchema.properties.workerServers;
    assert.equal(servers.type, "array");
    assert.equal(servers.maxItems, 12);
    assert.equal(servers.items.maxLength, 64);
    assert.deepEqual(listed.tools.find(tool => tool.name === "agent_update").inputSchema.properties.workerServers, servers);
    const policy = listed.tools.find(tool => tool.name === "agent_policy_update");
    assert.deepEqual(policy.inputSchema.required, ["policy"]);
    assert.deepEqual(Object.keys(policy.inputSchema.properties), ["policy"]);
    assert.equal(policy.inputSchema.properties.policy.maxLength, 4000);
    assert.equal(policy.annotations.readOnlyHint, false);
    assert.match(policy.description, /approves or declines it on a card/);
    // A team tool names a team and its members, and nothing else of an agent.
    const create = listed.tools.find(tool => tool.name === "team_create");
    assert.deepEqual(create.inputSchema.required, ["name"]);
    assert.deepEqual(Object.keys(create.inputSchema.properties), ["name", "members"]);
    const update = listed.tools.find(tool => tool.name === "team_update");
    assert.deepEqual(update.inputSchema.required, ["team"]);
    assert.deepEqual(Object.keys(update.inputSchema.properties), ["team", "name", "addMembers", "removeMembers"]);
    for (const tool of [create, update]) {
      assert.equal(tool.annotations.readOnlyHint, false);
      assert.match(tool.description, /approves or declines it on a card/);
      assert.match(tool.description, /takes it off that team; the card says which/);
      // What being on a team grants, as the card's Membership row says it.
      assert.match(tool.description, /Teammates may ask each other questions \(orchestration_peer_ask\) and request bounded work from each other \(orchestration_peer_request\), and each request for work starts at once as asked/);
    }
    // The listing says what it now carries.
    assert.match(listed.tools.find(tool => tool.name === "agent_list").description, /teamId with team/);
  }
  const worker = await call({ OCTIQ_CHAT_KEY: "chat:orch-w", OCTIQ_ORCHESTRATION_ATTEMPT: "attempt_1" }, "tools/list", {});
  assert.deepEqual(agentTools(worker), ["agent_list"]);
  const standalone = await call({ OCTIQ_CHAT_KEY: "" }, "tools/list", {});
  assert.deepEqual(agentTools(standalone), []);
  assert.equal((await call({ OCTIQ_CHAT_KEY: "" }, "tools/call", { name: "agent_list", arguments: {} })).isError, true);
});

test("agent calls go to /hook/agents with only documented fields and the provider's wait", async t => {
  const requests = [];
  let status = 200, response = { result: { status: "saved", text: "The person approved it: Nova is registered." } };
  const server = http.createServer(async (req, res) => {
    let body = "";
    for await (const chunk of req) body += chunk;
    requests.push({ url: req.url, body: JSON.parse(body) });
    res.writeHead(status, { "Content-Type": "application/json" }); res.end(JSON.stringify(response));
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  const env = { OCTIQ_CHAT_KEY: "chat:lead", OCTIQ_HOOK_PORT: String(server.address().port) };

  const args = { name: "Nova", provider: "codex", model: "gpt-5.5", project: "Starfall", reportsTo: "Potato" };
  const claude = await call(env, "tools/call", { name: "agent_register", arguments: { ...args, chatKey: "chat:other", avatar: "data:x", waitSeconds: 1 } });
  assert.equal(claude.isError, undefined);
  assert.deepEqual(JSON.parse(claude.content[0].text), response.result);
  assert.deepEqual(requests.at(-1), { url: "/hook/agents", body: { chatKey: "chat:lead", action: "register", args: { ...args, waitSeconds: 180 } } });

  await call(env, "tools/call", { name: "agent_update", arguments: { agent: "Nova", role: "Leads." } }, ["--disable-ask-user"]);
  assert.deepEqual(requests.at(-1).body, { chatKey: "chat:lead", action: "update", args: { agent: "Nova", role: "Leads.", waitSeconds: 50 } });

  await call(env, "tools/call", { name: "agent_update", arguments: { agent: "Nova", persistentPrompt: "Run the build first." } });
  assert.deepEqual(requests.at(-1).body, { chatKey: "chat:lead", action: "update", args: { agent: "Nova", persistentPrompt: "Run the build first.", waitSeconds: 180 } });

  // A list goes to the same hook whole; only the documented fields of the call.
  const changes = [{ agent: "Nova", model: "gpt-5.5" }, { agent: "Ada", effort: "high" }];
  await call(env, "tools/call", { name: "agent_update_many", arguments: { changes, agent: "Nova" } });
  assert.deepEqual(requests.at(-1).body, { chatKey: "chat:lead", action: "update_many", args: { changes, waitSeconds: 180 } });

  await call(env, "tools/call", { name: "agent_policy_update", arguments: { policy: "Use worktrees.", agent: "Nova" } });
  assert.deepEqual(requests.at(-1).body, { chatKey: "chat:lead", action: "policy_update", args: { policy: "Use worktrees.", waitSeconds: 180 } });

  // A removal names only the agent; nothing else crosses the hook.
  await call(env, "tools/call", { name: "agent_delete", arguments: { agent: "Nova", role: "x" } });
  assert.deepEqual(requests.at(-1).body, { chatKey: "chat:lead", action: "delete", args: { agent: "Nova", waitSeconds: 180 } });

  // A team goes to the same hook under its own name, with only its fields.
  await call(env, "tools/call", { name: "team_create", arguments: { name: "Leads", members: ["Potato", "Nova"], project: "Starfall" } });
  assert.deepEqual(requests.at(-1), { url: "/hook/agents", body: { chatKey: "chat:lead", action: "team_create", args: { name: "Leads", members: ["Potato", "Nova"], waitSeconds: 180 } } });
  await call(env, "tools/call", { name: "team_update", arguments: { team: "Leads", name: "Heads", addMembers: ["Ada"], removeMembers: ["Nova"], reportsTo: "Potato" } }, ["--disable-ask-user"]);
  assert.deepEqual(requests.at(-1).body, { chatKey: "chat:lead", action: "team_update", args: { team: "Leads", name: "Heads", addMembers: ["Ada"], removeMembers: ["Nova"], waitSeconds: 50 } });
  // No other team_ name reaches the hook.
  const sent = requests.length;
  const unknown = await call(env, "tools/call", { name: "team_delete", arguments: { team: "Leads" } });
  assert.equal(unknown.isError, true);
  assert.equal(requests.length, sent);

  await call(env, "tools/call", { name: "agent_list", arguments: { project: "Starfall" } });
  assert.deepEqual(requests.at(-1).body, { chatKey: "chat:lead", action: "list", args: { project: "Starfall" } });

  status = 400; response = { error: "The person declined this change, so nothing was changed." };
  const declined = await call(env, "tools/call", { name: "agent_update", arguments: { agent: "Nova", role: "x" } });
  assert.equal(declined.isError, true);
  assert.match(declined.content[0].text, /declined/);
  // A host that named no kind is still OctiqFlow's failure, never nobody's.
  assert.deepEqual(declined._meta["octiq/outcome"], { origin: "octiqflow", reasonClass: "other", severity: "error" });

  // The card nobody answered: the host's own kind travels on the result's
  // _meta, which both providers hand through to the page untouched.
  const expired = { origin: "octiqflow", reasonClass: "approval-expired", severity: "warning" };
  response = { error: "The person did not answer within 180 seconds, so nothing was changed.", outcome: expired };
  const unanswered = await call(env, "tools/call", { name: "agent_update", arguments: { agent: "Nova", role: "x" } });
  assert.equal(unanswered.isError, true);
  assert.deepEqual(unanswered._meta, { "octiq/outcome": expired });
  // A success carries no outcome at all.
  status = 200; response = { result: { status: "saved" } };
  const saved = await call(env, "tools/call", { name: "agent_update", arguments: { agent: "Nova", role: "x" } });
  assert.equal(saved._meta, undefined);

  // A worker may read the roster but not propose a change; nothing is sent.
  const count = requests.length;
  const worker = await call({ ...env, OCTIQ_ORCHESTRATION_ATTEMPT: "attempt_1" }, "tools/call", { name: "agent_register", arguments: args });
  assert.equal(worker.isError, true);
  assert.equal(worker._meta["octiq/outcome"].reasonClass, "validation");
  const workerPolicy = await call({ ...env, OCTIQ_ORCHESTRATION_ATTEMPT: "attempt_1" }, "tools/call", { name: "agent_policy_update", arguments: { policy: "x" } });
  assert.equal(workerPolicy.isError, true);
  const workerTeam = await call({ ...env, OCTIQ_ORCHESTRATION_ATTEMPT: "attempt_1" }, "tools/call", { name: "team_create", arguments: { name: "Leads" } });
  assert.equal(workerTeam.isError, true);
  assert.equal(workerTeam._meta["octiq/outcome"].reasonClass, "validation");
  assert.equal(requests.length, count);
});
