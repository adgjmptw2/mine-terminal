// Tabs and their split panes: the pill tab strip, pane cards laid out from layout.js, dividers, rename and drag,
// closing, and the actions shortcuts run.
import { Pane } from "./terminal.js";
import * as L from "./layout.js";
import { send } from "./ipc.js";
import { S, termOptions, keyLabel, focusedPane, esc, wsById, wsTabs, changed, sideChanged } from "./state.js";
import { instantiate, LIMITS } from "./workspace-model.js";
import { notice } from "./toasts.js";
import { toggleThemePanel } from "./theme-panel.js";
import { openPalette } from "./palette.js";
import { openSettings } from "./settings.js";
import { ICON, GLYPH, logo } from "./icons.js";
import * as A from "./agents.js";
import { stateLabel, formatDuration } from "./agent-state.js";
import { confirmBox, showMenu, closeMenu, FindBar } from "./overlays.js";
import { renderStatus, toggleStatusBar, accountsFor } from "./statusbar.js";
import { toggleChat } from "./chat.js";
import { togglePipeline } from "./pipeline.js";
import { updateStrip, titleChanged, hiddenTabs } from "./titlebar.js";

const panesEl = document.getElementById("panes");
const tabsEl = document.getElementById("tabs");
const homeTabEl = document.getElementById("home-tab");
export const find = new FindBar(panesEl);

// ---- panes ------------------------------------------------------------------------------------------

const hooks = {
  focus(pane) {
    const tab = pane.tab;
    if (tab.focus !== pane.id) {
      tab.focus = pane.id;
      markFocus(tab);
      setTabTitle(tab, pane.title);
      renderTabLogo(tab);
      renderStatus();
      changed();
    }
    A.onSeen(pane);
  },
  title(pane, text) {
    A.onTitle(pane, text);
    renderHead(pane);
    if (pane.tab.focus === pane.id) setTabTitle(pane.tab, text);
  },
  input(pane, d) {
    A.onInput(pane, d);
  },
  output(pane) {
    A.onOutput(pane);
  },
  resized(pane) {
    A.onResize(pane);
  },
  activity(pane) {
    const c = pane.tab.el.classList;
    if (pane.tab !== S.activeTab && !c.contains("unread")) {
      c.add("unread");
      sideChanged();
    }
  },
  bell(pane) {
    // An agent's bell is a hint for its state (shown on its own); a shell's marks the tab.
    if (pane.agent) return A.onBell(pane);
    const away = !document.body.classList.contains("focused");
    const c = pane.tab.el.classList;
    if ((pane.tab !== S.activeTab || away) && !c.contains("bell")) {
      c.add("bell");
      sideChanged();
    }
    // e.g. Claude Code ringing when it finishes: flash the taskbar button while nook is behind other windows.
    if (away && ((S.config.terminal || {}).bell_flash ?? true)) send({ t: "attention" });
  },
  contextMenu(pane, ev) {
    hooks.focus(pane);
    const menuMode = (S.config.terminal || {}).right_click === "menu";
    if (menuMode !== ev.shiftKey) paneMenu(pane, ev.clientX, ev.clientY);
    else if (!pane.copy()) pane.paste();
  },
  confirmPaste(text) {
    if (!(S.config.terminal || {}).confirm_multiline_paste) return Promise.resolve(true);
    const lines = text.replace(/\r\n?/g, "\n").replace(/\n+$/, "").split("\n");
    const head = lines.slice(0, 3).map((l) => (l.length > 80 ? l.slice(0, 80) + "…" : l)).join("\n");
    return confirmBox(`${lines.length}줄 붙여넣을까요?`, head + (lines.length > 3 ? "\n…" : ""), "붙여넣기");
  },
  closeEnded(pane) {
    closePane(pane.id);
  },
  headAction(pane, what) {
    if (what === "close") return closePane(pane.id);
    focusPane(pane.id);
    splitFocused("row");
  },
};

function createPane(tab, id = S.nextPaneId++, kind = "shell") {
  const pane = new Pane(id, tab.body, send, termOptions(), hooks);
  pane.tab = tab;
  pane.kind = kind;
  A.attach(pane);
  S.panes.set(id, pane);
  renderHead(pane);
  return pane;
}

/** Programs running (not dormant, not ended): at most 32 at once. */
const MAX_LIVE = 32;
function roomForOne() {
  const live = [...S.panes.values()].filter((p) => !p.dormant && !p.ended).length;
  if (live < MAX_LIVE) return true;
  notice(null, `한 번에 ${MAX_LIVE}개까지 열 수 있습니다`, "warn");
  return false;
}

const STATE_CHIP = {
  running: (a) => ({ cls: "state run", html: `${GLYPH.running}${esc(stateLabel(a, performance.now()))}` }),
  waiting: (a) => ({ cls: "state wait", html: esc(stateLabel(a, performance.now())) }),
  finished: (a) => ({ cls: "state done", html: `${GLYPH.finished}끝남`, title: formatDuration(a.lastDuration) }),
  ended: () => ({ cls: "state ended", html: "종료됨" }),
};

const SHELL_NAMES = { pwsh: "PowerShell", powershell: "Windows PowerShell", cmd: "명령 프롬프트" };

/** A program's own title is often its exe path (maybe after "관리자: "): show a name instead. An agent pane shows
 *  the agent's name until the agent sets a title of its own. Other titles as given. */
function shortTitle(text, kind = "shell") {
  const t = (text || "").trim();
  const agent = A.AGENT_LABEL[kind];
  const m = /^((?:관리자|Administrator):\s+)?"?[A-Za-z]:\\(?:[^\\"]+\\)*([^\\"]+?)(?:\.exe)?"?$/i.exec(t);
  if (!m) return t || agent || "PowerShell";
  if (agent) return agent;
  const name = SHELL_NAMES[m[2].toLowerCase()] || m[2];
  return m[1] ? `관리자: ${name}` : name;
}

const named = (n) => n && n !== "default";

/** A pane's header: logo, title, then chips for its accounts (when not the default ones), folder and branch. */
export function renderHead(pane) {
  const chips = [];
  const st = pane.agent && STATE_CHIP[pane.agent.shown];
  if (st) chips.push(st(pane.agent));
  const acc = pane.accounts;
  // An agent shows only its own account; a shell both (it may start either).
  const mine = pane.kind === "claude" ? [acc && acc.claude] : pane.kind === "codex" ? [acc && acc.codex] : pane.kind === "agy" || pane.kind === "opencode" ? [] : acc ? [acc.claude, acc.codex] : [];
  if (acc && mine.some(named)) {
    const names = [...new Set(mine.filter(named))];
    chips.push({
      cls: "acct",
      html: `${ICON.person()}${esc(names.join(" · "))}`,
      title: `Claude ${named(acc.claude) ? acc.claude : "기본"} · Codex ${named(acc.codex) ? acc.codex : "기본"}`,
    });
  }
  if (pane.folder) chips.push({ cls: "folder", html: `${ICON.folder()}${esc(pane.folder)}`, title: `시작 폴더 ${pane.cwd || ""}` });
  if (pane.branch) chips.push({ cls: "branch mono", html: `${ICON.branch()}${esc(pane.branch)}`, title: `브랜치 ${pane.branch}` });
  if (pane.stat) {
    chips.push({
      cls: "stat mono",
      html: `${ICON.gauge()}${pane.stat.cpu ? `${esc(pane.stat.cpu)} · ` : ""}${esc(pane.stat.mem)}`,
      title: "이 칸의 셸과 그 아래 프로세스 (CPU는 PC 전체 기준)",
    });
  }
  const title = shortTitle(pane.title, pane.kind);
  pane.setHead(logo(pane.kind), title, pane.title || title, chips);
}

/** The tab's glyph: the strongest agent state in it, else the shell dots (unread/bell) from CSS. */
export function renderTabGlyph(tab) {
  const st = A.strongest(L.paneIds(tab.root).map((id) => S.panes.get(id)));
  const g = tab.el.querySelector(".glyph");
  if (!g || g.dataset.state === (st || "")) return;
  g.dataset.state = st || "";
  g.classList.toggle("agent", !!st);
  g.innerHTML = st ? GLYPH[st] : "";
}

/** Show a pane wherever it is (other tab or workspace) and give it the keyboard. */
export function goToPane(pane) {
  if (!S.panes.has(pane.id)) return;
  if (S.activeTab !== pane.tab) activateTab(pane.tab);
  focusPane(pane.id);
}

let shownIds = "";

/** The folder new shells of a tab start in: its workspace's. */
const cwdOf = (tab) => (wsById(tab.ws) || {}).path;
/** Starts a pane's program in its workspace's folder with that workspace's accounts (`only` replaces some, for
 *  this pane: a usage chip of another account). */
const startIn = (pane, tab, only) => pane.start(cwdOf(tab), { ...accountsFor(wsById(tab.ws)), ...(only || {}) });

/** Tell Rust which panes are on screen (only those are sampled for CPU and memory). */
function reportVisible() {
  const ids = S.activeTab ? L.paneIds(S.activeTab.root) : [];
  const key = ids.join(",");
  if (key === shownIds) return;
  shownIds = key;
  send({ t: "visible-panes", ids });
}

export function focusPane(id) {
  const pane = S.panes.get(id);
  if (!pane) return;
  pane.tab.focus = id;
  markFocus(pane.tab);
  pane.focus();
  A.onSeen(pane);
  setTabTitle(pane.tab, pane.title || "");
  renderTabLogo(pane.tab);
  updateTitle();
  renderStatus();
  changed();
}

function markFocus(tab) {
  const ids = L.paneIds(tab.root);
  tab.body.classList.toggle("multi", ids.length > 1);
  for (const id of ids) S.panes.get(id).el.classList.toggle("focused", id === tab.focus);
}

export function closePane(id) {
  const pane = S.panes.get(id);
  if (!pane) return;
  const tab = pane.tab;
  send({ t: "kill", id });
  find.forget(pane);
  A.forget(pane);
  pane.dispose();
  S.panes.delete(id);
  const r = tab.root;
  const next = tab.focus === id ? L.neighbor(r, id, "left") ?? L.neighbor(r, id, "up") ?? L.neighbor(r, id, "right") ?? L.neighbor(r, id, "down") : tab.focus;
  tab.root = L.remove(tab.root, id);
  if (!tab.root) {
    removeTab(tab);
    return;
  }
  tab.focus = next ?? L.paneIds(tab.root)[0];
  layoutTab(tab);
  if (tab === S.activeTab) {
    focusPane(tab.focus);
    reportVisible();
  }
  changed();
}

export function splitFocused(dir, kind = "shell", only) {
  const tab = S.activeTab;
  if (!tab) return kind === "shell" ? undefined : newTab(kind, only);
  if (!roomForOne()) return;
  // The saved layout keeps at most this many panes per tab; more would not come back after a restart.
  if (L.paneIds(tab.root).length >= LIMITS.panes) {
    notice(null, `한 탭의 칸은 ${LIMITS.panes}개까지입니다`, "warn");
    return;
  }
  const pane = createPane(tab, undefined, kind);
  tab.root = L.split(tab.root, tab.focus, dir, pane.id);
  layoutTab(tab);
  startIn(pane, tab, only);
  focusPane(pane.id);
  reportVisible();
  changed();
  return pane;
}

// ---- layout -----------------------------------------------------------------------------------------

const pct = (v) => `${(v * 100).toFixed(4)}%`;

function layoutTab(tab) {
  for (const [id, r] of L.rects(tab.root)) {
    const s = S.panes.get(id).el.style;
    s.left = pct(r.x);
    s.top = pct(r.y);
    s.width = pct(r.w);
    s.height = pct(r.h);
  }
  // Same split structure (e.g. while a divider is dragged): move the existing dividers, so the one holding the
  // pointer capture stays. Otherwise rebuild them.
  const ds = L.dividers(tab.root);
  const old = [...tab.body.querySelectorAll(":scope > .divider")];
  const same = old.length === ds.length && old.every((e, i) => e._d.dir === ds[i].dir && e._d.path.join() === ds[i].path.join());
  if (same) old.forEach((e, i) => placeDivider(e, ds[i]));
  else {
    for (const e of old) e.remove();
    for (const d of ds) tab.body.appendChild(dividerEl(tab, d));
  }
  markFocus(tab);
}

function placeDivider(e, d) {
  e._d = d;
  if (d.dir === "row") Object.assign(e.style, { left: pct(d.x), top: pct(d.y), height: pct(d.h) });
  else Object.assign(e.style, { left: pct(d.x), top: pct(d.y), width: pct(d.w) });
}

function dividerEl(tab, d) {
  const e = document.createElement("div");
  e.className = `divider ${d.dir}`;
  placeDivider(e, d);
  e.addEventListener("pointerdown", (ev) => {
    if (ev.button !== 0) return;
    ev.preventDefault();
    e.setPointerCapture(ev.pointerId);
    e.classList.add("held");
    const body = tab.body.getBoundingClientRect();
    const move = (m) => {
      const d = e._d;
      const ratio =
        d.dir === "row"
          ? (m.clientX - body.left - d.box.x * body.width) / (d.box.w * body.width)
          : (m.clientY - body.top - d.box.y * body.height) / (d.box.h * body.height);
      tab.root = L.setRatio(tab.root, d.path, ratio);
      layoutTab(tab);
    };
    const up = () => {
      e.classList.remove("held");
      e.removeEventListener("pointermove", move);
      e.removeEventListener("pointerup", up);
      focusedPane(tab) && focusedPane(tab).focus();
      changed();
    };
    e.addEventListener("pointermove", move);
    e.addEventListener("pointerup", up);
  });
  return e;
}

// ---- tabs -------------------------------------------------------------------------------------------

/** A tab with its element and body, in workspace `ws`, not yet holding panes. */
function makeTab(ws) {
  const tab = { id: S.nextTabId++, ws, root: null, focus: null };
  tab.el = document.createElement("div");
  tab.el.className = "tab";
  tab.el.innerHTML =
    '<span class="glyph"></span><span class="tlogo"></span><span class="title"></span>' +
    `<button class="x" tabindex="-1" title="탭 닫기" aria-label="탭 닫기">${ICON.close()}</button>`;
  tab.body = document.createElement("div");
  tab.body.className = "tab-body";
  tabsEl.appendChild(tab.el);
  panesEl.appendChild(tab.body);
  tab.el.addEventListener("mousedown", (ev) => {
    if (ev.button !== 0 || ev.target.closest(".x") || ev.target.tagName === "INPUT") return;
    activateTab(tab);
    dragTab(tab, ev);
  });
  tab.el.querySelector(".title").addEventListener("dblclick", () => renameTab(tab));
  tab.el.addEventListener("auxclick", (ev) => ev.button === 1 && closeTab(tab));
  tab.el.querySelector(".x").addEventListener("click", () => closeTab(tab));
  S.tabs.push(tab);
  tab.el.hidden = ws !== S.activeWs;
  setTabTitle(tab, "PowerShell");
  return tab;
}

/** A new tab with one shell in the active workspace; returns the pane. */
/** A new tab running `kind` ("shell", "claude", "codex", "agy", "opencode") in the active workspace; returns the pane. */
export function newTab(kind = "shell", only) {
  if (window.__NOOK && window.__NOOK.smoke) send({ t: "log", msg: `newTab ${S.tabs.length} ${new Error().stack.replace(/\s+/g, " ").slice(0, 600)}` });
  if (wsTabs().length >= LIMITS.tabs) {
    notice(null, `한 작업 공간의 탭은 ${LIMITS.tabs}개까지입니다`, "warn");
    return null;
  }
  if (!roomForOne()) return null;
  const tab = makeTab(S.activeWs);
  const pane = createPane(tab, undefined, kind);
  tab.root = L.leaf(pane.id);
  tab.focus = pane.id;
  if (kind !== "shell") setTabTitle(tab, "");
  activateTab(tab);
  startIn(pane, tab, only);
  focusPane(pane.id);
  changed();
  return pane;
}

/** A saved tab (workspace-model `load` format) brought back with fresh shells; not activated. */
export function restoreTab(ws, saved) {
  const tab = makeTab(ws);
  const { root, panes } = instantiate(saved.layout, () => S.nextPaneId++);
  tab.root = root;
  tab.customTitle = saved.customTitle || null;
  const focus = panes.find((p) => p.key === saved.focusKey) || panes[0];
  tab.focus = focus.id;
  tab.savedId = saved.id;
  tab.body.hidden = true;
  for (const info of panes) {
    const pane = createPane(tab, info.id, info.kind);
    pane.setVisible(false);
    // An agent never starts by itself: it comes back as a card that starts it (or a shell) when asked.
    if (info.dormant) {
      pane.dormant = true;
      pane.title = info.title || "";
      showDormant(pane);
    }
  }
  layoutTab(tab);
  for (const id of L.paneIds(root)) {
    const p = S.panes.get(id);
    if (!p.dormant) startIn(p, tab);
  }
  setTabTitle(tab);
  renderTabLogo(tab);
  return tab;
}

/** The card over a restored agent pane: start it again, open a shell instead, or close. */
function showDormant(pane) {
  const card = document.createElement("div");
  card.className = "dormant";
  const label = A.AGENT_LABEL[pane.kind] || "";
  const note = pane.title && pane.title !== label && !/\.exe"?$/i.test(pane.title) ? pane.title : cwdOf(pane.tab) || "";
  card.innerHTML =
    `<div class="dormant-card">${logo(pane.kind, 28)}<b>${esc(label)}</b><span class="dim">${esc(note)}</span>` +
    `<div class="dormant-buttons"><button class="primary" data-a="start">새로 시작</button><button data-a="shell">셸로 열기</button>` +
    `<button class="ib" data-a="close" aria-label="칸 닫기">${ICON.close()}</button></div></div>`;
  card.addEventListener("click", (ev) => {
    const b = ev.target.closest("button");
    if (!b) return;
    if (b.dataset.a === "close") return closePane(pane.id);
    wake(pane, b.dataset.a === "start" ? pane.kind : "shell");
  });
  pane.el.querySelector(".tile").appendChild(card);
}

/** Starts a dormant pane as `kind`. */
export function wake(pane, kind) {
  if (!pane.dormant || !roomForOne()) return;
  pane.dormant = false;
  const card = pane.el.querySelector(".dormant");
  if (card) card.remove();
  pane.kind = kind;
  A.attach(pane);
  startIn(pane, pane.tab);
  renderHead(pane);
  renderTabLogo(pane.tab);
  setTabTitle(pane.tab, "");
  focusPane(pane.id);
  reportVisible();
  changed();
}

/** Show only the active workspace's tabs in the strip; the home screen when no tab is in front. */
export function syncStrip() {
  let shown = 0;
  for (const t of S.tabs) {
    t.el.hidden = t.ws !== S.activeWs;
    if (!t.el.hidden) shown++;
  }
  const empty = document.getElementById("empty");
  const none = !S.activeTab || S.activeTab.ws !== S.activeWs;
  if (empty) empty.hidden = !none;
  homeTabEl.classList.toggle("active", none);
  homeTabEl.nextElementSibling.hidden = shown === 0;
  if (S.hooks.homeVis) S.hooks.homeVis(none);
}

/** The home screen (no tab in front): at start with nothing saved, after the last tab, or from the home button.
 *  Tabs keep running behind it. */
export function showEmpty() {
  closeMenu();
  find.close();
  for (const t of S.tabs) {
    t.body.hidden = true;
    t.el.classList.remove("active");
  }
  for (const p of S.panes.values()) p.setVisible(false);
  S.activeTab = null;
  syncStrip();
  reportVisible();
  updateTitle();
  renderStatus();
  sideChanged();
  if (S.hooks.home) S.hooks.home();
}

/** Every agent picture again (the theme switched between characters and logos). */
export function redrawLogos() {
  for (const t of S.tabs) {
    const box = t.el.querySelector(".tlogo");
    if (box) box.dataset.kind = "";
    renderTabLogo(t);
  }
  for (const p of S.panes.values()) {
    renderHead(p);
    const img = p.dormant && p.el.querySelector(".dormant-card");
    if (img && img.firstElementChild) img.firstElementChild.outerHTML = logo(p.kind, 28);
  }
}

/** The focused pane's logo in the tab (an agent's mark, or the terminal icon). */
function renderTabLogo(tab) {
  const pane = S.panes.get(tab.focus);
  const kind = (pane && pane.kind) || "shell";
  const box = tab.el.querySelector(".tlogo");
  if (box.dataset.kind !== kind) {
    box.dataset.kind = kind;
    box.innerHTML = logo(pane && pane.kind);
  }
}

/** The shell's title (OSC 0/2); a name the user gave the tab wins over it. */
export function setTabTitle(tab, text) {
  if (text !== undefined && text !== tab.autoTitle) {
    tab.autoTitle = text;
    sideChanged();
  }
  const auto = tab.autoTitle || "";
  const focused = S.panes.get(tab.focus);
  const short = shortTitle(auto, focused && focused.kind);
  const shown = tab.customTitle || short;
  const title = tab.el.querySelector(".title");
  if (title && title.textContent !== shown) {
    title.textContent = shown;
    titleChanged();
  }
  tab.el.title = tab.customTitle ? `${tab.customTitle} — ${auto || short}` : auto || short;
  tab.titleText = tab.customTitle || auto || short;
  if (tab === S.activeTab) updateTitle();
}

/** Double-click a tab's title: type a name (empty goes back to the shell's title). */
function renameTab(tab) {
  const title = tab.el.querySelector(".title");
  if (!title) return;
  const input = document.createElement("input");
  input.className = "tab-rename";
  input.value = tab.customTitle || title.textContent;
  input.spellcheck = false;
  title.replaceWith(input);
  input.focus();
  input.select();
  let finished = false;
  const finish = (save) => {
    if (finished) return;
    finished = true;
    if (save) tab.customTitle = input.value.trim() || null;
    input.replaceWith(title);
    setTabTitle(tab);
    if (focusedPane()) focusedPane().focus();
    changed();
  };
  input.addEventListener("keydown", (ev) => {
    if (ev.isComposing || ev.keyCode === 229) return;
    if (ev.key === "Enter") finish(true);
    else if (ev.key === "Escape") finish(false);
    else return;
    ev.preventDefault();
    ev.stopPropagation();
  });
  input.addEventListener("blur", () => finish(true));
  input.addEventListener("mousedown", (ev) => ev.stopPropagation());
}

/** Drag a tab sideways to reorder (a click without movement just selects it). */
function dragTab(tab, down) {
  const startX = down.clientX;
  let dragging = false;
  const move = (m) => {
    // The button came up somewhere nook did not see (focus went elsewhere), or the tab closed meanwhile.
    if (!(m.buttons & 1) || !S.tabs.includes(tab)) {
      up();
      return;
    }
    if (!dragging && Math.abs(m.clientX - startX) < 6) return;
    dragging = true;
    tab.el.classList.add("dragging");
    // Only this workspace's tabs are in the strip; the others keep their order.
    const others = wsTabs(tab.ws).filter((t) => t !== tab);
    let i = others.findIndex((t) => {
      const r = t.el.getBoundingClientRect();
      return m.clientX < r.left + r.width / 2;
    });
    if (i < 0) i = others.length;
    const before = others[i];
    const ref = before ? before.el : others.length ? others[others.length - 1].el.nextSibling : null;
    if (tab.el.nextSibling !== ref && tab.el !== ref) tabsEl.insertBefore(tab.el, ref);
    const rest = S.tabs.filter((t) => t.ws !== tab.ws);
    S.tabs.splice(0, S.tabs.length, ...others.slice(0, i), tab, ...others.slice(i), ...rest);
  };
  const up = () => {
    document.removeEventListener("mousemove", move, true);
    document.removeEventListener("mouseup", up, true);
    window.removeEventListener("blur", up);
    tab.el.classList.remove("dragging");
    if (focusedPane()) focusedPane().focus();
    if (dragging) changed();
  };
  document.addEventListener("mousemove", move, true);
  document.addEventListener("mouseup", up, true);
  window.addEventListener("blur", up);
}

export function activateTab(tab) {
  if (!tab) return;
  closeMenu();
  if (find.pane && find.pane.tab !== tab) find.close();
  for (const t of S.tabs) {
    t.el.classList.toggle("active", t === tab);
    t.body.hidden = t !== tab;
  }
  S.activeTab = tab;
  S.activeWs = tab.ws;
  const ws = wsById(tab.ws);
  if (ws) ws.activeTab = tab.id;
  syncStrip();
  tab.el.classList.remove("unread", "bell");
  tab.el.scrollIntoView({ block: "nearest", inline: "nearest" });
  updateStrip();
  // Only the visible tab's panes keep a WebGL context (Chromium allows few per page); the others draw nothing.
  for (const p of S.panes.values()) p.setVisible(p.tab === tab);
  S.mru = [tab.id, ...S.mru.filter((id) => id !== tab.id)];
  layoutTab(tab);
  focusPane(tab.focus);
  reportVisible();
  changed();
}

function disposeTabPanes(tab) {
  for (const id of L.paneIds(tab.root)) {
    const p = S.panes.get(id);
    send({ t: "kill", id });
    if (!p) continue;
    find.forget(p);
    A.forget(p);
    p.dispose();
    S.panes.delete(id);
  }
}

export async function closeTab(tab) {
  const ids = L.paneIds(tab.root);
  if (ids.length > 1 && !(await confirmBox(`칸 ${ids.length}개가 있는 탭을 닫을까요?`, null, "닫기"))) {
    focusedPane() && focusedPane().focus();
    return;
  }
  // Panes may have closed (shell exited) or the tab may be gone while the question was open.
  if (!S.tabs.includes(tab)) return;
  disposeTabPanes(tab);
  removeTab(tab);
}

/** Close a tab without asking (smoke tests). */
export function removeTabNow(tab) {
  disposeTabPanes(tab);
  removeTab(tab);
}

/** Drop a tab and its shells without choosing another tab or closing the window (starting over). */
export function discardTab(tab) {
  disposeTabPanes(tab);
  const i = S.tabs.indexOf(tab);
  if (i >= 0) S.tabs.splice(i, 1);
  tab.el.remove();
  tab.body.remove();
  S.mru = S.mru.filter((id) => id !== tab.id);
  if (S.activeTab === tab) S.activeTab = null;
}

function removeTab(tab) {
  const all = wsTabs(tab.ws);
  const i = all.indexOf(tab);
  if (i < 0) return;
  S.tabs.splice(S.tabs.indexOf(tab), 1);
  tab.el.remove();
  tab.body.remove();
  S.mru = S.mru.filter((id) => id !== tab.id);
  const left = wsTabs(tab.ws);
  // The last tab of a workspace (or of all) leaves the home screen; the window closes only from its × / Alt+F4.
  if (tab === S.activeTab) {
    if (left.length) activateTab(left.find((t) => t.id === S.mru.find((id) => left.some((l) => l.id === id))) || left[Math.max(0, i - 1)]);
    else showEmpty();
  } else syncStrip();
  changed();
}

export function finishExit(pane) {
  if (pane.ended || !S.panes.has(pane.id)) return;
  A.onExit(pane);
  const rule = (S.config.terminal || {}).close_on_exit || "success";
  if (rule === "always" || (rule === "success" && pane.exitCode === 0)) closePane(pane.id);
  else {
    pane.exited(pane.exitCode);
    pane.tab.el.classList.add("ended");
    pane.stat = null;
    renderHead(pane);
  }
}

export function updateTitle() {
  const ws = wsById(S.activeWs);
  send({ t: "title", text: S.activeTab ? S.activeTab.titleText || "" : ws ? ws.name : "mine" });
}

export async function closeWindow() {
  const n = S.panes.size;
  if (n > 1 && !(await confirmBox(`탭 ${S.tabs.length}개, 칸 ${n}개를 모두 닫을까요?`, null, "모두 닫기"))) {
    // Answered "no": the next Alt+F4 asks again instead of closing without asking.
    send({ t: "close-cancelled" });
    focusedPane() && focusedPane().focus();
    return;
  }
  if (S.hooks.beforeClose) S.hooks.beforeClose();
  send({ t: "win", op: "close" });
}

// ---- actions ----------------------------------------------------------------------------------------

export function run(action) {
  const pane = focusedPane();
  const tabs = wsTabs();
  const idx = tabs.indexOf(S.activeTab);
  switch (action) {
    case "new-tab": return newTab();
    case "new-claude": return newTab("claude");
    case "new-codex": return newTab("codex");
    case "new-agy": return newTab("agy");
    case "new-opencode": return newTab("opencode");
    case "split-claude": return splitFocused("row", "claude");
    case "split-codex": return splitFocused("row", "codex");
    case "split-agy": return splitFocused("row", "agy");
    case "split-opencode": return splitFocused("row", "opencode");
    case "close-pane": return pane && closePane(pane.id);
    // From the home screen (no tab in front) the first / last tab; the 홈 tab is not in the cycle.
    case "next-tab": return tabs.length && activateTab(tabs[idx < 0 ? 0 : (idx + 1) % tabs.length]);
    case "prev-tab": return tabs.length && activateTab(tabs[idx < 0 ? tabs.length - 1 : (idx - 1 + tabs.length) % tabs.length]);
    case "split-right": return splitFocused("row");
    case "split-down": return splitFocused("col");
    case "copy": return pane && pane.copy();
    case "paste": return pane && pane.paste();
    case "find": return pane && find.open(pane);
    case "scroll-page-up": return pane && pane.term.scrollPages(-1);
    case "scroll-page-down": return pane && pane.term.scrollPages(1);
    case "scroll-top": return pane && pane.term.scrollToTop();
    case "scroll-bottom": return pane && pane.term.scrollToBottom();
    case "font-bigger": return setFont(S.fontDelta + 1);
    case "font-smaller": return setFont(S.fontDelta - 1);
    case "font-reset": return setFont(0);
    case "reset-terminal": return pane && pane.reset();
    case "shortcuts": return openSettings("keys");
    case "settings": return openSettings();
    case "settings-file": return send({ t: "open-settings" });
    case "palette": return openPalette("cmd");
    case "search": return openPalette("all");
    case "add-workspace": return S.hooks.addWs && S.hooks.addWs();
    case "toggle-sidebar": return S.hooks.toggleSidebar && S.hooks.toggleSidebar();
    case "toggle-status-bar": return toggleStatusBar();
    case "toggle-chat": return toggleChat();
    case "toggle-pipeline": return togglePipeline();
    case "home": return showEmpty();
    case "theme": return toggleThemePanel();
  }
  const m = /^tab-(\d)$/.exec(action);
  if (m) {
    const n = Number(m[1]);
    return activateTab(n === 9 ? tabs[tabs.length - 1] : tabs[n - 1]);
  }
  const dir = /^(focus|resize)-(left|right|up|down)$/.exec(action);
  const tab = S.activeTab;
  if (dir && tab) {
    if (dir[1] === "focus") {
      const id = L.neighbor(tab.root, tab.focus, dir[2]);
      if (id) focusPane(id);
    } else {
      tab.root = L.resize(tab.root, tab.focus, dir[2], 0.04);
      layoutTab(tab);
      changed();
    }
  }
}

export function setFont(delta) {
  const base = (S.config.terminal || {}).font_size || 14;
  S.fontDelta = Math.max(6 - base, Math.min(48 - base, delta));
  for (const p of S.panes.values()) p.applyOptions(termOptions());
}

function paneMenu(pane, x, y) {
  const k = (a) => keyLabel(a);
  showMenu(x, y, [
    { label: "복사", keys: k("copy"), disabled: !pane.term.hasSelection(), run: () => pane.copy() },
    { label: "붙여넣기", keys: k("paste"), run: () => pane.paste() },
    { label: "찾기", keys: k("find"), run: () => find.open(pane) },
    "-",
    { label: "오른쪽으로 분할", keys: k("split-right"), run: () => splitFocused("row") },
    { label: "아래로 분할", keys: k("split-down"), run: () => splitFocused("col") },
    "-",
    { label: "최근 출력 복사", run: () => send({ t: "copy", text: pane.recentText(200) }) },
    { label: "터미널 초기화", keys: k("reset-terminal"), run: () => pane.reset() },
    "-",
    { label: "칸 닫기", keys: k("close-pane"), run: () => closePane(pane.id) },
  ], () => focusedPane() && focusedPane().focus());
}

/** Tab strip: wheel scrolls sideways when tabs do not fit. */
/** "▾ N": the tabs scrolled out of sight, to pick one. */
export function showHiddenTabs(anchor) {
  const r = anchor.getBoundingClientRect();
  const items = hiddenTabs()
    .map((el) => S.tabs.find((t) => t.el === el))
    .filter(Boolean)
    // A tab can close while the list is open (its shell ended): then its row does nothing.
    .map((t) => ({ label: t.titleText || "탭", run: () => S.tabs.includes(t) && activateTab(t) }));
  if (items.length) showMenu(r.left, r.bottom + 4, items);
}

export function initTabStrip() {
  homeTabEl.innerHTML = `${ICON.home(14)}<span class="title">홈</span>`;
  homeTabEl.addEventListener("mousedown", (ev) => ev.button === 0 && showEmpty());
  tabsEl.addEventListener(
    "wheel",
    (ev) => {
      if (tabsEl.scrollWidth <= tabsEl.clientWidth) return;
      tabsEl.scrollLeft += ev.deltaY || ev.deltaX;
      ev.preventDefault();
    },
    { passive: false },
  );
}
