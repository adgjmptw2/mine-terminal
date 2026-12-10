// The palette: Ctrl+Shift+K searches everything (commands, open tabs, workspaces), Ctrl+Shift+P commands only
// (">" in front does the same). ↑↓ choose, Enter runs, Tab on a command records a new shortcut for it.
import { S, keyLabel, focusedPane, esc } from "./state.js";
import { send } from "./ipc.js";
import { commandList, search, eventToCombo, conflict } from "./commands.js";
import { LABELS, compile } from "./keymap.js";
import { logo, ICON } from "./icons.js";
import { colorOf } from "./workspace-model.js";
import { closeMenu } from "./overlays.js";
import { closeThemePanel } from "./theme-panel.js";

const GROUPS = [
  ["all", "전체"],
  ["cmd", "명령"],
  ["tab", "세션"],
  ["ws", "작업 공간"],
];

let act = { run() {}, switchWs() {}, activateTab() {} };
let back = null;
let st = null;

export function initPalette(actions) {
  act = actions;
}

const tabTitle = (t) => t.customTitle || (t.el.querySelector(".title") || {}).textContent || "PowerShell";
const wsName = (id) => (S.workspaces.find((w) => w.id === id) || {}).name || "";

function items() {
  const cmds = commandList().map((c) => ({ kind: "cmd", id: c.id, label: c.label, words: c.words }));
  const tabs = S.tabs.map((t) => ({ kind: "tab", tab: t, label: tabTitle(t), words: wsName(t.ws) }));
  const wss = S.workspaces.map((w) => ({ kind: "ws", ws: w, label: w.name, words: w.path }));
  return [...cmds, ...tabs, ...wss];
}

function highlight(label, hits) {
  const set = new Set(hits);
  return [...label].map((ch, i) => (set.has(i) ? `<span class="hit">${esc(ch)}</span>` : esc(ch))).join("");
}

function results() {
  let q = st.query;
  let filter = st.filter;
  if (q.startsWith(">")) {
    q = q.slice(1);
    filter = "cmd";
  }
  const all = search(q, items());
  const counts = { all: all.length, cmd: 0, tab: 0, ws: 0 };
  for (const r of all) counts[r.kind]++;
  return { list: filter === "all" ? all : all.filter((r) => r.kind === filter), counts, forced: st.query.startsWith(">") };
}

function rowHtml(r, i) {
  const on = i === st.sel ? " on" : "";
  if (r.kind === "cmd") {
    const capturing = st.capture && st.capture.id === r.id;
    let right = keyLabel(r.id) ? `<span class="kbd">${esc(keyLabel(r.id))}</span>` : `<span class="dim">키 없음</span>`;
    if (capturing) right = st.capture.msg ? `<span class="${st.capture.bad ? "bad" : "dim"}">${esc(st.capture.msg)}</span>` : `<span class="dim">새 키를 누르세요 · Esc 취소</span>`;
    else if (st.flash && st.flash.id === r.id) right = `<span class="dim">${esc(st.flash.msg)}</span>`;
    return `<button class="prow${on}" data-i="${i}">${ICON.terminal(14)}<span class="plabel">${highlight(r.label, r.hits)}</span>${right}</button>`;
  }
  if (r.kind === "tab") {
    const p = S.panes.get(r.tab.focus);
    return `<button class="prow${on}" data-i="${i}"><span class="plogo">${logo(p && p.kind)}</span><span class="plabel">${highlight(r.label, r.hits)}</span><span class="dim">${esc(wsName(r.tab.ws))}</span></button>`;
  }
  const [bg, fg] = colorOf(r.ws.color, document.documentElement.dataset.theme);
  return `<button class="prow${on}" data-i="${i}"><span class="pws" style="background:${bg};color:${fg}">${esc(r.ws.name.charAt(0))}</span><span class="plabel">${highlight(r.label, r.hits)}</span><span class="dim mono">${esc(r.ws.path)}</span></button>`;
}

function render() {
  if (!back) return;
  const { list, counts, forced } = results();
  st.list = list;
  st.sel = Math.max(0, Math.min(st.sel, list.length - 1));
  const chips = GROUPS.map(([g, label]) => `<button class="pchip${(forced ? "cmd" : st.filter) === g ? " on" : ""}" data-g="${g}">${label} ${counts[g]}</button>`).join("");
  let html = "";
  let last = null;
  const names = { cmd: "명령", tab: "세션", ws: "작업 공간" };
  list.slice(0, 60).forEach((r, i) => {
    if (r.kind !== last) html += `<div class="pgrp">${names[r.kind]}</div>`;
    last = r.kind;
    html += rowHtml(r, i);
  });
  back.querySelector(".pchips").innerHTML = chips;
  back.querySelector(".plist").innerHTML = html || `<div class="pempty">없음</div>`;
  const cur = back.querySelector(".prow.on");
  if (cur) cur.scrollIntoView({ block: "nearest" });
}

function runSelected() {
  const r = st.list[st.sel];
  if (!r) return;
  closePalette(false);
  if (r.kind === "cmd") act.run(r.id);
  else if (r.kind === "tab") act.activateTab(r.tab);
  else act.switchWs(r.ws.id);
  // A command that opens nothing (font size, reset, scroll …) leaves the keyboard on the terminal.
  setTimeout(() => {
    const free = !document.querySelector(".modal-back, .theme-panel, .menu");
    if (free && (!document.activeElement || document.activeElement === document.body)) focusedPane() && focusedPane().focus();
  }, 0);
}

/** Records the next key press as the shortcut of `id`; refuses one another action already uses. */
function captureKey(ev) {
  const c = st.capture;
  if (ev.key === "Escape") {
    st.capture = null;
    return render();
  }
  if (["Control", "Shift", "Alt", "Meta"].includes(ev.key)) return;
  const combo = eventToCombo(ev);
  if (!combo) {
    c.msg = "Ctrl이나 Alt와 같이 누르세요";
    c.bad = true;
    return render();
  }
  const other = conflict(S.config.keys, c.id, combo);
  if (other) {
    c.msg = `${combo}: ${LABELS.get(other)}에서 씀`;
    c.bad = true;
    return render();
  }
  setShortcut(c.id, combo);
  // Done recording: keys work normally again; the row just says what changed for a moment.
  st.capture = null;
  st.flash = { id: c.id, msg: `${combo}로 바꿈` };
  const flash = st.flash;
  setTimeout(() => {
    if (st && st.flash === flash) {
      st.flash = null;
      render();
    }
  }, 900);
  render();
}

/** Saves a shortcut (the settings reload confirms it); shows it right away. */
export function setShortcut(id, combo) {
  S.config.keys = { ...S.config.keys, [id]: combo };
  S.keymap = compile(S.config.keys);
  send({ t: "save-settings", section: "keys", values: { [id]: combo } });
}

function onKey(ev) {
  if (!back) return;
  if (ev.isComposing || ev.keyCode === 229) return;
  if (st.capture) {
    ev.preventDefault();
    ev.stopPropagation();
    return captureKey(ev);
  }
  const k = ev.key;
  if (k === "Escape") closePalette(true);
  else if (k === "ArrowDown") st.sel = Math.min(st.list.length - 1, st.sel + 1);
  else if (k === "ArrowUp") st.sel = Math.max(0, st.sel - 1);
  else if (k === "Enter") return void (ev.preventDefault(), runSelected());
  else if (k === "Tab") {
    const r = st.list[st.sel];
    if (r && r.kind === "cmd" && LABELS.has(r.id)) st.capture = { id: r.id };
  } else return;
  ev.preventDefault();
  ev.stopPropagation();
  render();
}

export function closePalette(refocus = true) {
  if (!back) return;
  back.remove();
  back = null;
  st = null;
  document.removeEventListener("keydown", onKey, true);
  if (refocus) focusedPane() && focusedPane().focus();
}

/** mode "all" (Ctrl+Shift+K) or "cmd" (Ctrl+Shift+P, starts with ">"). */
export function openPalette(mode = "all") {
  if (back) return closePalette(true);
  // Only one floating thing at a time (their Escape handlers would fight).
  closeMenu();
  closeThemePanel(false);
  st = { query: mode === "cmd" ? ">" : "", filter: "all", sel: 0, list: [], capture: null, flash: null };
  back = document.createElement("div");
  back.className = "modal-back palette-back";
  back.innerHTML =
    `<div class="palette" role="dialog" aria-label="명령 팔레트">` +
    `<label class="psearch">${ICON.search()}<input spellcheck="false" aria-label="검색" placeholder="명령, 탭, 작업 공간"><span class="kbd">Esc</span></label>` +
    `<div class="pchips"></div><div class="pline"></div><div class="plist"></div>` +
    `<div class="pfoot"><span><span class="kbd">↑↓</span>고르기</span><span><span class="kbd">Enter</span>실행</span><span><span class="kbd">Tab</span>단축키 바꾸기</span><span class="fill"></span><span>&gt; 를 앞에 쓰면 명령만</span></div></div>`;
  document.body.appendChild(back);
  const input = back.querySelector("input");
  input.value = st.query;
  input.addEventListener("input", () => {
    st.query = input.value;
    st.sel = 0;
    st.capture = null;
    render();
  });
  back.addEventListener("mousedown", (ev) => {
    if (ev.target === back) closePalette(true);
  });
  back.addEventListener("click", (ev) => {
    const chip = ev.target.closest(".pchip");
    if (chip) {
      st.capture = null;
      st.filter = chip.dataset.g;
      if (st.query.startsWith(">") && st.filter !== "cmd") input.value = st.query = st.query.slice(1);
      st.sel = 0;
      render();
      input.focus();
      return;
    }
    const row = ev.target.closest(".prow");
    if (row) {
      st.sel = Number(row.dataset.i);
      runSelected();
    }
  });
  back.addEventListener("mousemove", (ev) => {
    const row = ev.target.closest(".prow");
    if (row && Number(row.dataset.i) !== st.sel && !st.capture) {
      st.sel = Number(row.dataset.i);
      back.querySelectorAll(".prow.on").forEach((e) => e.classList.remove("on"));
      row.classList.add("on");
    }
  });
  document.addEventListener("keydown", onKey, true);
  render();
  input.focus();
  input.setSelectionRange(input.value.length, input.value.length);
}

/** Smoke tests type through these. */
export const paletteTest = {
  type(q) {
    const input = back && back.querySelector("input");
    if (!input) return;
    input.value = q;
    input.dispatchEvent(new Event("input", { bubbles: true }));
  },
  first: () => (st && st.list[0] ? { kind: st.list[0].kind, id: st.list[0].id, label: st.list[0].label } : null),
  isOpen: () => !!back,
};
