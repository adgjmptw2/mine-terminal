// Offline stand-in for `claude -p --input-format stream-json --output-format stream-json …` in smoke tests: the same
// line shapes as the real one (see Aynx's recordings in ui/tests/fixtures/chat), no network, no tokens.
// A message containing "perm" asks permission for a command, "ask" asks a question, "long" streams until interrupted.
// With FAKE_CLAUDE_SESSIONS=<folder> it keeps a transcript as Claude Code does (<config>\\projects\\<folder key>\\<id>.jsonl),
// only when the config folder is inside that test folder.
import readline from "node:readline";
import fs from "node:fs";
import path from "node:path";

const SESSION = "11111111-2222-4333-8444-00000000a001";
{
  const root = process.env.FAKE_CLAUDE_SESSIONS;
  const conf = process.env.CLAUDE_CONFIG_DIR || path.join(process.env.USERPROFILE || "", ".claude");
  if (root && path.resolve(conf).toLowerCase().startsWith(path.resolve(root).toLowerCase() + path.sep)) {
    const dir = path.join(conf, "projects", process.cwd().replace(/[^a-zA-Z0-9]/g, "-"));
    fs.mkdirSync(dir, { recursive: true });
    fs.appendFileSync(path.join(dir, `${SESSION}.jsonl`), "{}\n");
  }
}
const out = (v) => process.stdout.write(JSON.stringify(v) + "\n");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const resumed = process.argv.includes("--resume") ? process.argv[process.argv.indexOf("--resume") + 1] : "";
let waiting = null;
let stopped = false;
let msg = 0;

function say(text) {
  const id = `msg_${++msg}`;
  out({ type: "stream_event", event: { type: "message_start", message: { id } } });
  for (const part of text.match(/.{1,12}/gs) || []) out({ type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: part } } });
  out({ type: "assistant", message: { id, content: [{ type: "text", text }] } });
}

function ask(request) {
  const id = `perm-${++msg}`;
  out({ type: "control_request", request_id: id, request });
  return new Promise((resolve) => (waiting = { id, resolve }));
}

async function turn(text) {
  stopped = false;
  out({ type: "system", subtype: "init", session_id: SESSION, cwd: process.cwd() });
  if (text.includes("perm")) {
    const r = await ask({ subtype: "can_use_tool", tool_name: "Bash", input: { command: "echo hi" } });
    if (r.behavior === "allow") {
      out({ type: "assistant", message: { id: `t${msg}`, content: [{ type: "tool_use", id: "tool1", name: "Bash", input: r.updatedInput }] } });
      out({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: "tool1", content: "hi" }] } });
      say("allowed: hi");
    } else say("denied");
  } else if (text.includes("ask")) {
    const input = { questions: [{ question: "Which colour?", header: "Colour", multiSelect: false, options: [{ label: "red" }, { label: "blue" }] }] };
    const r = await ask({ subtype: "can_use_tool", tool_name: "AskUserQuestion", input });
    say(`answer: ${r.updatedInput && r.updatedInput.answers ? r.updatedInput.answers["Which colour?"] : "none"}`);
  } else if (text.includes("long")) {
    for (let i = 0; i < 200 && !stopped; i++) {
      say(`line ${i}\n`);
      await sleep(50);
    }
    out({ type: "result", subtype: "success", is_error: false, terminal_reason: stopped ? "aborted_streaming" : "completed" });
    return;
  } else {
    say(`fake claude: **${text}**\n\n- cwd ${process.cwd()}\n- env ${process.env.CLAUDE_CONFIG_DIR || "-"}\n- resume ${resumed || "-"}\n\n\`\`\`\ncode <b>x</b>\n\`\`\``);
  }
  out({ type: "result", subtype: "success", is_error: false, terminal_reason: "completed", result: "" });
}

const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  let v;
  try {
    v = JSON.parse(line);
  } catch {
    return;
  }
  if (v.type === "control_request" && v.request && v.request.subtype === "initialize") {
    out({ type: "control_response", response: { subtype: "success", request_id: v.request_id, response: { models: [] } } });
  } else if (v.type === "control_request" && v.request && v.request.subtype === "interrupt") {
    stopped = true;
    out({ type: "control_response", response: { subtype: "success", request_id: v.request_id, response: {} } });
  } else if (v.type === "control_response" && waiting && v.response && v.response.request_id === waiting.id) {
    const w = waiting;
    waiting = null;
    w.resolve(v.response.response || {});
  } else if (v.type === "user") {
    const c = v.message && v.message.content;
    turn(typeof c === "string" ? c : "");
  }
});
