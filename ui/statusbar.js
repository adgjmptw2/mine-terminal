// The status bar (expanded layout): the focused pane's accounts (a button that opens the account menu), each
// agent's usage as a bar with % and time to reset, the API-key warning and the ConPTY in use. Also the usage chips
// at the right end of the tab strip (ring + %, a card with both windows on hover), and the usage-limit resets:
// GPT's from Codex (count, use one), Claude's through its own /limit-reset in a new tab.
import { NOOK, send } from "./ipc.js";
import { S, esc, focusedPane, keyLabel, wsById, wsTabs, changed } from "./state.js";
import { paneIds } from "./layout.js";
import { logo, characters, hasCharacter } from "./icons.js";
import { confirmBox, promptBox, showMenu } from "./overlays.js";
import { notice } from "./toasts.js";
import { classify } from "./agent-state.js";
import { creditText, outcomeText } from "./resets.js";
import { updateStrip } from "./titlebar.js";

const VENDORS = [
  ["claude", "Claude"],
  ["codex", "Codex"],
];

const displayName = (name) => (name === "default" ? "기본" : name);
/** Codex's last read of `name`'s GPT resets. */
const resetOf = (name) => S.resets.find((r) => r.vendor === "codex" && r.name === name);
/** The Codex account whose reset is being used. */
let usingReset = null;
const acctBtn = () => document.getElementById("acct-btn");
const shownWarnings = new Set();
let newTabFn = () => {};

/** panes.js hands over newTab (the account menu's "open a tab with these accounts"). */
export function setNewTab(fn) {
  newTabFn = fn;
}

/** `name` if `vendor` has such an account, else its default one (or the first listed), or null. */
function listed(vendor, name) {
  const list = S.accounts.list.filter((a) => a.vendor === vendor);
  const found = list.find((a) => a.name === name) || list.find((a) => a.is_default) || list[0];
  return found ? found.name : null;
}

/** The last account picked for `vendor` anywhere (Rust keeps it): what a new workspace starts with. */
const lastPick = (vendor) => listed(vendor, S.accounts.selected && S.accounts.selected[vendor]);

/** The account new tabs of `vendor` use in workspace `ws` (the active one by default). */
export function selectedName(vendor, ws = wsById(S.activeWs)) {
  return ws && ws.accounts ? listed(vendor, ws.accounts[vendor]) : lastPick(vendor);
}

/** What a workspace without accounts of its own (new, or saved before they were per workspace) starts with. */
export const startingAccounts = () => ({ claude: lastPick("claude"), codex: lastPick("codex") });

/** The accounts a pane started in workspace `ws` gets. */
export const accountsFor = (ws) => ({ claude: selectedName("claude", ws), codex: selectedName("codex", ws) });

/** The account new tabs of `vendor` use in the active workspace; also the next new workspace's. */
export function selectAccount(vendor, name) {
  const ws = wsById(S.activeWs);
  if (ws) ws.accounts = { ...(ws.accounts || startingAccounts()), [vendor]: name };
  // Rust's answer then carries no change (which accountsArrived would give to whatever workspace is active by then).
  S.accounts.selected = { ...(S.accounts.selected || {}), [vendor]: name };
  followPick(S.activeWs, vendor, name);
  send({ t: "select-account", vendor, name, ws: S.activeWs });
  renderStatus();
  changed();
}

/** Open PowerShell tabs of workspace `wsId` take a pick at their next claude/codex (user 12/11): they show it too. */
function followPick(wsId, vendor, name) {
  for (const t of wsTabs(wsId)) {
    for (const id of paneIds(t.root)) {
      const p = S.panes.get(id);
      if (p && p.follows && p.accounts) {
        p.accounts = { ...p.accounts, [vendor]: name };
        if (S.hooks.paneHead) S.hooks.paneHead(p);
      }
    }
  }
}

/** Adds an account from the workspace in front: Rust selects it and gives it to that workspace's open tabs. */
export function sendAddAccount(vendor, name) {
  S.addingFor = S.activeWs;
  send({ t: "add-account", vendor, name, ws: S.activeWs });
}

/** Rust's account list came: a pick made outside the menus (a new account, a test) goes to the workspace it was made
 *  in (the one an account was added from), else the active one. Nothing is sent back: Rust already has it. */
export function accountsArrived(m) {
  const before = S.accounts.selected || {};
  S.accounts = m;
  const ws = wsById(S.addingFor || S.activeWs);
  S.addingFor = null;
  for (const v of ["claude", "codex"]) {
    const now = (m.selected || {})[v];
    if (ws && now && now !== before[v] && (!ws.accounts || ws.accounts[v] !== now)) {
      ws.accounts = { ...(ws.accounts || startingAccounts()), [v]: now };
      followPick(ws.id, v, now);
      changed();
    }
  }
}

/** " · Claude 회사" for a workspace's accounts that are not the default ones (tooltips). */
export function accountsNote(ws) {
  return VENDORS.map(([v, label]) => [label, selectedName(v, ws)])
    .filter(([, n]) => n && n !== "default")
    .map(([label, n]) => ` · ${label} ${n}`)
    .join("");
}

/** Minutes until `iso` as "2시간 10분" / "4일 6시간" / "35분", or "". */
function timeLeft(iso) {
  const t = Date.parse(iso || "");
  if (!t) return "";
  const mins = Math.max(0, Math.round((t - Date.now()) / 60000));
  if (mins >= 1440) return `${Math.floor(mins / 1440)}일 ${Math.floor((mins % 1440) / 60)}시간`;
  if (mins >= 60) return `${Math.floor(mins / 60)}시간 ${mins % 60}분`;
  return `${mins}분`;
}

/** "초기화 14:30 (2시간 5분 후)" for a reset time, or "". */
function resetHint(iso) {
  const t = Date.parse(iso || "");
  if (!t) return "";
  const d = new Date(t);
  const day = d.toDateString() === new Date().toDateString() ? "" : `${d.getMonth() + 1}/${d.getDate()} `;
  return `초기화 ${day}${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")} (${timeLeft(iso)} 후)`;
}

const level = (pct) => (pct >= 85 ? "hot" : pct >= 60 ? "warm" : "");

// ---- whether the bar is on screen ----------------------------------------------------------------------------

/** The setting: "expanded" (only with the wide sidebar), "always" or "never". */
const barMode = () => (S.config.terminal || {}).status_bar || "expanded";
/** Whether the bottom bar is on screen in the current layout. */
export const statusBarShown = () => barMode() === "always" || (barMode() === "expanded" && !!S.sidebarExpanded);

/** Shows or hides the bar per the setting (CSS), and moves the API-key ⚠ onto the usage chips while it is hidden. */
export function applyStatusBar() {
  document.body.dataset.statusBar = barMode();
  renderStripUsage();
}

/** The palette's toggle: shows the bar if hidden in this layout, hides it if shown. */
export function toggleStatusBar() {
  const wide = !!S.sidebarExpanded;
  const next = statusBarShown() ? (wide ? "never" : "expanded") : wide ? "expanded" : "always";
  S.config.terminal = { ...(S.config.terminal || {}), status_bar: next };
  send({ t: "save-settings", section: "terminal", values: { status_bar: next } });
  applyStatusBar();
}

/** API-key variables that make `vendor` ignore its folder login. */
const KEY_VARS = { claude: ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"], codex: ["OPENAI_API_KEY"] };
const keysFor = (vendor) => (S.accounts.overriding || []).filter((k) => (KEY_VARS[vendor] || []).includes(String(k).toUpperCase()));
const keyText = (keys) => `${keys.join(", ")}가 있어 계정 폴더 로그인 대신 그 키가 쓰입니다`;

/** One agent's usage: logo, a bar for the 5-hour window, "64% · 2시간 10분", then the weekly window. */
function usageItem(vendor, name, label) {
  const u = S.usage.find((x) => x.vendor === vendor && x.name === name);
  if (!u || !u.windows) return null;
  const five = u.windows.five_hour;
  const week = u.windows.weekly;
  const main = five || week;
  if (!main) return null;
  const pct = Math.round(main.pct);
  const parts = [logo(vendor, 13)];
  parts.push(`<span class="ubar ${level(pct)}"><span style="width:${Math.min(100, pct)}%"></span></span>`);
  const left = timeLeft(main.resets_at);
  parts.push(`<span class="${level(pct)}${main.stale ? " stale" : ""}" title="${esc(resetHint(main.resets_at))}">${five ? "" : "주간 "}${pct}%${left ? ` · ${left}` : ""}</span>`);
  if (five && week) {
    const wp = Math.round(week.pct);
    parts.push(`<span class="dim ${level(wp)}${week.stale ? " stale" : ""}" title="${esc(resetHint(week.resets_at))}">주간 ${wp}%</span>`);
  }
  const r = vendor === "codex" && resetOf(name);
  if (r && r.count > 0) parts.push(`<span class="dim" title="${esc(creditText(r))}">초기화권 ${r.count}</span>`);
  return `<span class="uitem">${parts.join("")}</span>`;
}

/** The focused pane's accounts (what it was started with) and their usage. */
export function renderStatus() {
  const btn = acctBtn();
  if (!btn) return;
  const pane = focusedPane();
  const acc = (pane && pane.accounts) || { claude: selectedName("claude"), codex: selectedName("codex") };
  let text = VENDORS.map(([v, label]) => `${label} ${displayName(acc[v] || "default")}`).join(" · ");
  // When new tabs would open with other accounts than this pane has, say so.
  const next = VENDORS.filter(([v]) => selectedName(v) && selectedName(v) !== acc[v]);
  if (next.length) text += ` → 새 탭 ${next.map(([v, label]) => `${label} ${displayName(selectedName(v))}`).join(" · ")}`;
  btn.textContent = text;
  const items = [];
  for (const [v, label] of [...VENDORS, ["agy", "agy"], ["opencode", "OpenCode"]]) {
    const name = v === "agy" || v === "opencode" ? v : acc[v];
    const html = name && usageItem(v, name, label);
    if (html) items.push(html);
  }
  document.getElementById("usage").innerHTML = items.join("");
  const keyWarn = document.getElementById("key-warn");
  const keys = S.accounts.overriding || [];
  keyWarn.hidden = keys.length === 0;
  keyWarn.title = keys.length ? keyText(keys) : "";
  const cp = document.getElementById("conpty");
  cp.textContent = NOOK.conptyVersion ? `ConPTY ${NOOK.conptyVersion}` : "내장 ConPTY";
  renderStripUsage();
}

// ---- usage chips in the tab strip ----------------------------------------------------------------------------

const STRIP = [
  ["claude", "Claude"],
  ["codex", "Codex"],
  ["agy", "agy"],
  ["opencode", "OpenCode"],
];
/** Tools with one login per machine: their usage entry is named after the tool. */
const single = (vendor) => vendor === "agy" || vendor === "opencode";
const RING = 50.27; // 2πr, r = 8
let stripAct = {};
let lastStrip = "";
let card = null;
let stripWired = false;
/** The chips drawn as one (the title strip is short of room, ui/titlebar.js), and its open list. */
let merged = false;
let list = null;

/** An account's usage windows (agy and OpenCode have one, named after the tool), or null. */
function usageOf(vendor, name) {
  const u = name && S.usage.find((x) => x.vendor === vendor && x.name === name);
  return u && u.windows ? { five: u.windows.five_hour, week: u.windows.weekly, month: u.windows.monthly } : null;
}

/** Why OpenCode shows no numbers, or "". */
function opencodeNote() {
  if (!NOOK.opencodeKey) return "사용량은 OPENCODE_API_KEY가 있을 때 보입니다";
  const u = S.usage.find((x) => x.vendor === "opencode");
  return u && u.error ? `사용량을 못 읽음: ${u.error}` : "";
}

/** The chips: every Claude and Codex account (in the list's order, numbered when a tool has more than one),
 *  then agy and OpenCode. */
function stripEntries() {
  const out = [];
  for (const [vendor, label] of VENDORS) {
    const names = S.accounts.list.filter((a) => a.vendor === vendor).map((a) => a.name);
    if (!names.length) names.push(null);
    const picked = selectedName(vendor);
    names.forEach((name, i) => out.push({ vendor, label, name, num: names.length > 1 ? i + 1 : 0, picked: names.length > 1 && name === picked }));
  }
  out.push({ vendor: "agy", label: "agy", name: "agy", num: 0, picked: false });
  out.push({ vendor: "opencode", label: "OpenCode", name: "opencode", num: 0, picked: false });
  return out;
}

/** One account: the 5-hour % with the weekly % under it, each coloured by how full it is, and a ring filled to
 *  whichever is fuller (the one that stops work first). With more than one account of a tool, its number on the
 *  picture (the name is in the card). */
/** The fuller of an account's windows (what the ring shows), or null without numbers. */
function ringOf({ vendor, name }) {
  const u = usageOf(vendor, name);
  const main = u && (u.five || u.week);
  if (!main) return null;
  const wk = u.five && u.week ? Math.round(u.week.pct) : null;
  return Math.max(Math.round(main.pct), wk ?? 0);
}

/** All the chips as one: the fullest one's ring and picture, and how many there are. Pressing it lists them. */
function mergedChip(entries) {
  let top = entries[0];
  for (const e of entries) if ((ringOf(e) ?? -1) > (ringOf(top) ?? -1)) top = e;
  const ring = ringOf(top);
  const dash = ring === null ? 0 : (Math.min(100, ring) / 100) * RING;
  const warn = !statusBarShown() && entries.some((e) => keysFor(e.vendor).length);
  const aria = `사용량 ${entries.length}개` + (ring === null ? "" : ` · 가장 찬 것 ${top.label}${top.num ? ` ${top.num}` : ""} ${ring}%`);
  return (
    `<button class="uchip merged ${ring === null ? "none" : level(ring)}" data-merged="1" tabindex="-1" aria-label="${esc(aria)}" title="${esc(aria)}">` +
    (warn ? `<span class="uwarn" aria-hidden="true">⚠</span>` : "") +
    `<span class="uring"><svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true"><circle cx="10" cy="10" r="8" class="bg"></circle>` +
    (dash > 0 ? `<circle cx="10" cy="10" r="8" class="fg" stroke-dasharray="${dash.toFixed(1)} ${RING}"></circle>` : "") +
    `</svg>${hasCharacter(top.vendor) ? logo(top.vendor, 14) : logo(top.vendor, 11)}${top.num ? `<span class="unum">${top.num}</span>` : ""}</span>` +
    `<span class="ucount">${entries.length}</span></button>`
  );
}

/** Draw the chips as one (true) or each (false). */
export function setStripMerged(on) {
  if (merged === on) return;
  merged = on;
  closeList();
  // A chip's card would outlive its chip.
  hideUsageCard();
  lastStrip = "";
  renderStripUsage();
}

function closeList() {
  if (!list) return;
  list.remove();
  list = null;
  document.removeEventListener("mousedown", listAway, true);
  document.removeEventListener("keydown", listAway, true);
  window.removeEventListener("blur", closeList);
  window.removeEventListener("resize", closeList);
}

function listAway(ev) {
  if (ev.type === "keydown" && ev.key !== "Escape") return;
  if (ev.type === "mousedown" && (list.contains(ev.target) || ev.target.closest(".uchip.merged"))) return;
  if (ev.type === "keydown") {
    ev.preventDefault();
    ev.stopPropagation();
  }
  closeList();
}

/** The merged chip's list: every chip in full, under it; pressing one does what pressing that chip does. */
function toggleList(btn) {
  if (list) return closeList();
  hideUsageCard();
  list = document.createElement("div");
  list.className = "hover-card ulist";
  list.setAttribute("role", "menu");
  list.innerHTML = list.dataset.html = stripEntries().map(chip).join("");
  list.addEventListener("click", (ev) => {
    const b = ev.target.closest(".uchip");
    if (!b) return;
    closeList();
    launchFrom(b, ev);
  });
  list.addEventListener("contextmenu", (ev) => {
    ev.preventDefault();
    const b = ev.target.closest(".uchip");
    if (!b || single(b.dataset.vendor)) return;
    closeList();
    accountMenu(b.dataset.vendor, btn);
  });
  document.body.appendChild(list);
  const r = btn.getBoundingClientRect();
  const w = list.getBoundingClientRect().width;
  list.style.top = `${r.bottom + 6}px`;
  list.style.left = `${Math.max(8, Math.min(innerWidth - w - 8, r.right - w))}px`;
  // Many accounts in a short window: the list scrolls instead of running off the bottom.
  list.style.maxHeight = `${Math.max(80, innerHeight - r.bottom - 14)}px`;
  document.addEventListener("mousedown", listAway, true);
  document.addEventListener("keydown", listAway, true);
  window.addEventListener("blur", closeList);
  // Its height was fitted to the window: a resize closes it.
  window.addEventListener("resize", closeList);
}

/** A chip pressed: a new tab of its tool with that chip's account (for this tab only; the workspace's pick stays). */
function launchFrom(b, ev) {
  const v = b.dataset.vendor;
  stripAct.launch(v, ev.shiftKey, !single(v) && b.dataset.name ? { [v]: b.dataset.name } : undefined);
}

function chip({ vendor, label, name, num, picked }) {
  const u = usageOf(vendor, name);
  const main = u && (u.five || u.week);
  const pct = main ? Math.round(main.pct) : null;
  const wk = u && u.five && u.week ? Math.round(u.week.pct) : null;
  const ring = pct === null ? null : Math.max(pct, wk ?? 0);
  const dash = ring === null ? 0 : (Math.min(100, ring) / 100) * RING;
  const keys = statusBarShown() ? [] : keysFor(vendor);
  const who = num ? ` ${num} ${displayName(name)}` : "";
  const aria =
    (pct === null ? `${label}${who} 사용량 없음` : `${label}${who} ${u.five ? "5시간" : "주간"} ${pct}%`) +
    (wk !== null ? ` · 주간 ${wk}%` : "") +
    (keys.length ? ` · ${keyText(keys)}` : "");
  const first = pct === null ? "–" : `${u.five ? "" : "주 "}${pct}%`;
  return (
    `<button class="uchip ${ring === null ? "none" : level(ring)}${picked ? " picked" : ""}" data-vendor="${vendor}"${name ? ` data-name="${esc(name)}"` : ""} tabindex="-1" aria-label="${esc(aria)}">` +
    (keys.length ? `<span class="uwarn" aria-hidden="true">⚠</span>` : "") +
    `<span class="uring"><svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true"><circle cx="10" cy="10" r="8" class="bg"></circle>` +
    (dash > 0 ? `<circle cx="10" cy="10" r="8" class="fg" stroke-dasharray="${dash.toFixed(1)} ${RING}"></circle>` : "") +
    `</svg>${hasCharacter(vendor) ? logo(vendor, 14) : logo(vendor, 11)}${num ? `<span class="unum">${num}</span>` : ""}</span>` +
    `<span class="utext"><span class="uline"><span class="upct ${pct === null ? "" : level(pct)}">${first}</span></span>` +
    (wk !== null ? `<span class="uweek ${level(wk)}">주 ${wk}%</span>` : "") +
    `</span></button>`
  );
}

/** Redraw the chips when what they show changed (usage comes about once a minute). */
export function renderStripUsage() {
  const el = document.getElementById("strip-usage");
  if (!el) return;
  const entries = stripEntries();
  // An open list shows the numbers as they are now (the merged chip itself may not change); only when they changed,
  // so a row being pressed is not replaced under the mouse.
  if (list) {
    const rows = entries.map(chip).join("");
    if (rows !== list.dataset.html) {
      list.innerHTML = rows;
      list.dataset.html = rows;
    }
  }
  const html = merged && entries.length > 1 ? mergedChip(entries) : entries.map(chip).join("");
  if (html === lastStrip) return;
  lastStrip = html;
  el.innerHTML = html;
  el.dataset.count = String(entries.length);
  updateStrip();
}

function cardBar(label, w) {
  if (!w) return "";
  const pct = Math.round(w.pct);
  const left = timeLeft(w.resets_at);
  return (
    `<span>${label}</span><span class="ubar ${level(pct)}"><span style="width:${Math.min(100, pct)}%"></span></span>` +
    `<span class="${level(pct)}${w.stale ? " stale" : ""}">${pct}%${left ? ` · ${esc(left)}` : ""}</span>`
  );
}

function showCard(btn) {
  hideUsageCard();
  const vendor = btn.dataset.vendor;
  const label = STRIP.find((v) => v[0] === vendor)[1];
  const sel = single(vendor) ? null : btn.dataset.name || null;
  const u = usageOf(vendor, single(vendor) ? vendor : sel);
  const acct = single(vendor) ? "" : `<span class="chip acct">${esc(sel && sel !== "default" ? sel : "기본")}</span>`;
  const rows = u ? cardBar("5시간", u.five) + cardBar("주간", u.week) + cardBar("월간", u.month) : "";
  const note = vendor === "opencode" ? opencodeNote() : "";
  const credit = vendor === "codex" ? creditText(resetOf(sel)) : "";
  // A fresh count when the card is looked at (Rust reads at most once a minute).
  if (vendor === "codex") send({ t: "resets-refresh" });
  card = document.createElement("div");
  card.className = "hover-card";
  card.setAttribute("role", "tooltip");
  card.innerHTML =
    `<div class="hc-head">${logo(vendor, 16)}<b>${label}</b>${acct}</div>` +
    (rows ? `<div class="hc-grid">${rows}</div>` : `<div class="hc-note">${esc(note || "사용량 없음")}</div>`) +
    (rows && note ? `<div class="hc-note">${esc(note)}</div>` : "") +
    (credit ? `<div class="hc-credit">${esc(credit)}</div>` : "") +
    (keysFor(vendor).length ? `<div class="hc-warn">⚠ ${esc(keyText(keysFor(vendor)))}</div>` : "") +
    `<div class="hc-note">누르면 새 탭 · Shift 분할${single(vendor) ? "" : " · 우클릭 계정"}</div>`;
  document.body.appendChild(card);
  // Below the chip, its right edge under the chip's, kept inside the window.
  const r = btn.getBoundingClientRect();
  const w = card.getBoundingClientRect().width;
  card.style.top = `${r.bottom + 6}px`;
  card.style.left = `${Math.max(8, Math.min(innerWidth - w - 8, r.right - w))}px`;
}

export function hideUsageCard() {
  if (card) card.remove();
  card = null;
}

/** `actions`: { launch(vendor, split) } */
export function initStripUsage(actions) {
  stripAct = actions;
  if (stripWired) return renderStripUsage();
  stripWired = true;
  const el = document.getElementById("strip-usage");
  el.addEventListener("click", (ev) => {
    const b = ev.target.closest(".uchip");
    if (!b) return;
    hideUsageCard();
    if (b.dataset.merged) return toggleList(b);
    launchFrom(b, ev);
  });
  el.addEventListener("contextmenu", (ev) => {
    ev.preventDefault();
    const b = ev.target.closest(".uchip");
    if (!b || b.dataset.merged || single(b.dataset.vendor)) return;
    hideUsageCard();
    accountMenu(b.dataset.vendor, b);
  });
  el.addEventListener("mouseover", (ev) => {
    const b = ev.target.closest(".uchip");
    if (b && !b.dataset.merged && !b.contains(ev.relatedTarget)) showCard(b);
  });
  el.addEventListener("mouseout", (ev) => {
    const b = ev.target.closest(".uchip");
    if (b && !b.contains(ev.relatedTarget)) hideUsageCard();
  });
  window.addEventListener("blur", hideUsageCard);
  renderStripUsage();
}

async function addAccount(vendor, label) {
  const n = S.accounts.list.filter((a) => a.vendor === vendor).length + 1;
  const name = await promptBox(`${label} 계정 이름`, `${label} ${n}`, "추가");
  if (name) sendAddAccount(vendor, name);
  else focusedPane() && focusedPane().focus();
}

/** The account menu: both tools from the status bar, or one (`only`) from its usage chip or start row (`anchor`). */
export function accountMenu(only, anchor) {
  const items = [];
  for (const [v, label] of VENDORS.filter(([v]) => !only || v === only)) {
    if (items.length) items.push("-");
    items.push({ label: `${label} · ${wsLabel()}새 탭에 쓸 계정`, disabled: true, header: true, run() {} });
    const sel = selectedName(v);
    for (const a of S.accounts.list.filter((x) => x.vendor === v)) {
      items.push({
        label: `${a.name === sel ? "✓ " : "　"}${displayName(a.name)}`,
        run: () => selectAccount(v, a.name),
      });
    }
    items.push({ label: `+ ${label} 계정 추가`, run: () => addAccount(v, label) });
    if (sel) items.push(resetItem(v, sel));
  }
  items.push("-", { label: "이 계정으로 새 탭", keys: keyLabel("new-tab"), run: () => newTabFn() });
  const refocus = () => focusedPane() && focusedPane().focus();
  if (anchor) {
    // Below the anchor (kept inside the window by showMenu).
    const r = anchor.getBoundingClientRect();
    showMenu(r.left, r.bottom + 6, items, refocus);
    return;
  }
  const r = acctBtn().getBoundingClientRect();
  showMenu(r.left, r.top - 8, items, refocus);
  // Open upward from the status bar.
  const menu = document.querySelector(".menu");
  if (menu) menu.style.top = Math.max(4, r.top - menu.getBoundingClientRect().height - 6) + "px";
}

/** "nook " when there is more than one workspace (whose new tabs the pick is for), else "". */
export function wsLabel() {
  const ws = wsById(S.activeWs);
  return ws && S.workspaces.length > 1 ? `${ws.name} ` : "";
}

/** The menu's reset line for the account new tabs of `vendor` use. */
function resetItem(vendor, name) {
  if (vendor === "claude") return { label: "한도 초기화 · 새 탭에서 /limit-reset", run: claudeLimitReset };
  const r = resetOf(name);
  if (usingReset) return { label: "초기화권 쓰는 중…", disabled: true, run() {} };
  if (r && r.count === 0) return { label: "초기화권 없음", disabled: true, run() {} };
  const text = creditText(r);
  return { label: `초기화권 쓰기${text ? ` · ${text.replace("초기화권 ", "")}` : ""}`, run: () => useGptReset(name) };
}

/** Asks, then has Rust use one of `name`'s GPT resets through Codex. */
async function useGptReset(name) {
  const r = resetOf(name);
  const who = name === "default" ? "" : ` (${name})`;
  const detail = [r && r.title, creditText(r)].filter(Boolean).join("\n");
  const ok = await confirmBox(`GPT 한도를 초기화할까요?${who}`, detail, "초기화");
  if (ok && !usingReset) {
    usingReset = name;
    send({ t: "use-reset", name });
  }
  focusedPane() && focusedPane().focus();
}

/** Rust's answer to `use-reset`. */
export function resetUsed(m) {
  usingReset = null;
  notice(null, outcomeText(m), m.error || m.outcome === "noCredit" ? "warn" : "");
  if (S.hooks.resetUsed) S.hooks.resetUsed(m);
}

/**
 * Claude keeps its resets to itself (no count anywhere nook may read): a new Claude tab with the account new tabs
 * use, and once it shows its input, `/limit-reset` typed there. A question on screen (trusting the folder) is left
 * to the user; if they type first, or nothing is ready within a minute, nothing is typed.
 */
function claudeLimitReset() {
  const pane = newTabFn("claude");
  if (!pane) return;
  const until = Date.now() + 60000;
  const tick = async () => {
    if (pane.ended || !S.panes.has(pane.id) || (pane.agent && pane.agent.dirty)) return;
    if (classify("claude", pane.tailLines(8)) !== "ready") {
      if (Date.now() < until) setTimeout(tick, 300);
      return;
    }
    // Key by key, as typed: one chunk could read as a paste.
    for (const ch of "/limit-reset") {
      send({ t: "input", id: pane.id, d: ch });
      await new Promise((r) => setTimeout(r, 15));
    }
    await new Promise((r) => setTimeout(r, 300));
    if (!pane.ended) send({ t: "input", id: pane.id, d: "\r" });
    if (S.hooks.limitReset) S.hooks.limitReset(pane);
  };
  setTimeout(tick, 500);
}

export function showAccountWarnings(list) {
  for (const w of list || []) {
    if (shownWarnings.has(w)) continue;
    shownWarnings.add(w);
    notice(null, w, "warn");
  }
}

export function initStatus() {
  acctBtn().addEventListener("click", () => accountMenu());
  renderStatus();
}

export { logo };
