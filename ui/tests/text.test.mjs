import test from "node:test";
import assert from "node:assert/strict";
import { sanitizePaste, runsOnPaste, quotePath } from "../text.js";

test("pasted text loses every escape, including nested and 8-bit ones", () => {
  assert.equal(sanitizePaste("\x1b[20\x1b[201~1~calc.exe\r"), "[20[201~1~calc.exe\r");
  assert.ok(!sanitizePaste("a\x9b201~b").includes("\x9b"));
  assert.equal(sanitizePaste("plain 한글"), "plain 한글");
});

test("any line break counts, trailing too", () => {
  assert.ok(runsOnPaste("ls\r"));
  assert.ok(runsOnPaste("a\nb"));
  assert.ok(!runsOnPaste("one line"));
});

test("paths are single-quoted for PowerShell with every apostrophe doubled", () => {
  assert.equal(quotePath("C:\\x\\a.txt"), "C:\\x\\a.txt");
  assert.equal(quotePath("C:\\My Files\\a.txt"), "'C:\\My Files\\a.txt'");
  assert.equal(quotePath("D:\\tmp\\a’ ; calc.exe #.txt"), "'D:\\tmp\\a’’ ; calc.exe #.txt'");
  assert.equal(quotePath("D:\\Don't.txt"), "'D:\\Don''t.txt'");
  assert.equal(quotePath("D:\\$env.txt"), "'D:\\$env.txt'");
});
