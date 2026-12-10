import test from "node:test";
import assert from "node:assert/strict";
import { parseCombo, matches, compile } from "../keymap.js";

const ev = (code, mods = {}) => ({ code, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...mods });

test("parses common combos", () => {
  assert.deepEqual(parseCombo("Ctrl+Shift+T"), { ctrl: true, shift: true, alt: false, code: "KeyT" });
  assert.deepEqual(parseCombo("Alt+Shift+="), { ctrl: false, shift: true, alt: true, code: "Equal" });
  assert.deepEqual(parseCombo("Alt+Shift+-"), { ctrl: false, shift: true, alt: true, code: "Minus" });
  assert.deepEqual(parseCombo("Ctrl++"), { ctrl: true, shift: false, alt: false, code: "Equal" });
  assert.equal(parseCombo("Ctrl+Shift+/").code, "Slash");
  assert.equal(parseCombo("ctrl+alt+3").code, "Digit3");
  assert.equal(parseCombo("Shift+PageUp").code, "PageUp");
  assert.equal(parseCombo("Alt+Left").code, "ArrowLeft");
  assert.equal(parseCombo("F11").code, "F11");
});

test("rejects nonsense", () => {
  for (const s of ["", "Ctrl+", "Ctrl+Hyper+X", "Shift+Ctrl", "Ctrl+Shift+TT", 5, null]) {
    assert.equal(parseCombo(s), null, String(s));
  }
});

test("modifiers must match exactly", () => {
  const c = parseCombo("Ctrl+Shift+T");
  assert.ok(matches(c, ev("KeyT", { ctrlKey: true, shiftKey: true })));
  assert.ok(!matches(c, ev("KeyT", { ctrlKey: true })));
  assert.ok(!matches(c, ev("KeyT", { ctrlKey: true, shiftKey: true, altKey: true })));
});

test("compile finds actions, allows several keys and disabling, reports problems", () => {
  const km = compile({ "new-tab": "Ctrl+Shift+T", "next-tab": ["Ctrl+Tab", "Ctrl+PageDown"], find: "", bogus: "Ctrl+B", copy: "Ctrl+Hyper" });
  assert.equal(km.find(ev("KeyT", { ctrlKey: true, shiftKey: true })), "new-tab");
  assert.equal(km.find(ev("PageDown", { ctrlKey: true })), "next-tab");
  assert.equal(km.find(ev("KeyF", { ctrlKey: true, shiftKey: true })), null);
  assert.deepEqual(km.shown("next-tab"), ["Ctrl+Tab", "Ctrl+PageDown"]);
  assert.equal(km.problems.length, 2);
});
