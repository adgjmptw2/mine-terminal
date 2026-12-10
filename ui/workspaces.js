// Workspaces at run time: the saved state coming back, switching (the other workspaces' shells keep running),
// adding a folder, renaming and closing, saving changes, and the narrow/expanded side.
import { NOOK, send, on } from "./ipc.js";
import { S, wsById, wsTabs, focusedPane, typingField } from "./state.js";
import * as M from "./workspace-model.js";
import * as P from "./panes.js";
import { renderSide, renderNow, initSide } from "./sidebar.js";
import { accountMenu, initStripUsage, startingAccounts, renderStatus } from "./statusbar.js";
import { promptBox, confirmBox, showMenu } from "./overlays.js";
import { notice } from "./toasts.js";
import { openSettings, settingsChanged } from "./settings.js";
import { renderHome } from "./home.js";

// Smoke runs neither read nor write the user's saved workspaces unless a scenario asks for it.
const persist = () => !NOOK.smoke || !!NOOK.smokeWorkspaces;

let saveTimer = null;

export function saveSoon() {
  if (!persist()) return;
  clearTimeout(saveTimer);
  saveTimer = setTimeout(saveNow, 700);
}

export function saveNow() {
  clearTimeout(saveTimer);
  saveTimer = null;
  if (persist()) send({ t: "save-workspaces", state: snapshot() });
}

function snapshot() {
  const state = {
    sidebarExpanded: S.sidebarExpanded,
    activeWsId: S.activeWs,
    workspaces: S.workspaces.map((ws) => ({
      ...ws,
      activeTabId: ws.activeTab != null ? `t-${ws.activeTab}` : null,
      tabs: wsTabs(ws.id).map((t) => ({ id: `t-${t.id}`, customTitle: t.customTitle, root: t.root, focus: t.focus })),
    })),
  };
  const out = M.serialize(state, (id) => {
    const p = S.panes.get(id);
    return { kind: (p && p.kind) || "shell", title: p && p.title };
  });
  // Workspaces not opened yet this run keep what was saved.
  out.workspaces.forEach((w, i) => {
    const pending = S.workspaces[i].pending;
    if (pending) {
      w.tabs = pending.tabs.map(M.toFileTab);
      w.active_tab_id = pending.activeTabId;
    }
  });
  return out;
}

/** Open the saved tabs of a workspace that was not visited yet this run. */
function openPending(ws) {
  const pending = ws.pending;
  ws.pending = null;
  if (!pending) return;
  let active = null;
  for (const saved of pending.tabs) {
    const tab = P.restoreTab(ws.id, saved);
    if (saved.id === pending.activeTabId) active = tab;
  }
  ws.activeTab = (active || wsTabs(ws.id)[0] || {}).id ?? null;
}

export function switchWs(id) {
  const ws = wsById(id);
  if (!ws) return;
  if (ws.pending) openPending(ws);
  S.activeWs = id;
  const tabs = wsTabs(id);
  const target = tabs.find((t) => t.id === ws.activeTab) || tabs[0];
  if (target) P.activateTab(target);
  else P.showEmpty();
  // New tabs here use this workspace's accounts: the usage chips, status bar and settings follow.
  renderStatus();
  renderSide();
  renderHome();
  settingsChanged();
  saveSoon();
}

function addFolder(path) {
  const existing = S.workspaces.find((w) => M.samePath(w.path, path));
  if (existing) return switchWs(existing.id);
  if (S.workspaces.length >= M.LIMITS.workspaces) {
    notice(null, `작업 공간은 ${M.LIMITS.workspaces}개까지입니다`, "warn");
    return;
  }
  const ws = M.newWorkspace(path, new Set(S.workspaces.map((w) => w.id)), S.workspaces.length);
  ws.activeTab = null;
  ws.pending = null;
  ws.accounts = startingAccounts();
  S.workspaces.push(ws);
  S.activeWs = ws.id;
  P.newTab();
}

let pickId = 0;
const picks = new Map();

/** Windows' folder picker, through Rust. Resolves the chosen path or null. */
export function pickFolder(initial) {
  return new Promise((resolve) => {
    const req = ++pickId;
    picks.set(req, resolve);
    send({ t: "pick-folder", req, initial: initial || null });
  });
}

on("folder-picked", (m) => {
  const resolve = picks.get(m.req);
  picks.delete(m.req);
  if (resolve) resolve(m.path || null);
});

let picking = false;

export async function addWs() {
  // A double click must not queue a second picker behind the first.
  if (picking) return;
  picking = true;
  try {
    const ws = wsById(S.activeWs);
    const path = await pickFolder(ws && ws.path);
    if (path) addFolder(path);
    else focusedPane() && focusedPane().focus();
  } finally {
    picking = false;
  }
}

async function renameWs(ws) {
  const name = await promptBox("작업 공간 이름", ws.name, "바꾸기");
  if (name && name.trim()) {
    ws.name = name.trim().slice(0, 64);
    renderSide();
    renderHome();
    saveSoon();
    P.updateTitle();
  }
  focusedPane() && focusedPane().focus();
}

async function closeWs(ws) {
  if (S.workspaces.length <= 1) return;
  const tabs = wsTabs(ws.id);
  const panes = tabs.reduce((n, t) => n + countPanes(t.root), 0);
  if (panes > 0 && !(await confirmBox(`${ws.name}의 탭 ${tabs.length}개를 닫고 목록에서 뺄까요?`, ws.path, "닫기"))) {
    focusedPane() && focusedPane().focus();
    return;
  }
  if (!S.workspaces.includes(ws)) return;
  const wasActive = ws.id === S.activeWs;
  S.workspaces.splice(S.workspaces.indexOf(ws), 1);
  // Move away first (to that workspace's tab, or home); closing the last tabs never closes the window.
  if (wasActive) switchWs(S.workspaces[0].id);
  for (const t of wsTabs(ws.id)) P.removeTabNow(t);
  renderSide();
  renderHome();
  saveSoon();
}

function countPanes(node) {
  return !node ? 0 : node.type === "pane" ? 1 : countPanes(node.a) + countPanes(node.b);
}

function wsMenu(id, x, y) {
  const ws = wsById(id);
  if (!ws) return;
  showMenu(
    x,
    y,
    [
      { label: "이 작업 공간 열기", run: () => switchWs(id) },
      { label: "이름 바꾸기", run: () => renameWs(ws) },
      { label: "폴더 경로 복사", run: () => send({ t: "copy", text: ws.path }) },
      "-",
      { label: "목록에서 빼기", disabled: S.workspaces.length <= 1, run: () => closeWs(ws) },
    ],
    () => focusedPane() && focusedPane().focus(),
  );
}

/** By id, for the settings window. */
export const renameWsById = (id) => wsById(id) && renameWs(wsById(id));
export const closeWsById = (id) => wsById(id) && closeWs(wsById(id));

export function toggleSidebar() {
  S.sidebarExpanded = !S.sidebarExpanded;
  renderNow();
  saveSoon();
  focusedPane() && focusedPane().focus();
}

/** After a failed restore: drop whatever was half built and start with one workspace for the start folder. */
export function resetWorkspaces() {
  for (const t of [...S.tabs]) P.discardTab(t);
  return initWorkspaces(true);
}

/** Bring back the saved state (or start with one workspace for the start folder) and open the active one. */
/** A new tab of `kind` in the active workspace, or (Shift) a split of the focused pane; `only`: accounts for it. */
const launch = (kind, split, only) => (split && S.activeTab ? P.splitFocused("row", kind, only) : P.newTab(kind, only));

export function initWorkspaces(fresh = false) {
  const saved = persist() && !fresh ? M.load(NOOK.workspaces) : null;
  const state = saved || M.firstRun(NOOK.startDir || "C:\\");
  S.sidebarExpanded = state.sidebarExpanded;
  S.workspaces = state.workspaces.map((w) => ({
    id: w.id,
    name: w.name,
    path: w.path,
    color: w.color,
    // Saved before accounts were per workspace: the last pick, fixed now so a pick elsewhere does not move it.
    accounts: w.accounts || startingAccounts(),
    activeTab: null,
    pending: w.tabs.length ? { tabs: w.tabs, activeTabId: w.activeTabId } : null,
  }));
  S.activeWs = state.activeWsId;
  S.hooks.changed = () => {
    renderSide();
    renderHome();
    saveSoon();
  };
  S.hooks.side = () => {
    renderSide();
    renderHome();
  };
  S.hooks.home = () => renderHome();
  initStripUsage({ launch });
  S.hooks.beforeClose = () => saveNow();
  S.hooks.toggleSidebar = toggleSidebar;
  S.hooks.addWs = addWs;
  initSide({
    switchWs,
    addWs,
    wsMenu,
    activateTab: (id) => {
      const t = S.tabs.find((x) => x.id === id);
      if (t) P.activateTab(t);
    },
    newTab: () => P.newTab(),
    launch,
    toggle: toggleSidebar,
    settings: () => openSettings(),
    accountMenu: (vendor, el) => accountMenu(vendor, el),
    refocus: () => {
      if (!document.querySelector(".modal-back, .menu") && !typingField(document.activeElement)) focusedPane() && focusedPane().focus();
    },
  });
  const ws = wsById(S.activeWs);
  openPending(ws);
  const tabs = wsTabs(ws.id);
  const target = tabs.find((t) => t.id === ws.activeTab) || tabs[0];
  // nook opens on the home screen; saved tabs are back in the strip, one click away (tests start in a tab).
  if (!NOOK.smoke) {
    P.showEmpty();
    return null;
  }
  if (!target) return P.newTab();
  P.activateTab(target);
  return focusedPane();
}
