// The left side: a thin strip by default (workspace avatars with their state dot, add, expand, settings), or the
// expanded sidebar (start buttons, workspaces with their tabs, folder and branch). Usage lives in the tab strip. Drawing only; what the buttons do is
// handed in by workspaces.js.
import { S, esc, keyLabel } from "./state.js";
import { ICON, GLYPH, logo } from "./icons.js";
import { strongest, shownState } from "./agents.js";
import { STATE_TEXT } from "./agent-state.js";
import { colorOf } from "./workspace-model.js";
import { selectedName, renderStripUsage, accountsNote } from "./statusbar.js";

const side = () => document.getElementById("side");
let act = {};

const VENDORS = [
  ["claude", "Claude"],
  ["codex", "Codex"],
  ["agy", "agy"],
  ["opencode", "OpenCode"],
];


function avatar(ws, cls = "ws") {
  const [bg, fg] = colorOf(ws.color, document.documentElement.dataset.theme);
  const letter = esc((ws.name || "?").trim().charAt(0) || "?");
  return `<span class="${cls}" style="background:${bg};color:${fg}">${letter}</span>`;
}

/** The dot on a workspace: its strongest agent state, else a shell's bell or unread output. */
function wsBadge(wsId) {
  let bell = false;
  let unread = false;
  for (const t of S.tabs) {
    if (t.ws !== wsId) continue;
    bell ||= t.el.classList.contains("bell");
    unread ||= t.el.classList.contains("unread");
  }
  const agent = strongest([...S.panes.values()].filter((p) => p.tab && p.tab.ws === wsId));
  return agent || (bell ? "bell" : unread ? "unread" : "");
}

function renderRail() {
  const wss = S.workspaces
    .map((ws) => {
      const badge = wsBadge(ws.id);
      const active = ws.id === S.activeWs ? " active" : "";
      const state = STATE_TEXT[badge] ? ` · ${STATE_TEXT[badge]}` : "";
      return (
        `<button class="ws-btn${active}" data-ws="${esc(ws.id)}" title="${esc(`${ws.name} · ${ws.path}${accountsNote(ws)}${state}`)}" aria-label="작업 공간 ${esc(ws.name)}">` +
        `<span class="ws-wrap">${avatar(ws)}${badge ? `<span class="ws-dot ${badge}"></span>` : ""}</span></button>`
      );
    })
    .join("");
  side().innerHTML =
    `<div class="rail-ws">${wss}<button class="ws-add" data-act="add-ws" title="작업 공간 추가" aria-label="작업 공간 추가">${ICON.plus(13)}</button></div>` +
    `<div class="fill"></div>` +
    `<button class="ib" data-act="toggle" title="펼치기 (${esc(keyLabel("toggle-sidebar"))})" aria-label="사이드바 펼치기">${ICON.sidebarOpen()}</button>` +
    `<button class="ib" data-act="settings" title="설정 (${esc(keyLabel("settings"))})" aria-label="설정">${ICON.gear()}</button>`;
}

function tabRow(t) {
  const pane = S.panes.get(t.focus);
  const title = t.customTitle || (t.el.querySelector(".title") || {}).textContent || "PowerShell";
  const panes = t.root ? paneIdsOf(t.root).map((id) => S.panes.get(id)) : [];
  const shown = shownState(panes);
  const agent = shown ? shown.state : pane && pane.agent && pane.agent.shown === "ended" ? "ended" : null;
  const badge = t.el.classList.contains("bell") ? "bell" : t.el.classList.contains("unread") ? "unread" : "";
  const n = panes.length;
  const glyph = agent && GLYPH[agent] ? `<span class="glyph agent">${GLYPH[agent]}</span>` : `<span class="glyph ${badge}"></span>`;
  const right = agent
    ? `<span class="sstate ${agent}"${shown && shown.title ? ` title="${esc(shown.title)}"` : ""}>${esc(shown ? shown.label : STATE_TEXT[agent])}</span>`
    : n > 1
      ? `<span class="scount">칸 ${n}</span>`
      : "";
  return (
    `<button class="srow${t === S.activeTab ? " active" : ""}" data-tab="${t.id}">` +
    `${glyph}<span class="slogo">${logo(pane && pane.kind)}</span>` +
    `<span class="stitle">${esc(title)}</span>${right}</button>`
  );
}

function paneIdsOf(node) {
  return node.type === "pane" ? [node.id] : [...paneIdsOf(node.a), ...paneIdsOf(node.b)];
}

/** Start buttons for the three agents (with the account new tabs use). */
function launchRow() {
  const acct = (v) => {
    const n = v === "claude" || v === "codex" ? selectedName(v) : null;
    return n && n !== "default" ? ` <span class="dim">${esc(n)}</span>` : "";
  };
  return (
    `<div class="launch">` +
    VENDORS.map(([v, label]) => `<button data-launch="${v}" title="${label} 새 탭 (Shift: 오른쪽 분할)">${logo(v, 18)}<span>${label}${acct(v)}</span></button>`).join("") +
    `</div>`
  );
}

function countPanes(node) {
  return node.type === "pane" ? 1 : countPanes(node.a) + countPanes(node.b);
}

/** The workspace's git branch: from its focused panes first, then any pane; the last one reported when none is open. */
function branchOf(wsId) {
  const tabs = S.tabs.filter((t) => t.ws === wsId);
  const focused = tabs.map((t) => S.panes.get(t.focus)).filter(Boolean);
  const any = [...S.panes.values()].filter((p) => p.tab && p.tab.ws === wsId);
  const found = [...focused, ...any].find((p) => p.branch);
  return found ? found.branch : S.wsBranch.get(wsId) || null;
}

function renderExpanded() {
  const list = S.workspaces
    .map((ws) => {
      const tabs = S.tabs.filter((t) => t.ws === ws.id);
      const count = tabs.length || (ws.pending ? ws.pending.tabs.length : 0);
      if (ws.id !== S.activeWs) {
        const badge = wsBadge(ws.id);
        return (
          `<button class="ws-row" data-ws="${esc(ws.id)}" title="${esc(ws.path + accountsNote(ws))}">${avatar(ws, "ws small")}` +
          `<span class="ws-name">${esc(ws.name)}</span>${badge ? `<span class="ws-dot inline ${badge}"></span>` : ""}` +
          `<span class="ws-count">${count}</span></button>`
        );
      }
      const branch = branchOf(ws.id);
      return (
        `<div class="ws-card" data-ws="${esc(ws.id)}"><div class="ws-card-head">${avatar(ws, "ws small")}` +
        `<span class="ws-name">${esc(ws.name)}</span><span class="ws-count">탭 ${tabs.length}</span></div>` +
        `<div class="ws-chips"><span class="chip folder mono" title="${esc(ws.path)}">${esc(ws.path)}</span>` +
        (branch ? `<span class="chip branch mono">${esc(branch)}</span>` : "") +
        `</div>${tabs.map(tabRow).join("")}` +
        `<button class="srow new" data-act="new-tab">${ICON.plus(12)}<span class="stitle">새 탭</span><span class="kbd">${esc(keyLabel("new-tab"))}</span></button></div>`
      );
    })
    .join("");
  side().innerHTML =
    `<div class="side-head"><span>새 세션</span></div>${launchRow()}` +
    `<div class="side-head"><span>작업 공간</span><button class="ib" data-act="add-ws" title="작업 공간 추가" aria-label="작업 공간 추가">${ICON.plus()}</button></div>` +
    `<div class="side-list">${list}</div>` +
    `<div class="side-foot"><button class="ib" data-act="toggle" title="접기 (${esc(keyLabel("toggle-sidebar"))})" aria-label="사이드바 접기">${ICON.sidebarClose()}</button>` +
    `<span class="fill"></span><button class="ib" data-act="settings" title="설정 (${esc(keyLabel("settings"))})" aria-label="설정">${ICON.gear()}</button></div>`;
}

let queued = false;

/** Redraw on the next frame (many changes in one turn draw once). */
export function renderSide() {
  if (queued) return;
  queued = true;
  requestAnimationFrame(() => {
    queued = false;
    renderNow();
  });
}

let shownExpanded = null;
let openingTimer = null;

/** Opening the wide sidebar: the panel opens from the left and its rows slide in one after another (Aynx-like).
 *  Only transform, opacity and clip-path move, so the terminals are resized once, not on every frame. */
function playOpening() {
  const el = side();
  let i = 0;
  for (const row of el.querySelectorAll(".side-head, .launch button, .ws-card-head, .ws-chips, .ws-card .srow, .ws-row, .side-foot")) {
    row.classList.add("anim");
    row.style.setProperty("--i", String(Math.min(i++, 14)));
  }
  el.classList.remove("opening");
  void el.offsetWidth;
  el.classList.add("opening");
  clearTimeout(openingTimer);
  openingTimer = setTimeout(() => {
    el.classList.remove("opening");
    for (const row of el.querySelectorAll(".anim")) row.classList.remove("anim");
  }, 900);
}

export function renderNow() {
  document.body.classList.toggle("expanded", !!S.sidebarExpanded);
  document.body.classList.toggle("rail", !S.sidebarExpanded);
  side().classList.toggle("expanded", !!S.sidebarExpanded);
  if (S.sidebarExpanded) renderExpanded();
  else renderRail();
  // From the rail to the wide panel (not on start, not on redraws while open).
  if (S.sidebarExpanded && shownExpanded === false) playOpening();
  shownExpanded = !!S.sidebarExpanded;
  // The status bar may have appeared or gone with the layout, and the key ⚠ with it.
  renderStripUsage();
}

/** `actions`: { switchWs(id), addWs(), wsMenu(id, x, y), activateTab(id), newTab(), toggle(), settings(), accountMenu(vendor, el) } */
let wired = false;

export function initSide(actions) {
  act = actions;
  if (wired) return renderNow();
  wired = true;
  const el = side();
  el.addEventListener("click", (ev) => {
    const b = ev.target.closest("button");
    if (!b || !el.contains(b)) return;
    if (b.dataset.ws) act.switchWs(b.dataset.ws);
    else if (b.dataset.tab) act.activateTab(Number(b.dataset.tab));
    else if (b.dataset.launch) act.launch(b.dataset.launch, ev.shiftKey);
    else if (b.dataset.act === "add-ws") act.addWs();
    else if (b.dataset.act === "new-tab") act.newTab();
    else if (b.dataset.act === "toggle") act.toggle();
    else if (b.dataset.act === "settings") act.settings(b);
  });
  el.addEventListener("contextmenu", (ev) => {
    ev.preventDefault();
    const b = ev.target.closest("[data-ws]");
    if (b) return act.wsMenu(b.dataset.ws, ev.clientX, ev.clientY);
    // A start button: which account new tabs of that tool use.
    const r = ev.target.closest("[data-launch]");
    const v = r && r.dataset.launch;
    if (v === "claude" || v === "codex") act.accountMenu(v, r);
  });
  // Back to the terminal after a click (buttons never keep the keyboard).
  el.addEventListener("mouseup", () => act.refocus && act.refocus());
  renderNow();
}
