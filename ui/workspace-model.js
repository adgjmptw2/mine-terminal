// Workspaces as saved in data/workspaces.json, and back. No DOM here, so `node --test` can check it.
//
// Saved (version 1):
//   { version: 1, sidebar_expanded, active_workspace_id,
//     workspaces: [{ id, name, path, color, active_tab_id, accounts?: { claude?, codex? },
//                    tabs: [{ id, custom_title?, focus_pane_key, layout }] }] }
//   accounts: the account names new tabs there use (absent in files from before they were per workspace).
//   layout: { type: "pane", key, kind, title? } | { type: "split", dir: "row" | "col", ratio, a, b }
//
// In memory, layout.js trees use numeric pane ids that change every run; the file uses keys ("p-1"), mapped on
// save and load. mine saves no tabs any more (12/13: every start is on the home screen); `load` still reads an older
// file's tabs and `instantiate` builds a layout from one, for the tests.

import { MIN_RATIO } from "./layout.js";

export const VERSION = 1;
export const LIMITS = { workspaces: 16, tabs: 16, panes: 8 };
/** Avatar colours (background, text), Material-like tones on the dark palette. */
export const COLORS = {
  blue: ["#284777", "#d7e3ff"],
  purple: ["#573e5c", "#fad8fd"],
  green: ["#1e502c", "#b8f0bf"],
  orange: ["#6b3b10", "#ffdcc2"],
  teal: ["#00504a", "#a6f2e8"],
  pink: ["#6b2c45", "#ffd9e2"],
};
const COLOR_NAMES = Object.keys(COLORS);
const KINDS = new Set(["shell", "claude", "codex", "agy", "opencode"]);
const ID_RE = /^[A-Za-z0-9_-]{1,40}$/;

const str = (v, max) => (typeof v === "string" && v.length > 0 && v.length <= max ? v : null);

/** { claude?, codex? } with only names that look like account names, or null. */
export function cleanAccounts(a) {
  if (!a || typeof a !== "object" || Array.isArray(a)) return null;
  const out = {};
  for (const v of ["claude", "codex"]) {
    const n = Object.hasOwn(a, v) ? str(a[v], 64) : null;
    if (n && !/[\x00-\x1f\x7f]/.test(n)) out[v] = n;
  }
  return Object.keys(out).length ? out : null;
}

/** The last part of a folder path: "D:\\nook" → "nook", "C:\\" → "C:". */
export function folderName(path) {
  const parts = String(path || "").split(/[\\/]+/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : "";
}

/** The same six for a light theme (pale background, dark letter). */
export const COLORS_LIGHT = {
  blue: ["#d6e3ff", "#0b305f"],
  purple: ["#fad8fd", "#3b2140"],
  green: ["#b8f0bf", "#0f3d1a"],
  orange: ["#ffdcc2", "#4a2800"],
  teal: ["#a6f2e8", "#00382f"],
  pink: ["#ffd9e2", "#4a1027"],
};

/** Avatar colours for a saved name and mode; any unknown name (including Object's own keys) gets blue. */
export const colorOf = (name, mode = "dark") => {
  const set = mode === "light" ? COLORS_LIGHT : COLORS;
  return Object.hasOwn(set, name) ? set[name] : set.blue;
};

/** Folder paths compared the way Windows does: case, slash direction and a trailing slash do not matter. */
export function samePath(a, b) {
  const n = (p) => String(p || "").replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
  return n(a) === n(b);
}

/** The colour the n-th workspace gets when none is saved. */
export const colorAt = (n) => COLOR_NAMES[n % COLOR_NAMES.length];

/** A new workspace for a folder. `taken` are ids already in use. */
export function newWorkspace(path, taken, index) {
  let n = 1;
  while (taken.has(`ws-${n}`)) n++;
  return { id: `ws-${n}`, name: folderName(path) || path, path, color: colorAt(index), activeTabId: null, tabs: [] };
}

/** The state on the first v2 run: one workspace for the start folder. */
export function firstRun(path) {
  const ws = newWorkspace(path, new Set(), 0);
  return { sidebarExpanded: false, activeWsId: ws.id, workspaces: [ws] };
}

// ---- runtime → file -------------------------------------------------------------------------------------------

/**
 * `state`: { sidebarExpanded, activeWsId, workspaces: [{ id, name, path, color, activeTabId,
 *            tabs: [{ id, customTitle, root, focus }] }] }   (root: a layout.js tree with numeric ids)
 * `paneInfo(id)` → { kind, title } for a live pane.
 */
export function serialize(state, paneInfo) {
  return {
    version: VERSION,
    sidebar_expanded: !!state.sidebarExpanded,
    active_workspace_id: state.activeWsId,
    workspaces: state.workspaces.map((ws) => {
      let n = 0;
      const keys = new Map();
      const keyOf = (id) => {
        if (!keys.has(id)) keys.set(id, `p-${++n}`);
        return keys.get(id);
      };
      const layout = (node) =>
        node.type === "pane"
          ? { type: "pane", key: keyOf(node.id), ...cleanInfo(paneInfo(node.id)) }
          : { type: "split", dir: node.dir, ratio: round(node.ratio), a: layout(node.a), b: layout(node.b) };
      return {
        id: ws.id,
        name: ws.name,
        path: ws.path,
        color: ws.color,
        active_tab_id: ws.activeTabId,
        ...(cleanAccounts(ws.accounts) ? { accounts: cleanAccounts(ws.accounts) } : {}),
        tabs: ws.tabs
          .filter((t) => t.root)
          .map((t) => {
            const l = layout(t.root);
            return { id: t.id, custom_title: t.customTitle || null, focus_pane_key: keys.get(t.focus) || null, layout: l };
          }),
      };
    }),
  };
}

const round = (r) => Math.round(r * 10000) / 10000;

function cleanInfo(info) {
  const kind = info && KINDS.has(info.kind) ? info.kind : "shell";
  const title = info && typeof info.title === "string" && info.title ? info.title.slice(0, 200) : null;
  return title ? { kind, title } : { kind };
}

// ---- file → runtime -------------------------------------------------------------------------------------------

function countPanes(node) {
  return node.type === "pane" ? 1 : countPanes(node.a) + countPanes(node.b);
}

/** A checked copy of a saved layout, or null. Keys are made unique within the tab. */
function checkLayout(node, keys, depth = 0) {
  if (!node || typeof node !== "object" || depth > 12) return null;
  if (node.type === "pane") {
    let key = str(node.key, 40) && ID_RE.test(node.key) ? node.key : null;
    if (!key || keys.has(key)) key = `p-x${keys.size + 1}`;
    keys.add(key);
    const kind = KINDS.has(node.kind) ? node.kind : "shell";
    const title = str(node.title, 200);
    return { type: "pane", key, kind, ...(title ? { title } : {}) };
  }
  if (node.type === "split") {
    const a = checkLayout(node.a, keys, depth + 1);
    const b = checkLayout(node.b, keys, depth + 1);
    if (!a || !b) return a || b;
    const dir = node.dir === "col" ? "col" : "row";
    const r = Number(node.ratio);
    const ratio = Number.isFinite(r) ? Math.min(1 - MIN_RATIO, Math.max(MIN_RATIO, r)) : 0.5;
    return { type: "split", dir, ratio, a, b };
  }
  return null;
}

function firstPane(node) {
  return node.type === "pane" ? node : firstPane(node.a);
}

/**
 * Reads a saved state; anything malformed is dropped, limits applied. Returns null when nothing usable is left
 * (the caller then uses `firstRun`). Tabs come back as { id, customTitle, layout (keys), focusKey }.
 */
export function load(json) {
  if (!json || typeof json !== "object" || json.version !== VERSION || !Array.isArray(json.workspaces)) return null;
  const ids = new Set();
  const workspaces = [];
  for (const w of json.workspaces) {
    if (workspaces.length >= LIMITS.workspaces) break;
    if (!w || typeof w !== "object") continue;
    const path = str(w.path, 400);
    if (!path) continue;
    let id = str(w.id, 40) && ID_RE.test(w.id) && !ids.has(w.id) ? w.id : null;
    if (!id) id = newWorkspace(path, ids, 0).id;
    ids.add(id);
    const tabIds = new Set();
    const tabs = [];
    for (const t of Array.isArray(w.tabs) ? w.tabs : []) {
      if (tabs.length >= LIMITS.tabs) break;
      if (!t || typeof t !== "object") continue;
      const keys = new Set();
      let layout = checkLayout(t.layout, keys);
      if (!layout) continue;
      if (countPanes(layout) > LIMITS.panes) layout = firstPane(layout);
      let tid = str(t.id, 40) && ID_RE.test(t.id) && !tabIds.has(t.id) ? t.id : null;
      if (!tid) {
        let n = 1;
        while (tabIds.has(`t-${n}`)) n++;
        tid = `t-${n}`;
      }
      tabIds.add(tid);
      const focusKey = keys.has(t.focus_pane_key) ? t.focus_pane_key : firstPane(layout).key;
      tabs.push({ id: tid, customTitle: str(t.custom_title, 200), layout, focusKey });
    }
    workspaces.push({
      id,
      name: str(w.name, 64) || folderName(path) || path,
      path,
      color: typeof w.color === "string" && Object.hasOwn(COLORS, w.color) ? w.color : colorAt(workspaces.length),
      activeTabId: tabIds.has(w.active_tab_id) ? w.active_tab_id : tabs[0]?.id ?? null,
      accounts: cleanAccounts(w.accounts),
      tabs,
    });
  }
  if (!workspaces.length) return null;
  return {
    sidebarExpanded: json.sidebar_expanded === true,
    activeWsId: ids.has(json.active_workspace_id) ? json.active_workspace_id : workspaces[0].id,
    workspaces,
  };
}

/** A tab as `load` returns it, back in the file's form (for workspaces not opened this run). */
export function toFileTab(t) {
  return { id: t.id, custom_title: t.customTitle || null, focus_pane_key: t.focusKey, layout: t.layout };
}

/**
 * A saved layout with fresh numeric ids from `newId()`. Returns { root, panes: [{ id, key, kind, title, dormant }] }:
 * agent panes are dormant (shown as a card, nothing started); shells start again.
 */
export function instantiate(layout, newId) {
  const panes = [];
  const build = (node) => {
    if (node.type === "pane") {
      const id = newId();
      panes.push({ id, key: node.key, kind: node.kind, title: node.title || null, dormant: node.kind !== "shell" });
      return { type: "pane", id };
    }
    return { type: "split", dir: node.dir, ratio: node.ratio, a: build(node.a), b: build(node.b) };
  };
  return { root: build(layout), panes };
}
