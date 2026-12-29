// Offline stand-in for OpenCode where mine-native's group chat asks it (`talk`): `auth list`, `models` and `run`.
// FAKE_OPENCODE_STATE names a file holding one word, how it behaves:
//   out      not signed in
//   old      signed in, an older OpenCode: refuses --standalone and --archived
//   garbage  signed in, answers with no lines in it
//   expired  signed in as far as `auth list` knows, refused when it is asked
//   down     ends badly whatever it is asked
//   tool     signed in, uses a tool, and works on for 3 s before it answers (then "survived" is in the log)
//   nolow    signed in, its models cannot be asked to think little ("#low"); answers otherwise
//   slow     signed in, answers after 1.5 s
//   ok       signed in, answers (anything else)
// FAKE_OPENCODE_LOG: every call is appended there as {args, input, locked} (locked: its folder's opencode.json gives
// the agent no tool).
import fs from "node:fs";

const args = process.argv.slice(2);
const mode = (() => {
  try {
    return fs.readFileSync(process.env.FAKE_OPENCODE_STATE, "utf8").trim();
  } catch {
    return "ok";
  }
})();
const locked = (() => {
  try {
    const c = JSON.parse(fs.readFileSync("opencode.json", "utf8"));
    const [p, ...more] = c.agents["mine-chat"].permissions;
    return !more.length && p.action === "*" && p.resource === "*" && p.effect === "deny" && c.agent["mine-chat"].permission["*"] === "deny";
  } catch {
    return false;
  }
})();
const input = args[0] === "run" ? fs.readFileSync(0, "utf8") : "";
fs.appendFileSync(process.env.FAKE_OPENCODE_LOG, JSON.stringify({ args, input, locked }) + "\n");
const say = (o) => console.log(JSON.stringify(o));
if (mode === "old" && args.some((a) => a === "--standalone" || a === "--archived")) {
  console.error("ERROR\n  Unrecognized flag: --standalone in command opencode");
  process.exit(1);
}
if (mode === "down") {
  console.error("something broke");
  process.exit(1);
}
if (args[0] === "auth") {
  console.log(mode === "out" ? "No authenticated integrations" : "OpenCode     Personal                    stored");
} else if (args[0] === "models") {
  console.log("anthropic/claude-opus-5-6\nopencode/deepseek-v4.1-flash-free\nopencode-go/deepseek-v4.1-flash");
} else if (args[0] === "run") {
  if (mode === "expired") {
    say({ type: "error", error: { name: "APIError", data: { message: "401 Unauthorized" } } });
    process.exit(1);
  }
  if (mode === "nolow" && args.some((a) => a.endsWith("#low"))) {
    say({ type: "error", error: { type: "provider.no-route", message: "Variant unavailable for opencode-go/deepseek-v4.1-flash: low" } });
    process.exit(1);
  }
  if (mode === "slow") await new Promise((r) => setTimeout(r, 1500));
  say({ type: "step_start", part: { type: "step-start" } });
  if (mode === "tool") {
    say({ type: "tool_use", part: { type: "tool", tool: "shell", state: { status: "completed" } } });
    await new Promise((r) => setTimeout(r, 3000));
    fs.appendFileSync(process.env.FAKE_OPENCODE_LOG, JSON.stringify({ survived: true, args: [] }) + "\n");
  }
  const n = fs.readFileSync(process.env.FAKE_OPENCODE_LOG, "utf8").split("\n").length;
  const lines = [
    { actor: "claude", say: `요청한 건 정리됐어 ${n}` },
    { actor: "chatgpt", say: `그럼 다음은 확인이네 ${n}` },
    { actor: "gemini", say: `어 잠깐, 벌써 끝났어? ${n}` },
  ];
  say({ type: "text", part: { type: "text", text: mode === "garbage" ? "미안해요, 못 하겠어요" : "```json\n" + JSON.stringify(lines) + "\n```" } });
  say({ type: "step_finish", part: { type: "step-finish", reason: "stop" } });
}
