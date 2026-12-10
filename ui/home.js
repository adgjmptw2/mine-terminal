// The home screen (the pinned 홈 tab): the time, one line on how the sessions are going, then three cards — the
// open sessions everywhere, new sessions in this workspace, and the workspaces. Shown at start, after the last tab
// closes, and from the 홈 tab. Drawing only; the buttons call back. Costs nothing while hidden: no timer, no draw.
import { S, esc, keyLabel } from "./state.js";
import { ICON, GLYPH, logo } from "./icons.js";
import { colorOf } from "./workspace-model.js";
import { shownState } from "./agents.js";
import { STATE_TEXT } from "./agent-state.js";
import { selectedName } from "./statusbar.js";

const box = () => document.getElementById("empty");
let act = {};
let queued = false;
let clockTimer = null;

const DAYS = "일월화수목금토";
const pad = (n) => String(n).padStart(2, "0");

/** `actions`: { start(kind), goTo(tab), switchWs(id), addWs(), accountMenu(vendor, el) } */
export function initHome(actions) {
  act = actions;
  S.hooks.homeVis = homeVisible;
  const el = box();
  el.addEventListener("click", (ev) => {
    const b = ev.target.closest("button");
    if (!b || !el.contains(b)) return;
    if (b.dataset.start) act.start(b.dataset.start);
    else if (b.dataset.tab) {
      const t = S.tabs.find((x) => x.id === Number(b.dataset.tab));
      if (t) act.goTo(t);
    } else if (b.dataset.ws) act.switchWs(b.dataset.ws);
    else if (b.dataset.act === "add-ws") act.addWs();
  });
  // Which account new Claude / Codex tabs use, as on the strip's usage chips.
  el.addEventListener("contextmenu", (ev) => {
    const b = ev.target.closest("[data-start]");
    if (!b || (b.dataset.start !== "claude" && b.dataset.start !== "codex")) return;
    ev.preventDefault();
    act.accountMenu && act.accountMenu(b.dataset.start, b);
  });
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) stopClock();
    else if (!box().hidden) tick();
  });
}

export const homeShown = () => !box().hidden;

/** The 홈 tab came to the front (draw, start the clock) or went behind (stop it). */
function homeVisible(shown) {
  if (shown) {
    renderHome();
    startClock();
  } else stopClock();
}

/** Redraw on the next frame while the home screen is up (agent states, usage, tabs change often). */
export function renderHome() {
  if (queued || box().hidden) return;
  queued = true;
  requestAnimationFrame(() => {
    queued = false;
    if (!box().hidden) draw();
  });
}

// ---- the clock: one timer, to the next minute, only while home is in front ----------------------------------

function stopClock() {
  clearTimeout(clockTimer);
  clockTimer = null;
}

function startClock() {
  stopClock();
  if (box().hidden || document.hidden) return;
  clockTimer = setTimeout(tick, 60000 - (Date.now() % 60000) + 50);
}

function tick() {
  clockTimer = null;
  const c = box().querySelector(".hclock");
  const d = box().querySelector(".hdate");
  if (c) c.textContent = clockText();
  if (d) d.textContent = dateText();
  startClock();
}

/** Whether the clock timer is set (tests: none while a tab is in front). */
export const clockPending = () => clockTimer !== null;

const clockText = (d = new Date()) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;
const dateText = (d = new Date()) => `${d.getMonth() + 1}월 ${d.getDate()}일 ${DAYS[d.getDay()]}요일`;

// ---- parts -------------------------------------------------------------------------------------------------

const acctName = (v) => {
  const n = selectedName(v);
  return n && n !== "default" ? n : "기본";
};

/** { state, label, title } for a tab's strongest agent (or its ended one), or null. */
function tabState(t) {
  const shown = shownState([...S.panes.values()].filter((p) => p.tab === t));
  if (shown) return shown;
  const p = S.panes.get(t.focus);
  return p && p.agent && p.agent.shown === "ended" ? { state: "ended", label: STATE_TEXT.ended, title: "" } : null;
}

/** The state cell of a row: its text with minutes, "끝남" with how long it took as a tooltip. */
const stateCell = (sh, fallback) =>
  `<span class="hstate ${sh ? sh.state : ""}"${sh && sh.title ? ` title="${esc(sh.title)}"` : ""}>${esc(sh ? sh.label : fallback)}</span>`;

function summary() {
  if (!S.tabs.length) return "열린 세션 없음";
  const counts = { running: 0, waiting: 0, finished: 0 };
  for (const t of S.tabs) {
    const st = tabState(t);
    if (st && st.state in counts) counts[st.state]++;
  }
  const parts = [`열린 세션 ${S.tabs.length}개`];
  if (counts.waiting) parts.push(`<b class="wait">확인 대기 ${counts.waiting}</b>`);
  if (counts.running) parts.push(`작업 중 ${counts.running}`);
  if (counts.finished) parts.push(`<b class="done">끝남 ${counts.finished}</b>`);
  return parts.join(" · ");
}

function avatar(ws) {
  const [bg, fg] = colorOf(ws.color, document.documentElement.dataset.theme);
  return `<span class="ws small" style="background:${bg};color:${fg}">${esc((ws.name || "?").trim().charAt(0) || "?")}</span>`;
}

function sessions() {
  if (!S.tabs.length) return `<div class="hnone">없음</div>`;
  const wsName = (id) => (S.workspaces.find((w) => w.id === id) || {}).name || "";
  return S.tabs
    .map((t) => {
      const p = S.panes.get(t.focus);
      const st = tabState(t);
      const title = t.customTitle || (t.el.querySelector(".title") || {}).textContent || "PowerShell";
      const glyph = st && GLYPH[st.state] ? GLYPH[st.state] : "";
      return (
        `<button class="hrow" data-tab="${t.id}"><span class="hglyph">${glyph}</span><span class="hlogo">${logo(p && p.kind)}</span>` +
        `<span class="htitle">${esc(title)}</span><span class="hdim">${esc(wsName(t.ws))}</span>` +
        `${stateCell(st, "")}</button>`
      );
    })
    .join("");
}

function starts() {
  return [
    ["shell", "PowerShell", "", "new-tab"],
    ["claude", "Claude", acctName("claude"), "new-claude"],
    ["codex", "Codex", acctName("codex"), "new-codex"],
    ["agy", "agy", "", "new-agy"],
    ["opencode", "OpenCode", "", "new-opencode"],
  ]
    .map(([k, label, acct, action]) => {
      const key = keyLabel(action);
      return (
        `<button class="hrow" data-start="${k}"${k === "shell" ? ' id="empty-new"' : ""}><span class="hlogo">${logo(k === "shell" ? null : k)}</span>` +
        `<span class="htitle">${label}</span><span class="hdim">${esc(acct)}</span>${key ? `<span class="kbd">${esc(key)}</span>` : ""}</button>`
      );
    })
    .join("");
}

function workspaces() {
  return (
    S.workspaces
      .map((w) => {
        const tabs = S.tabs.filter((t) => t.ws === w.id);
        const n = tabs.length || (w.pending ? w.pending.tabs.length : 0);
        const st = shownState([...S.panes.values()].filter((p) => p.tab && p.tab.ws === w.id));
        return (
          `<button class="hrow${w.id === S.activeWs ? " on" : ""}" data-ws="${esc(w.id)}" title="${esc(w.path)}">${avatar(w)}` +
          `<span class="htitle">${esc(w.name)}</span><span class="hdim mono">${esc(w.path)}</span>` +
          `${stateCell(st, `탭 ${n}`)}</button>`
        );
      })
      .join("") + `<button class="hrow add" data-act="add-ws"><span class="hlogo">${ICON.plus(14)}</span><span class="htitle">작업 공간 추가</span></button>`
  );
}

function draw() {
  const ws = S.workspaces.find((w) => w.id === S.activeWs);
  if (!ws) return;
  box().innerHTML =
    `<div class="home">` +
    `<header class="hhero"><div class="hclock">${clockText()}</div><div class="hdate">${dateText()}</div><div class="hline">${summary()}</div></header>` +
    `<div class="hgrid">` +
    `<section class="hcard hcard-sessions" aria-label="열린 세션"><div class="ct">열린 세션</div><div class="hlist">${sessions()}</div></section>` +
    `<section class="hcard hcard-start" aria-label="새 세션"><div class="ct">새 세션<span class="fill"></span><span class="ct-ws" title="${esc(ws.path)}">${avatar(ws)}${esc(ws.name)}</span></div>${starts()}</section>` +
    `<section class="hcard hcard-ws" aria-label="작업 공간"><div class="ct">작업 공간</div><div class="hlist">${workspaces()}</div></section>` +
    `</div></div>`;
}
