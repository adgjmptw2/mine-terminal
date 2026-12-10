// node --test ui/tests
import test from "node:test";
import assert from "node:assert/strict";
import { leaf, split, remove, paneIds, rects, resize, neighbor, dividers, setRatio, MIN_RATIO } from "../layout.js";

test("split and remove keep the other panes", () => {
  let t = leaf(1);
  t = split(t, 1, "row", 2);
  t = split(t, 2, "col", 3);
  assert.deepEqual(paneIds(t), [1, 2, 3]);
  t = remove(t, 2);
  assert.deepEqual(paneIds(t), [1, 3]);
  assert.equal(t.dir, "row", "the sibling took the parent's place");
  t = remove(t, 1);
  assert.deepEqual(t, leaf(3));
  assert.equal(remove(t, 3), null);
});

test("rects cover the box without gaps", () => {
  let t = split(leaf(1), 1, "row", 2);
  t = split(t, 2, "col", 3);
  const r = rects(t, { x: 0, y: 0, w: 100, h: 50 });
  assert.deepEqual(r.get(1), { x: 0, y: 0, w: 50, h: 50 });
  assert.deepEqual(r.get(2), { x: 50, y: 0, w: 50, h: 25 });
  assert.deepEqual(r.get(3), { x: 50, y: 25, w: 50, h: 25 });
  assert.equal(dividers(t).length, 2);
});

test("neighbor follows the layout", () => {
  let t = split(leaf(1), 1, "row", 2);
  t = split(t, 2, "col", 3);
  assert.equal(neighbor(t, 1, "right"), 2);
  assert.equal(neighbor(t, 3, "left"), 1);
  assert.equal(neighbor(t, 2, "down"), 3);
  assert.equal(neighbor(t, 3, "up"), 2);
  assert.equal(neighbor(t, 1, "left"), null);
});

test("resize moves the nearest divider on that side and clamps", () => {
  let t = split(leaf(1), 1, "row", 2);
  t = resize(t, 1, "right", 0.1);
  assert.ok(Math.abs(t.ratio - 0.6) < 1e-9);
  t = resize(t, 2, "left", 0.2);
  assert.ok(Math.abs(t.ratio - 0.4) < 1e-9);
  t = resize(t, 1, "left", 0.5);
  assert.equal(t, t, "pane 1 has no divider on its left: unchanged");
  t = setRatio(t, [], 5);
  assert.equal(t.ratio, 1 - MIN_RATIO);
});

test("inputs are not modified", () => {
  const t = split(leaf(1), 1, "row", 2);
  const copy = JSON.parse(JSON.stringify(t));
  split(t, 2, "col", 3);
  remove(t, 1);
  resize(t, 1, "right", 0.2);
  assert.deepEqual(t, copy);
});
