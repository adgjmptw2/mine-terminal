// Offline stand-in for claude / codex / agy / opencode in smoke tests: draws each tool's screens with the words they
// really use (measured with examples/probe.rs; OpenCode's from its TUI source), no network, no tokens. Commands, one per line:
//   work-finish   work for ~1.2 s, then the ready screen
//   work-wait     work, then ask for approval; the next line answers it, then work and ready
//   work-quiet    Claude Code 2.1.3xx at work: its input box shows, no "esc to interrupt", silent for 2.5 s (its note says busy)
//   title <text>  set the terminal's title (a session's long name)
//   exit [code]   quit with that code
//   /exit         quit (Claude Code's own command)
// With FAKE_CLAUDE_SESSIONS=<folder> (claude only) it keeps Claude Code's session note, <config folder>\sessions\<pid>.json
// (idle / busy), and a transcript under projects\, only when the config folder is inside that test folder; `--resume <id>`
// picks that session up again (shown as resumed=<id>).
import readline from "node:readline";
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";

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
const at = process.argv.indexOf("--resume");
const resumed = at > 0 ? process.argv[at + 1] : "";
const screen = (s) =>
  w(CLEAR + `[fake:${vendor} cwd=${process.cwd()} env=${env || "-"}${resumed ? ` resumed=${resumed}` : ""}${last ? ` last=${last}` : ""}]\r\n` + s);

// Claude Code's session note, only inside the test's own folder (never a real ~/.claude).
const root = process.env.FAKE_CLAUDE_SESSIONS;
const conf = env || path.join(process.env.USERPROFILE || "", ".claude");
const keepNote = vendor === "claude" && root && path.resolve(conf).toLowerCase().startsWith(path.resolve(root).toLowerCase() + path.sep);
const sessionId = resumed || crypto.randomUUID();
const note = path.join(conf, "sessions", `${process.pid}.json`);
const status = (s) => {
  if (!keepNote) return;
  fs.mkdirSync(path.dirname(note), { recursive: true });
  const body = { pid: process.pid, sessionId, cwd: process.cwd(), kind: "interactive", status: s, statusUpdatedAt: Date.now() };
  fs.writeFileSync(note, JSON.stringify(body));
};
if (keepNote) {
  const dir = path.join(conf, "projects", process.cwd().replace(/[^a-zA-Z0-9]/g, "-"));
  fs.mkdirSync(dir, { recursive: true });
  fs.appendFileSync(path.join(dir, `${sessionId}.jsonl`), JSON.stringify({ type: "user", resumed: !!resumed }) + "\n");
  status("idle");
  process.on("exit", () => {
    try {
      fs.unlinkSync(note);
    } catch {}
  });
}

screen(READY[vendor]);
let answer = null;
const onLine = async (line) => {
  const cmd = line.trim();
  if (answer) {
    const go = answer;
    answer = null;
    return go();
  }
  if (cmd === "work-finish") {
    status("busy");
    for (let i = 0; i < 3; i++) {
      screen(WORK[vendor]);
      await sleep(400);
    }
    status("idle");
    screen(READY[vendor]);
  } else if (cmd === "work-long") {
    status("busy");
    for (let i = 0; i < 10; i++) {
      screen(WORK[vendor]);
      await sleep(400);
    }
    status("idle");
    screen(READY[vendor]);
  } else if (cmd === "work-quiet") {
    status("busy");
    screen("⏺ Reading the parser…\r\n\r\n❯ \r\n");
    await sleep(2500);
    status("idle");
    screen(READY[vendor]);
  } else if (cmd === "/exit") {
    process.exit(0);
  } else if (cmd === "work-wait") {
    screen(WORK[vendor]);
    await sleep(400);
    screen(WAIT[vendor]);
    answer = async () => {
      screen(WORK[vendor]);
      await sleep(400);
      screen(READY[vendor]);
    };
  } else if (cmd.startsWith("title ")) {
    w(`\x1b]2;${cmd.slice(6)}\x07`);
  } else if (cmd.startsWith("exit")) {
    process.exit(Number(cmd.split(/\s+/)[1] || 0));
  } else {
    last = cmd;
    screen(READY[vendor]);
  }
};
if (keepNote && process.stdin.isTTY) {
  // Keys as Claude Code takes them (raw): Ctrl+C on an empty box asks to press it again, twice within a second
  // quits; Enter sends the line.
  process.stdin.setRawMode(true);
  let buf = "";
  let lastCtrlC = 0;
  process.stdin.on("data", (d) => {
    for (const ch of d.toString("utf8")) {
      if (ch === "\x03") {
        if (buf) {
          buf = "";
        } else if (Date.now() - lastCtrlC < 1000) {
          process.exit(0);
        } else {
          lastCtrlC = Date.now();
          w("\r\nPress Ctrl-C again to exit\r\n");
        }
      } else if (ch === "\r") {
        const line = buf;
        buf = "";
        onLine(line);
      } else if (ch === "\x7f" || ch === "\b") {
        buf = buf.slice(0, -1);
      } else if (ch >= " ") {
        buf += ch;
        w(ch);
      }
    }
  });
} else {
  readline.createInterface({ input: process.stdin }).on("line", onLine);
}
