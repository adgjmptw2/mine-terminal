import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ClaudeChat } from "../chat-claude.js";
import { CodexChat } from "../chat-codex.js";
import { parse, inline } from "../chat-md.js";

// Recordings from Aynx (src-tauri/src/side_chat/fixtures, MIT): what the real tools wrote.
const lines = (f) => readFileSync(new URL(`./fixtures/chat/${f}`, import.meta.url), "utf8").split(/\r?\n/).filter(Boolean);

function replay(chat, files) {
  const evs = [];
  const out = [];
  for (const f of files) {
    for (const l of lines(f)) {
      const r = chat.line(l);
      for (const e of r.events) {
        const last = evs[evs.length - 1];
        if (e.type === "delta" && last && last.type === "delta") last.text += e.text;
        else evs.push({ ...e });
      }
      out.push(...r.out);
    }
  }
  return { evs, out };
}

test("Claude: ready, streamed answers, a tool, a permission card, stop", () => {
  const c = new ClaudeChat();
  const first = c.start();
  assert.match(first[0], /"subtype":"initialize"/);
  c.initId = "r1"; // the recording's id for its initialize
  const { evs } = replay(c, ["claude-2.1.309.jsonl"]);
  const types = evs.map((e) => e.type);
  assert.equal(types[0], "ready");
  assert.equal(evs.filter((e) => e.type === "turn").length, 4);
  assert.deepEqual(evs.filter((e) => e.type === "end").map((e) => e.status), ["done", "done", "done", "stopped"]);
  const ask = evs.find((e) => e.type === "ask");
  assert.equal(ask.kind, "permission");
  assert.equal(ask.detail, "https://example.com");
  assert.ok(evs.some((e) => e.type === "delta" && e.text.includes("PELICAN-42")));
  assert.ok(evs.some((e) => e.type === "tool" && e.name === "Read"));
});

test("Claude: answers go back on stdin in its own shapes", () => {
  const c = new ClaudeChat();
  c.start();
  const ask = c.line(JSON.stringify({ type: "control_request", request_id: "q1", request: { subtype: "can_use_tool", tool_name: "Bash", input: { command: "ls" } } }));
  assert.equal(ask.events[0].detail, "ls");
  const allow = JSON.parse(c.decide("q1", true)[0]);
  assert.deepEqual(allow, { type: "control_response", response: { subtype: "success", request_id: "q1", response: { behavior: "allow", updatedInput: { command: "ls" } } } });
  assert.deepEqual(c.decide("q1", true), [], "answered once");
  const input = { questions: [{ question: "Which?", header: "Pick", options: [{ label: "A" }, { label: "B" }] }] };
  const q = c.line(JSON.stringify({ type: "control_request", request_id: "q2", request: { subtype: "can_use_tool", tool_name: "AskUserQuestion", input } }));
  assert.equal(q.events[0].kind, "question");
  assert.deepEqual(q.events[0].questions[0].options.map((o) => o.label), ["A", "B"]);
  const ans = JSON.parse(c.answer("q2", { "Which?": "B" })[0]);
  assert.deepEqual(ans.response.response, { behavior: "allow", updatedInput: { ...input, answers: { "Which?": "B" } } });
  const deny = c.line(JSON.stringify({ type: "control_request", request_id: "q3", request: { subtype: "can_use_tool", tool_name: "Write", input: { file_path: "a.txt" } } }));
  assert.equal(deny.events[0].detail, "a.txt");
  assert.equal(JSON.parse(c.decide("q3", false)[0]).response.response.behavior, "deny");
  // Something it cannot answer is refused at once.
  const other = c.line(JSON.stringify({ type: "control_request", request_id: "x", request: { subtype: "elicitation" } }));
  assert.equal(JSON.parse(other.out[0]).response.subtype, "error");
  assert.match(c.user("hi")[0], /"content":"hi"/);
});

test("Codex: handshake to a read-only thread, turns, approvals, stop", () => {
  const c = new CodexChat("C:\\fake\\chat");
  assert.match(c.start()[0], /"method":"initialize"/);
  c.id = 2; // the recording asked for the model list as request 2
  const { evs, out } = replay(c, ["codex-0.163.0-handshake.jsonl"]);
  assert.equal(JSON.parse(out[0]).method, "initialized");
  const thread = JSON.parse(out[1]);
  assert.equal(thread.method, "thread/start");
  assert.deepEqual(thread.params, { cwd: "C:\\fake\\chat", approvalPolicy: "on-request", sandbox: "read-only" });
  assert.deepEqual(evs.map((e) => e.type), ["ready"]);
  const t = JSON.parse(c.user("hello")[0]);
  assert.equal(t.method, "turn/start");
  assert.deepEqual(t.params.input, [{ type: "text", text: "hello", text_elements: [] }]);
  for (let i = 4; i < 30; i++) c.calls.set(i, "turn");
  const r = replay(c, ["codex-0.163.0-turns.jsonl"]);
  assert.deepEqual(r.evs.filter((e) => e.type === "end").map((e) => e.status), ["done", "done", "done", "done", "stopped"]);
  const asks = r.evs.filter((e) => e.type === "ask");
  assert.deepEqual(asks.map((a) => a.title), ["명령 실행", "파일 바꾸기"]);
  assert.match(asks[1].detail, /a\.txt$/);
  assert.ok(r.evs.some((e) => e.type === "delta" && e.text.includes("OTTER-19")));
});

test("Codex: decisions and answers, secret questions refused unseen", () => {
  const c = new CodexChat("D:\\x");
  c.thread = "th";
  const a = c.line(JSON.stringify({ id: 7, method: "item/commandExecution/requestApproval", params: { command: ["git", "status"], reason: "why" } }));
  assert.equal(a.events[0].detail, "git status");
  assert.deepEqual(JSON.parse(c.decide(a.events[0].id, false)[0]), { id: 7, result: { decision: "decline" } });
  const q = c.line(JSON.stringify({ id: 8, method: "item/tool/requestUserInput", params: { questions: [{ id: "k", header: "H", question: "Q?", options: [{ label: "yes" }] }] } }));
  assert.equal(q.events[0].kind, "question");
  assert.deepEqual(JSON.parse(c.answer(q.events[0].id, { k: "yes" })[0]), { id: 8, result: { answers: { k: { answers: ["yes"] } } } });
  const s = c.line(JSON.stringify({ id: 9, method: "item/tool/requestUserInput", params: { questions: [{ id: "p", question: "Password?", isSecret: true }] } }));
  assert.equal(s.events.some((e) => e.type === "ask"), false);
  assert.equal(JSON.parse(s.out[0]).error.code, -32601);
  assert.ok(!JSON.stringify(s.events).includes("Password"), "the secret question is not shown");
  c.turn = "tu";
  assert.deepEqual(JSON.parse(c.stop()[0]).params, { threadId: "th", turnId: "tu" });
});

test("markdown: blocks and inline, nothing read as HTML", () => {
  const b = parse("# Title\n\nSome **bold** and `code` <b>x</b>\n\n- one\n- two\n\n1. a\n2. b\n\n```js\nlet x = '<img src=x>';\n```\nafter");
  assert.deepEqual(b.map((x) => x.t), ["h", "p", "ul", "ol", "code", "p"]);
  assert.equal(b[4].lang, "js");
  assert.equal(b[4].s, "let x = '<img src=x>';");
  assert.deepEqual(b[1].inl.map((x) => x.t), ["text", "b", "text", "code", "text"]);
  assert.equal(b[1].inl[4].s, " <b>x</b>", "tags stay text");
  assert.deepEqual(inline("see [docs](https://a.b/c) or https://x.y/z."), [
    { t: "text", s: "see " },
    { t: "a", s: "docs", href: "https://a.b/c" },
    { t: "text", s: " or " },
    { t: "a", s: "https://x.y/z", href: "https://x.y/z" },
    { t: "text", s: "." },
  ]);
  assert.deepEqual(inline("[x](javascript:alert(1))").map((x) => x.t), ["text"], "only http(s) links");
  assert.deepEqual(parse("```\nstill streaming").map((x) => x.t), ["code"]);
});
