import test from "node:test";
import assert from "node:assert/strict";
import { pickStage, MIN_TAB, SLACK } from "../titlebar.js";

const m = (o) => ({ avail: 600, tabsNat: 300, tabCount: 3, gap: 4, chipsFull: 300, chipsRing: 150, chipsOne: 34, ...o });

test("the chips give way first, then the tabs shrink, then the overflow list", () => {
  assert.equal(pickStage(0, m({})), 0, "300 + 300 fits 600");
  assert.equal(pickStage(0, m({ tabsNat: 400 })), 1, "rings only");
  assert.equal(pickStage(0, m({ tabsNat: 500 })), 2, "one chip");
  assert.equal(pickStage(0, m({ tabsNat: 700, tabCount: 5 })), 3, `5 tabs at ${MIN_TAB} fit`);
  assert.equal(pickStage(0, m({ tabsNat: 1200, tabCount: 8 })), 4, "8 tabs do not fit even shrunk");
});

test("going back to a roomier stage needs spare room (no flipping at the edge)", () => {
  // Exactly fits stage 1: from 0 it stays at 1 until there are SLACK px to spare.
  const edge = m({ tabsNat: 450 }); // 450 + 150 = 600
  assert.equal(pickStage(0, edge), 1);
  assert.equal(pickStage(2, edge), 2, "from 2, stage 1 needs 600 + SLACK");
  assert.equal(pickStage(2, m({ tabsNat: 450 - SLACK })), 1);
  assert.equal(pickStage(4, m({ tabsNat: 100, tabCount: 1 })), 0, "one short tab: all the way back");
});
