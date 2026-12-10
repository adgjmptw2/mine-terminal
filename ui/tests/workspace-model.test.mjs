import test from "node:test";
import assert from "node:assert/strict";
import { serialize, load, instantiate, firstRun, folderName, newWorkspace, LIMITS, COLORS, colorOf, samePath, cleanAccounts } from "../workspace-model.js";
import * as L from "../layout.js";

test("folder names", () => {
  assert.equal(folderName("D:\\nook"), "nook");
  assert.equal(folderName("D:\\nook\\"), "nook");
  assert.equal(folderName("C:\\"), "C:");
  assert.equal(folderName(""), "");
});

test("first run: one workspace for the start folder, rail mode", () => {
  const s = firstRun("D:\\nook");
  assert.equal(s.sidebarExpanded, false);
  assert.equal(s.workspaces.length, 1);
  assert.equal(s.workspaces[0].name, "nook");
  assert.equal(s.activeWsId, s.workspaces[0].id);
});

test("new workspace ids do not collide", () => {
  const w = newWorkspace("D:\\a", new Set(["ws-1", "ws-2"]), 2);
  assert.equal(w.id, "ws-3");
});

test("save then load keeps layout, titles, focus and the active tab", () => {
  let root = L.leaf(10);
  root = L.split(root, 10, "row", 11);
  root = L.split(root, 11, "col", 12);
  root = L.setRatio(root, [], 0.6);
  const state = {
    sidebarExpanded: true,
    activeWsId: "ws-1",
    workspaces: [
      { id: "ws-1", name: "nook", path: "D:\\nook", color: "blue", activeTabId: "t-2",
        tabs: [
          { id: "t-1", customTitle: null, root: L.leaf(5), focus: 5 },
          { id: "t-2", customTitle: "작업", root, focus: 12 },
        ] },
    ],
  };
  const info = (id) => (id === 11 ? { kind: "claude", title: "Claude Code" } : { kind: "shell" });
  const saved = JSON.parse(JSON.stringify(serialize(state, info)));
  const back = load(saved);
  assert.equal(back.sidebarExpanded, true);
  assert.equal(back.workspaces[0].activeTabId, "t-2");
  const t2 = back.workspaces[0].tabs[1];
  assert.equal(t2.customTitle, "작업");
  let next = 100;
  const { root: r2, panes } = instantiate(t2.layout, () => next++);
  assert.equal(L.paneIds(r2).length, 3);
  assert.equal(r2.ratio, 0.6);
  // The focused pane maps back to the third pane; the agent pane is dormant, the shells are not.
  assert.equal(panes.find((p) => p.key === t2.focusKey).id, 102);
  assert.deepEqual(panes.map((p) => p.dormant), [false, true, false]);
  assert.equal(panes[1].title, "Claude Code");
});

test("malformed files fall back, bad parts are dropped", () => {
  assert.equal(load(null), null);
  assert.equal(load({ version: 2, workspaces: [] }), null);
  assert.equal(load({ version: 1, workspaces: [{ name: "no path" }] }), null);
  const s = load({
    version: 1,
    active_workspace_id: "nope",
    workspaces: [
      { id: "a b", path: "D:\\x", color: "chartreuse", tabs: [{ id: "t-1", layout: { type: "split", dir: "diag", ratio: 7, a: { type: "pane", key: "p-1" }, b: { type: "zzz" } } }, { layout: 5 }] },
      { id: "ws-9", path: "D:\\x", tabs: "no" },
    ],
  });
  assert.equal(s.workspaces.length, 2);
  assert.notEqual(s.workspaces[0].id, "a b");
  assert.equal(s.activeWsId, s.workspaces[0].id);
  // The split lost its broken half: one pane is left.
  assert.deepEqual(s.workspaces[0].tabs.map((t) => t.layout.type), ["pane"]);
  assert.equal(s.workspaces[1].tabs.length, 0);
  assert.ok(["blue", "purple", "green", "orange", "teal", "pink"].includes(s.workspaces[0].color));
});

test("ratios are clamped and duplicate keys renamed", () => {
  const s = load({
    version: 1,
    workspaces: [{ path: "D:\\x", tabs: [{ layout: { type: "split", dir: "col", ratio: 0, a: { type: "pane", key: "p-1" }, b: { type: "pane", key: "p-1" } } }] }],
  });
  const l = s.workspaces[0].tabs[0].layout;
  assert.ok(l.ratio >= L.MIN_RATIO);
  assert.notEqual(l.a.key, l.b.key);
});

test("limits", () => {
  const pane = (k) => ({ type: "pane", key: `p-${k}` });
  let big = pane(0);
  for (let i = 1; i <= LIMITS.panes; i++) big = { type: "split", dir: "row", ratio: 0.5, a: big, b: pane(i) };
  const tabs = Array.from({ length: LIMITS.tabs + 3 }, (_, i) => ({ id: `t-${i}`, layout: i === 0 ? big : pane(0) }));
  const s = load({ version: 1, workspaces: Array.from({ length: LIMITS.workspaces + 2 }, (_, i) => ({ id: `w${i}`, path: `D:\\${i}`, tabs })) });
  assert.equal(s.workspaces.length, LIMITS.workspaces);
  assert.equal(s.workspaces[0].tabs.length, LIMITS.tabs);
  // Too many panes in one tab: only the first is kept.
  assert.equal(s.workspaces[0].tabs[0].layout.type, "pane");
});

test("colour names from the file never reach Object's own keys", () => {
  for (const bad of ["constructor", "toString", "__proto__", "valueOf", 5, null]) {
    const s = load({ version: 1, workspaces: [{ path: "D:\\x", color: bad }] });
    assert.ok(Object.hasOwn(COLORS, s.workspaces[0].color), String(bad));
    assert.deepEqual(colorOf(bad), COLORS.blue);
  }
});

test("one folder, however it is spelled", () => {
  assert.ok(samePath("D:\\nook", "d:/nook/"));
  assert.ok(samePath("C:\\", "C:"));
  assert.ok(!samePath("D:\\nook", "D:\\nook2"));
});

test("accounts per workspace: saved, loaded, absent in old files, junk dropped", () => {
  const ws = (id, accounts) => ({ id, name: id, path: `D:\\${id}`, color: "blue", activeTabId: null, tabs: [], ...(accounts !== undefined ? { accounts } : {}) });
  const out = serialize({ sidebarExpanded: false, activeWsId: "a", workspaces: [ws("a", { claude: "회사", codex: "default" }), ws("b", null), ws("c")] }, () => ({ kind: "shell" }));
  assert.deepEqual(out.workspaces[0].accounts, { claude: "회사", codex: "default" });
  assert.equal("accounts" in out.workspaces[1], false);
  assert.equal("accounts" in out.workspaces[2], false);
  const back = load(JSON.parse(JSON.stringify(out)));
  assert.deepEqual(back.workspaces[0].accounts, { claude: "회사", codex: "default" });
  assert.equal(back.workspaces[1].accounts, null, "a file from before has none: the page fills them in");
  assert.equal(cleanAccounts(null), null);
  assert.equal(cleanAccounts("x"), null);
  assert.equal(cleanAccounts([]), null);
  assert.deepEqual(cleanAccounts({ claude: "a\u0007b", codex: "x".repeat(65), extra: "y" }), null);
  assert.deepEqual(cleanAccounts(JSON.parse('{"__proto__": {"claude": "p"}, "codex": "ok"}')), { codex: "ok" });
  assert.deepEqual(cleanAccounts({ claude: 5, codex: "<img src=x>" }), { codex: "<img src=x>" });
});
