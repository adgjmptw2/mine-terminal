// Offline stand-in for `codex app-server` (the side chat's part) in smoke tests: JSON-RPC lines as the real one writes
// them (see Aynx's recordings in ui/tests/fixtures/chat), no network, no tokens. "perm" asks to run a command, "ask"
// asks a question, a secret question is sent with "secret", "long" streams until interrupted.
import readline from "node:readline";

const out = (v) => process.stdout.write(JSON.stringify(v) + "\n");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const THREAD = "01a00000-0000-7000-8000-00000000c0de";
let n = 0;
let req = 100;
let waiting = null;
let stopped = false;
let turnId = null;

function say(text) {
  const item = `msg-${++n}`;
  out({ method: "item/started", params: { item: { type: "agentMessage", id: item } } });
  for (const part of text.match(/.{1,12}/gs) || []) out({ method: "item/agentMessage/delta", params: { itemId: item, delta: part } });
  out({ method: "item/completed", params: { item: { type: "agentMessage", id: item, text } } });
}

function serverRequest(method, params) {
  const id = ++req;
  out({ method, id, params });
  return new Promise((resolve) => (waiting = { id, resolve }));
}

async function turn(text, resumed) {
  stopped = false;
  turnId = `turn-${++n}`;
  out({ method: "turn/started", params: { threadId: THREAD, turn: { id: turnId, status: "inProgress" } } });
  if (text.includes("perm")) {
    out({ method: "item/started", params: { item: { type: "commandExecution", id: "cmd1", command: "echo hi" } } });
    const r = await serverRequest("item/commandExecution/requestApproval", { threadId: THREAD, turnId, itemId: "cmd1", command: "echo hi", reason: "needs a shell" });
    out({ method: "item/completed", params: { item: { type: "commandExecution", id: "cmd1", status: r.decision === "accept" ? "completed" : "declined", exitCode: r.decision === "accept" ? 0 : null } } });
    say(r.decision === "accept" ? "allowed: hi" : "denied");
  } else if (text.includes("secret")) {
    const r = await serverRequest("item/tool/requestUserInput", { questions: [{ id: "pw", question: "Password?", isSecret: true }] });
    say(r && r.code ? "secret refused" : "secret answered");
  } else if (text.includes("ask")) {
    const r = await serverRequest("item/tool/requestUserInput", { questions: [{ id: "colour", header: "Colour", question: "Which colour?", options: [{ label: "red" }, { label: "blue" }] }] });
    say(`answer: ${r.answers && r.answers.colour ? r.answers.colour.answers[0] : "none"}`);
  } else if (text.includes("long")) {
    for (let i = 0; i < 200 && !stopped; i++) {
      say(`line ${i}\n`);
      await sleep(50);
    }
    out({ method: "turn/completed", params: { threadId: THREAD, turn: { id: turnId, status: stopped ? "interrupted" : "completed" } } });
    return;
  } else say(`fake codex: ${text} (cwd ${process.cwd()}, env ${process.env.CODEX_HOME || "-"}, resumed ${resumed})`);
  out({ method: "turn/completed", params: { threadId: THREAD, turn: { id: turnId, status: "completed" } } });
}

let resumed = false;
const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  let v;
  try {
    v = JSON.parse(line);
  } catch {
    return;
  }
  if (waiting && v.id === waiting.id && !v.method) {
    const w = waiting;
    waiting = null;
    w.resolve(v.result || v.error || {});
    return;
  }
  switch (v.method) {
    case "initialize":
      out({ id: v.id, result: { userAgent: "fake" } });
      break;
    case "thread/start":
    case "thread/resume":
      resumed = v.method === "thread/resume" && v.params.threadId === THREAD;
      out({ id: v.id, result: { thread: { id: THREAD } } });
      break;
    case "turn/start":
      out({ id: v.id, result: { turn: { id: `turn-${n + 1}`, status: "inProgress" } } });
      turn(v.params.input.map((i) => i.text).join(" "), resumed);
      break;
    case "turn/interrupt":
      stopped = true;
      out({ id: v.id, result: {} });
      break;
  }
});
