// Offline stand-in for claude / codex / agy / opencode in smoke tests: draws each tool's screens with the words they
// really use (measured with examples/probe.rs; OpenCode's from its TUI source), no network, no tokens. Commands, one per line:
//   work-finish   work for ~1.2 s, then the ready screen
//   work-wait     work, then ask for approval; the next line answers it, then work and ready
//   exit [code]   quit with that code
import readline from "node:readline";

const vendor = process.argv[2] || "claude";
const w = (s) => process.stdout.write(s);
const CLEAR = "\x1b[2J\x1b[H";
const READY = {
  claude: "╭──────────────────────╮\r\n│ >                    │\r\n╰──────────────────────╯\r\n  ? for shortcuts\r\n",
  codex: ">_ OpenAI Codex (fake)\r\n\r\n› Ask Codex to do anything\r\n\r\n  ? for shortcuts\r\n",
  agy: "agy (fake)\r\n\r\n> \r\n",
  opencode: "opencode (fake)\r\n\r\n  Ask anything...\r\n\r\n  tab agents  ctrl+p commands\r\n",
};
const WORK = {
  claude: "✻ Working… (1s · esc to interrupt)\r\n",
  codex: "• Working (1s • esc to interrupt)\r\n",
  agy: "⣷  Working...\r\n",
  opencode: "  ⠋ Build  esc interrupt\r\n",
};
const WAIT = {
  claude: "Do you want to proceed?\r\n❯ 1. Yes\r\n  2. No\r\nEnter to confirm · Esc to cancel\r\n",
  codex: "Would you like to run the following command?\r\n› 1. Yes, proceed\r\n  2. No\r\nenter continue · esc back\r\n",
  agy: "Allow once?\r\n> Allow once\r\n↑/↓ Navigate · enter Confirm\r\n",
  opencode: "△ Permission required\r\n  Shell command\r\n  Allow once   Always allow   Reject\r\n",
};
const env = vendor === "claude" ? process.env.CLAUDE_CONFIG_DIR : vendor === "codex" ? process.env.CODEX_HOME : "";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// The last line that was not a command shows in the header (tests check what reached the tool).
let last = "";
const screen = (s) => w(CLEAR + `[fake:${vendor} cwd=${process.cwd()} env=${env || "-"}${last ? ` last=${last}` : ""}]\r\n` + s);

screen(READY[vendor]);
let answer = null;
const rl = readline.createInterface({ input: process.stdin });
rl.on("line", async (line) => {
  const cmd = line.trim();
  if (answer) {
    const go = answer;
    answer = null;
    return go();
  }
  if (cmd === "work-finish") {
    for (let i = 0; i < 3; i++) {
      screen(WORK[vendor]);
      await sleep(400);
    }
    screen(READY[vendor]);
  } else if (cmd === "work-wait") {
    screen(WORK[vendor]);
    await sleep(400);
    screen(WAIT[vendor]);
    answer = async () => {
      screen(WORK[vendor]);
      await sleep(400);
      screen(READY[vendor]);
    };
  } else if (cmd.startsWith("exit")) {
    process.exit(Number(cmd.split(/\s+/)[1] || 0));
  } else {
    last = cmd;
    screen(READY[vendor]);
  }
});
