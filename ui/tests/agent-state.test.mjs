import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { AgentState, classify, isReply, QUIET, formatElapsed, formatDuration, stateLabel, nextMinuteDelay } from "../agent-state.js";

function clock() {
  let t = 0;
  const now = () => t;
  now.go = (ms) => (t += ms);
  return now;
}

/** The text of a probe recording, roughly as the screen shows it (escape sequences removed). */
function screen(file) {
  const s = readFileSync(new URL(`../../data/probe/${file}`, import.meta.url)).toString("utf8");
  return s
    .replace(/\x1b\][^\x07\x1b]*(\x07|\x1b\\)/g, "")
    .replace(/\x1b\[[0-9;?<>=]*[ -\/]*[@-~]/g, "\n")
    .replace(/\x1b[()][0-9A-Za-z]|\x1b[=>78]/g, "")
    .split(/[\r\n]+/)
    .filter((l) => l.trim());
}

const has = (f) => {
  try {
    readFileSync(new URL(`../../data/probe/${f}`, import.meta.url));
    return true;
  } catch {
    return false;
  }
};

test("recorded screens (probe) classify as measured", { skip: !has("claude.bin") && "no probe recordings" }, () => {
  // Claude's trust question, Codex's trust question then its ready screen, agy's first-run choice.
  assert.equal(classify("claude", screen("claude-fresh.bin").slice(0, -2)), "waiting");
  const codex = screen("codex.bin");
  assert.equal(classify("codex", codex), "ready", "the Braille logo is not a spinner");
  assert.equal(classify("agy", screen("agy.bin").slice(0, -1)), "waiting");
});

test("words from each tool", () => {
  assert.equal(classify("claude", ["✻ Thinking… (12s · esc to interrupt)"]), "working");
  assert.equal(classify("claude", ["Do you want to proceed?", "❯ 1. Yes", "  2. No"]), "waiting");
  assert.equal(classify("claude", ["╭──╮", "│ >  │", "╰──╯", "  ? for shortcuts"]), "ready");
  assert.equal(classify("codex", ["• Working (3s • esc to interrupt)"]), "working");
  assert.equal(classify("codex", ["› Ask Codex to do anything", "", "  ? for shortcuts"]), "ready");
  assert.equal(classify("agy", ["⣷  Working..."]), "working");
  assert.equal(classify("agy", ["press ctrl+c again to exit"]), null);
  assert.equal(classify("shell", ["PS> "]), null);
});

test("terminal replies are not typing", () => {
  for (const d of ["\x1b[I", "\x1b[O", "\x1b[<0;10;5M", "\x1b[?1;2c", "\x1b[12;40R", "\x1b]11;rgb:0000/0000/0000\x07"]) assert.ok(isReply(d), JSON.stringify(d));
  for (const d of ["a", "\r", "\x1b[A", "\x1b[200~x\x1b[201~"]) assert.ok(!isReply(d), JSON.stringify(d));
});

test("a fresh agent settles to idle without ever 'finishing'", () => {
  const now = clock();
  const a = new AgentState("codex", now);
  a.output();
  now.go(QUIET[0]);
  a.scan(["› 1. Trust and continue", "enter continue · esc back"], false);
  assert.equal(a.shown, "waiting");
  a.input("\r");
  a.output();
  now.go(QUIET[0]);
  a.scan(["› Ask Codex to do anything", "? for shortcuts"], false);
  assert.equal(a.shown, "idle", "accepting the trust question is not work");
});

test("work while away ends as finished; while watching, as idle", () => {
  for (const [attended, end] of [[false, "finished"], [true, "idle"]]) {
    const now = clock();
    const a = new AgentState("claude", now);
    a.scan(["? for shortcuts"], attended);
    for (const ch of "fix it") a.input(ch);
    assert.equal(a.input("\r"), true);
    assert.equal(a.shown, "running");
    a.output();
    now.go(QUIET[0]);
    a.scan(["✻ Working (2s · esc to interrupt)"], attended);
    assert.equal(a.shown, "running");
    assert.equal(a.deadline, null, "no timer while the tool says it works");
    a.output();
    now.go(QUIET[0]);
    a.scan(["? for shortcuts"], attended);
    assert.equal(a.shown, end);
    if (end === "finished") {
      assert.equal(a.seen(), true);
      assert.equal(a.shown, "idle");
    }
  }
});

test("a question, answered, then done", () => {
  const now = clock();
  const a = new AgentState("claude", now);
  a.input("x");
  a.input("\r");
  a.output();
  now.go(QUIET[0]);
  a.scan(["Do you want to proceed?", "❯ 1. Yes", "Enter to confirm · Esc to cancel"], false);
  assert.equal(a.shown, "waiting");
  a.input("1");
  assert.equal(a.shown, "running");
  a.output();
  now.go(QUIET[0]);
  a.scan(["? for shortcuts"], false);
  assert.equal(a.shown, "finished");
});

test("cancelled work is not 'finished'", () => {
  const now = clock();
  const a = new AgentState("codex", now);
  a.input("y");
  a.input("\r");
  a.input("\x1b");
  a.output();
  now.go(QUIET[0]);
  a.scan(["› Ask Codex to do anything"], false);
  assert.equal(a.shown, "idle");
});

test("no words at all: unsure checks, then 8 s of real silence ends it", () => {
  const now = clock();
  const a = new AgentState("agy", now);
  a.input("go");
  a.input("\r");
  a.output();
  now.go(QUIET[0]);
  a.scan(["some text"], false);
  assert.equal(a.shown, "running");
  assert.equal(a.deadline, now() + (QUIET[1] - QUIET[0]));
  now.go(QUIET[1] - QUIET[0]);
  a.scan(["some text"], false);
  assert.equal(a.shown, "running");
  now.go(QUIET[2] - QUIET[1]);
  a.scan(["some text"], false);
  assert.equal(a.shown, "finished");
  assert.equal(a.deadline, null, "nothing left to check");
});

test("a tool that keeps repainting cannot hide a question or keep 'running' forever", () => {
  const now = clock();
  const a = new AgentState("codex", now);
  a.input("x");
  a.input("\r");
  a.output();
  const due = a.deadline;
  for (let i = 0; i < 10; i++) {
    now.go(100);
    a.output();
  }
  assert.equal(a.deadline, due, "repaints do not push the check");
  now.go(due - now());
  a.scan(["Would you like to run the following command?", "› 1. Yes, proceed", "enter continue · esc back"], false);
  assert.equal(a.shown, "waiting");
  // Streaming text with no words: still running while output keeps coming.
  const b = new AgentState("agy", now);
  b.input("x");
  b.input("\r");
  for (let t = 0; t < 12000; t += 500) {
    b.output();
    now.go(500);
    if (b.deadline != null && b.deadline <= now()) b.scan(["streaming…"], false);
  }
  assert.equal(b.shown, "running", "no fallback while output continues");
});

test("titles, bells, resizes, exit", () => {
  const now = clock();
  const a = new AgentState("claude", now);
  assert.equal(a.title("⠋ Working"), true);
  assert.equal(a.shown, "running");
  a.bell();
  assert.equal(a.deadline, now() + 200);
  a.resized();
  a.deadline = null;
  a.output();
  assert.notEqual(a.deadline, null, "output after a resize is still checked (it may be the end)");
  assert.equal(a.exited(), true);
  assert.equal(a.shown, "ended");
  assert.equal(a.input("\r"), false);
});

test("text sent in one chunk with Enter counts as typing then Enter", () => {
  const now = clock();
  const a = new AgentState("claude", now);
  assert.equal(a.input("fix the tests\r"), true);
  assert.equal(a.shown, "running");
  const b = new AgentState("claude", now);
  b.state = "waiting";
  b.input("1\r");
  assert.notEqual(b.shown, "waiting");
});

test("minutes: none under one, then 분, then 시간", () => {
  assert.equal(formatElapsed(0), "");
  assert.equal(formatElapsed(59_999), "");
  assert.equal(formatElapsed(60_000), "1분");
  assert.equal(formatElapsed(59 * 60_000 + 59_000), "59분");
  assert.equal(formatElapsed(60 * 60_000), "1시간");
  assert.equal(formatElapsed(65 * 60_000), "1시간 5분");
  assert.equal(formatDuration(null), "");
  assert.equal(formatDuration(200), "1초 걸림");
  assert.equal(formatDuration(24_000), "24초 걸림");
  assert.equal(formatDuration(3 * 60_000 + 10_000), "3분 걸림");
});

test("running counts from the request, across a question; waiting from the question; finished keeps the length", () => {
  const now = clock();
  const a = new AgentState("claude", now);
  a.scan(["? for shortcuts"], false);
  assert.equal(stateLabel(a, now()), "");
  for (const ch of "go") a.input(ch);
  a.input("\r");
  assert.equal(stateLabel(a, now()), "작업 중");
  now.go(3 * 60_000);
  a.output();
  now.go(QUIET[0]);
  // Still working: the start does not move.
  a.scan(["✻ Working (3m · esc to interrupt)"], false);
  assert.equal(stateLabel(a, now()), "작업 중 3분");
  // A question: its own minutes.
  a.output();
  now.go(QUIET[0]);
  a.scan(["Do you want to proceed?", "❯ 1. Yes"], false);
  assert.equal(a.shown, "waiting");
  now.go(2 * 60_000);
  assert.equal(stateLabel(a, now()), "확인 대기 2분");
  // Answered: running counts from the request again (3 + 2 + a bit).
  a.input("\r");
  assert.equal(a.shown, "running");
  assert.equal(stateLabel(a, now()), "작업 중 5분");
  a.output();
  now.go(QUIET[0]);
  a.scan(["? for shortcuts"], false);
  assert.equal(a.shown, "finished");
  assert.equal(stateLabel(a, now()), "끝남");
  assert.equal(formatDuration(a.lastDuration), "5분 걸림");
  // The next request starts from zero.
  a.seen();
  a.input("x");
  a.input("\r");
  assert.equal(stateLabel(a, now()), "작업 중");
  assert.equal(a.lastDuration, null);
});

test("a cancelled request has no length; the trust question is not work", () => {
  const now = clock();
  const a = new AgentState("claude", now);
  a.output();
  now.go(QUIET[0]);
  a.scan(["Yes, I trust this folder", "Enter to confirm · Esc to cancel"], false);
  a.input("\r");
  a.output();
  now.go(QUIET[0]);
  a.scan(["? for shortcuts"], false);
  assert.equal(a.shown, "idle");
  assert.equal(a.workStarted, null);
  a.input("x");
  a.input("\r");
  now.go(90_000);
  a.input("\x1b");
  a.output();
  now.go(QUIET[0]);
  a.scan(["? for shortcuts"], false);
  assert.equal(a.shown, "idle");
  assert.equal(a.lastDuration, null);
});

test("one timer for the soonest minute change among agents", () => {
  const at = (state, from) => ({ elapsedFrom: from, shown: state });
  assert.equal(nextMinuteDelay([], 0), null);
  assert.equal(nextMinuteDelay([at("idle", null)], 0), null);
  assert.equal(nextMinuteDelay([at("running", 0)], 10_000), 50_050);
  // Started 30 s apart: the younger one's first minute comes first.
  assert.equal(nextMinuteDelay([at("running", 0), at("waiting", 30_000)], 60_000), 30_050);
});
