import test from "node:test";
import assert from "node:assert/strict";
import { fuzzy, search, cho, commandList, eventToCombo, conflict } from "../commands.js";
import { parseCombo } from "../keymap.js";

test("initial consonants", () => {
  assert.equal(cho("분"), "ㅂ");
  assert.equal(cho("할"), "ㅎ");
  assert.equal(cho("A"), "A");
});

test("Korean initial consonants find commands", () => {
  const items = commandList();
  const top = search("ㅂㅎ", items).slice(0, 2).map((r) => r.id).sort();
  assert.deepEqual(top, ["split-down", "split-right"]);
  const r = fuzzy("ㅂㅎ", "오른쪽으로 분할");
  assert.deepEqual(r.hits, [6, 7]);
});

test("English words and substrings", () => {
  const items = commandList();
  assert.equal(search("split right", items)[0].id, "split-right");
  assert.equal(search("새 탭", items)[0].id, "new-tab");
  assert.equal(search("theme", items)[0].id, "theme");
  assert.equal(fuzzy("xyz", "새 탭"), null);
  assert.deepEqual(fuzzy("", "abc"), { score: 0, hits: [] });
});

test("a substring outranks a scattered match", () => {
  const s = search("탭", [{ label: "다음 탭" }, { label: "탭 닫기 아님" }]);
  assert.equal(s[0].label, "탭 닫기 아님");
});

test("key presses become shortcut strings the key map reads back", () => {
  const ev = (code, mods = {}) => ({ code, ctrlKey: false, shiftKey: false, altKey: false, ...mods });
  for (const [e, s] of [
    [ev("KeyK", { ctrlKey: true, shiftKey: true }), "Ctrl+Shift+K"],
    [ev("Equal", { altKey: true, shiftKey: true }), "Shift+Alt+="],
    [ev("ArrowLeft", { altKey: true }), "Alt+Left"],
    [ev("F5"), "F5"],
    [ev("Comma", { ctrlKey: true }), "Ctrl+,"],
  ]) {
    assert.equal(eventToCombo(e), s);
    assert.ok(parseCombo(s), s);
  }
  assert.equal(eventToCombo(ev("KeyA")), null, "a bare letter is typing, not a shortcut");
  assert.equal(eventToCombo(ev("ShiftLeft", { shiftKey: true })), null);
});

test("conflicts", () => {
  const keys = { "new-tab": "Ctrl+Shift+T", copy: ["Ctrl+Shift+C", "Ctrl+Insert"] };
  assert.equal(conflict(keys, "find", "ctrl+shift+t"), "new-tab");
  assert.equal(conflict(keys, "find", "Ctrl+Insert"), "copy");
  assert.equal(conflict(keys, "new-tab", "Ctrl+Shift+T"), null);
  assert.equal(conflict(keys, "find", "Ctrl+Shift+X"), null);
  // Same key written in another order or with an alias.
  assert.equal(conflict({ "split-right": "Alt+Shift+=" }, "find", "Shift+Alt+="), "split-right");
  assert.equal(conflict({ "split-right": "Alt+Shift+=" }, "find", "Shift+Alt++"), "split-right");
});
