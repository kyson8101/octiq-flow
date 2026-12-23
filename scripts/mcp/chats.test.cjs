"use strict";
// chats_list and chats_send: who is offered them, and what crosses the hook.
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

const offered = async env => (await call(env, "tools/list", {})).tools.map(tool => tool.name).filter(name => name.startsWith("chats_"));

test("a chat's own agent is offered both tools, a worker and a stranger neither", async () => {
  assert.deepEqual(await offered({ OCTIQ_CHAT_KEY: "chat:head" }), ["chats_list", "chats_send"]);
  assert.deepEqual(await offered({ OCTIQ_CHAT_KEY: "chat:orch-w", OCTIQ_ORCHESTRATION_ATTEMPT: "attempt_1" }), []);
  assert.deepEqual(await offered({ OCTIQ_CHAT_KEY: "" }), []);
});

test("only the messages cross the hook, and a refusal comes back in the host's words", async t => {
  const requests = [];
  let status = 200, response = { result: { status: "sent" } };
  const server = http.createServer(async (req, res) => {
    let body = "";
    for await (const chunk of req) body += chunk;
    requests.push({ url: req.url, body: JSON.parse(body) });
    res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(response));
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => server.close());
  const env = { OCTIQ_CHAT_KEY: "chat:head", OCTIQ_HOOK_PORT: String(server.address().port) };
  const messages = [{ chat: "a", message: "wrap up" }];
  // `approved` and `chatKey` are not the agent's to say.
  const sent = await call(env, "tools/call", { name: "chats_send", arguments: { messages, approved: true, chatKey: "chat:other" } });
  assert.ok(!sent.isError);
  assert.equal(requests[0].url, "/hook/chats");
  assert.equal(requests[0].body.chatKey, "chat:head");
  assert.equal(requests[0].body.action, "send");
  assert.deepEqual(Object.keys(requests[0].body.args).sort(), ["messages", "waitSeconds"]);
  assert.deepEqual(requests[0].body.args.messages, messages);

  status = 400;
  response = { error: "The person declined, so nothing was sent." };
  const refused = await call(env, "tools/call", { name: "chats_send", arguments: { messages } });
  assert.equal(refused.isError, true);
  assert.equal(refused.content[0].text, "The person declined, so nothing was sent.");
});
