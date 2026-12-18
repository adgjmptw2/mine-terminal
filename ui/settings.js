// The settings window (Ctrl+, and the gear): 일반, 모양, 터미널, 단축키, 계정, 작업 공간, 오케스트레이션. Each change is saved to settings.toml at once
// (Rust keeps the file's comments and checks the value); the settings reload then redraws this window.
import { S, keyLabel, focusedPane, esc, keepFocus } from "./state.js";
import { send } from "./ipc.js";
import { ACTIONS } from "./keymap.js";
import { eventToCombo, conflict } from "./commands.js";
import { ICON } from "./icons.js";
import { colorOf } from "./workspace-model.js";
import { promptBox } from "./overlays.js";
import { setShortcut } from "./palette.js";
import { closeMenu } from "./overlays.js";
import { selectedName, selectAccount, wsLabel, sendAddAccount } from "./statusbar.js";
import { closeThemePanel, themeControlsHtml, themeClick, themeInput, themeChange } from "./theme-panel.js";

const SECTIONS = [
  ["general", "일반"],
  ["look", "모양"],
  ["terminal", "터미널"],
  ["keys", "단축키"],
  ["accounts", "계정"],
  ["workspaces", "작업 공간"],
  ["orchestration", "오케스트레이션"],
];

let back = null;
let section = "general";
let capture = null;
let act = {};

export function initSettings(actions) {
  act = actions;
  // A theme change (here, in the quick theme panel, or a new background picture) redraws the 모양 section.
  S.hooks.themeUi = () => back && section === "look" && settingsChanged();
}

const T = () => S.config.terminal || {};

function saveTerminal(values) {
  Object.assign(S.config.terminal, values);
  send({ t: "save-settings", section: "terminal", values });
}

const sw = (key, label, note = "") =>
  `<div class="srow2"><span class="sl">${label}</span>${note ? `<span class="sn">${note}</span>` : ""}<button class="sw${T()[key] ? " on" : ""}" role="switch" aria-checked="${!!T()[key]}" aria-label="${label}" data-sw="${key}"><span></span></button></div>`;

const seg = (key, label, options) =>
  `<div class="srow2"><span class="sl">${label}</span><div class="seg" role="group" aria-label="${label}">${options
    .map(([v, l]) => `<button data-seg="${key}" data-v="${v}" class="${String(T()[key]) === String(v) ? "on" : ""}">${l}</button>`)
    .join("")}</div></div>`;

// 오케스트레이션 (user 12/13): who plans, codes and reviews in the dev pipeline. mine only keeps [orchestration] in
// settings.toml; the pipeline scripts read it (dev-pipeline/orchestration.py).
const O = () => S.config.orchestration || {};

function saveOrch(values) {
  S.config.orchestration = { ...O(), ...values };
  send({ t: "save-settings", section: "orchestration", values });
}

const oseg = (key, label, options) =>
  `<div class="srow2"><span class="sl">${label}</span><div class="seg" role="group" aria-label="${label}">${options
    .map(([v, l]) => `<button data-oseg="${key}" data-v="${v}" class="${String(O()[key]) === String(v) ? "on" : ""}">${l}</button>`)
    .join("")}</div></div>`;

const osw = (key, label) =>
  `<div class="srow2"><span class="sl">${label}</span><button class="sw${O()[key] ? " on" : ""}" role="switch" aria-checked="${!!O()[key]}" aria-label="${label}" data-osw="${key}"><span></span></button></div>`;

const DEPTH = [["auto", "자동"], ["high", "high"], ["xhigh", "xhigh"]];

function orchestration() {
  const o = O();
  return (
    `<div class="card"><div class="ct">기획</div>` +
    oseg("plan_mode", "실행", [["auto", "자동"], ["always", "항상"], ["never", "안 함"]]) +
    `<div class="srow2"><span class="sl">모델</span><span class="sn">Neon</span></div>` +
    oseg("plan_depth", "깊이", DEPTH) +
    `</div><div class="card"><div class="ct">코딩</div>` +
    oseg("coder", "모델", [["auto", "자동"], ["opus", "Opus 고정"]]) +
    oseg("code_effort", "깊이", DEPTH) +
    `</div><div class="card"><div class="ct">검수</div>` +
    oseg("review", "엔진", [["auto", "자동"], ["astra", "Astra"], ["astra+neon", "Astra+Neon"], ["neon", "Neon"]]) +
    osw("allow_carbon", "Carbon 허용") +
    `<div class="srow2"><label class="sl" for="s-astra">Astra 모델</label><input id="s-astra" class="field mono" data-otext="astra_model" value="${esc(o.astra_model || "")}" spellcheck="false"></div>` +
    oseg("astra_effort", "Astra 깊이", [["high", "high"], ["xhigh", "xhigh"]]) +
    `</div><div class="card"><div class="ct">반복·알림</div>` +
    `<div class="srow2"><span class="sl">고치기 최대 횟수</span><div class="stepper"><button data-ostep="-1" aria-label="줄이기">−</button><span class="mono">${o.max_fix_rounds ?? 2}</span><button data-ostep="1" aria-label="늘리기">+</button></div></div>` +
    osw("progress_chat", "단톡방 진행 알림") +
    `</div>`
  );
}

function look() {
  return `<div class="card look-card">${themeControlsHtml()}</div>`;
}

function general() {
  return (
    `<div class="card"><div class="ct">화면</div>` +
    `<div class="srow2"><span class="sl">사이드바 펼치기</span><button class="sw${S.sidebarExpanded ? " on" : ""}" role="switch" aria-checked="${!!S.sidebarExpanded}" aria-label="사이드바 펼치기" data-act="sidebar"><span></span></button></div>` +
    seg("status_bar", "아래 상태줄", [["expanded", "펼칠 때만"], ["always", "항상"], ["never", "숨김"]]) +
    `</div>` +
    `<div class="card"><div class="ct">정보</div>` +
    `<div class="srow2"><span class="sl">ConPTY</span><span class="sn mono">${esc(window.__NOOK.conptyVersion || "Windows 내장")}</span></div>` +
    `<div class="srow2"><span class="sl">설정 파일</span><button class="btn" data-act="file">settings.toml 열기</button></div></div>`
  );
}

function terminal() {
  const t = T();
  return (
    `<div class="card"><div class="ct">모양</div>` +
    `<div class="srow2"><label class="sl" for="s-font">글꼴</label><input id="s-font" class="field mono" data-text="font_family" value="${esc(t.font_family)}" spellcheck="false"></div>` +
    `<div class="srow2"><span class="sl">글자 크기</span><div class="stepper"><button data-step="-1" aria-label="작게">−</button><span class="mono">${t.font_size}</span><button data-step="1" aria-label="크게">+</button></div></div>` +
    seg("line_height", "줄 간격", [[1, "1.0"], [1.2, "1.2"], [1.4, "1.4"]]) +
    sw("cursor_blink", "커서 깜빡임", "뒤에 있을 때는 멈춤") +
    `</div><div class="card"><div class="ct">복사·붙여넣기</div>` +
    seg("right_click", "우클릭", [["copy-paste", "복사·붙여넣기"], ["menu", "메뉴"]]) +
    sw("ctrl_c_copies", "Ctrl+C로 선택 복사") +
    sw("copy_on_select", "선택하면 바로 복사") +
    sw("confirm_multiline_paste", "여러 줄 붙여넣기 전에 묻기") +
    sw("osc52", "프로그램의 클립보드 쓰기 허용") +
    `</div><div class="card"><div class="ct">탭</div>` +
    `<div class="srow2"><label class="sl" for="s-start">새 탭 시작 폴더</label><input id="s-start" class="field mono" data-text="start_dir" value="${esc(t.start_dir)}" placeholder="사용자 폴더" spellcheck="false"><button class="btn" data-act="browse">찾아보기</button></div>` +
    seg("close_on_exit", "셸이 끝나면 칸 닫기", [["always", "항상"], ["success", "정상 종료만"], ["never", "안 닫음"]]) +
    sw("bell_flash", "뒤에 있을 때 벨이 울리면 작업표시줄 깜빡임") +
    `</div>`
  );
}

function keys() {
  const rows = ACTIONS.map(([id, label]) => {
    const now = keyLabel(id);
    let right = `<button class="kchip" data-key="${id}" title="눌러서 바꾸기">${now ? esc(S.keymap.shown(id).join("  ")) : "키 없음"}</button>`;
    if (capture && capture.id === id) right = `<span class="${capture.bad ? "bad" : "sn"}">${esc(capture.msg || "새 키를 누르세요 · Esc 취소")}</span>`;
    return `<div class="krow"><span class="sl">${esc(label)}</span>${right}${now ? `<button class="ib" data-off="${id}" title="끄기" aria-label="${esc(label)} 끄기">${ICON.close()}</button>` : ""}</div>`;
  }).join("");
  const menu = T().right_click === "menu";
  const mouse = [
    ["Ctrl+C", "선택 복사 / 중단"],
    ["우클릭", menu ? "메뉴" : "복사 또는 붙여넣기"],
    ["Shift+우클릭", menu ? "복사 또는 붙여넣기" : "메뉴"],
    ["Ctrl+클릭", "링크 열기"],
    ["탭 가운데 클릭", "탭 닫기"],
    ["파일 끌어 놓기", "경로 붙여넣기"],
  ]
    .map(([k, label]) => `<div class="krow"><span class="sl">${label}</span><span class="kbd">${k}</span></div>`)
    .join("");
  return `<div class="card keys-card">${rows}</div><div class="card"><div class="ct">마우스·고정</div>${mouse}</div>`;
}

function accounts() {
  const list = S.accounts.list || [];
  const parts = [];
  for (const [v, label] of [["claude", "Claude"], ["codex", "Codex"]]) {
    const sel = selectedName(v);
    const mine = list.filter((a) => a.vendor === v);
    const chosen = mine.find((a) => a.name === sel);
    parts.push(
      `<div class="card"><div class="ct">${label} · ${esc(wsLabel())}새 탭에 쓸 계정</div>` +
        mine
          .map((a) => `<div class="srow2"><span class="sl">${esc(a.name === "default" ? "기본" : a.name)}</span><span class="sn mono">${esc(a.dir || "")}</span><button class="radio${chosen && chosen.name === a.name ? " on" : ""}" data-pick="${v}" data-name="${esc(a.name)}" aria-label="${esc(a.name)} 고르기"></button></div>`)
          .join("") +
        `<div class="srow2"><button class="btn" data-add="${v}">+ ${label} 계정 추가</button></div></div>`,
    );
  }
  return parts.join("");
}

function workspaces() {
  const mode = document.documentElement.dataset.theme;
  return (
    `<div class="card">` +
    S.workspaces
      .map((w) => {
        const [bg, fg] = colorOf(w.color, mode);
        return `<div class="srow2"><span class="pws" style="background:${bg};color:${fg}">${esc(w.name.charAt(0))}</span><span class="sl">${esc(w.name)}</span><span class="sn mono">${esc(w.path)}</span><button class="btn" data-rename="${esc(w.id)}">이름</button><button class="btn" data-remove="${esc(w.id)}"${S.workspaces.length <= 1 ? " disabled" : ""}>빼기</button></div>`;
      })
      .join("") +
    `<div class="srow2"><button class="btn" data-act="add-ws">+ 작업 공간 추가</button></div></div>`
  );
}

function render() {
  if (!back) return;
  const modal = back.querySelector(".modal");
  modal.classList.toggle("shortcuts", section === "keys");
  const nav =
    `<div class="stitle">설정</div>` +
    SECTIONS.map(([id, label]) => `<button class="nav${section === id ? " on" : ""}" data-sec="${id}">${label}</button>`).join("") +
    `<div class="fill"></div><button class="link" data-act="file">settings.toml 열기</button>`;
  const body = { general, look, terminal, keys, accounts, workspaces, orchestration }[section]();
  keepFocus(back, () => {
    back.querySelector(".snav").innerHTML = nav;
    back.querySelector(".sbody").innerHTML =
      `<div class="shead"><h1>${SECTIONS.find((s) => s[0] === section)[1]}</h1><button class="ib" data-act="close" aria-label="설정 닫기">${ICON.close()}</button></div>` + body;
  });
}

function onKey(ev) {
  if (!back || ev.isComposing || ev.keyCode === 229) return;
  if (capture) {
    ev.preventDefault();
    ev.stopPropagation();
    if (ev.key === "Escape") {
      capture = null;
      return render();
    }
    if (["Control", "Shift", "Alt", "Meta"].includes(ev.key)) return;
    const combo = eventToCombo(ev);
    const other = combo && conflict(S.config.keys, capture.id, combo);
    if (!combo) Object.assign(capture, { msg: "Ctrl이나 Alt와 같이 누르세요", bad: true });
    else if (other) Object.assign(capture, { msg: `${combo}: ${ACTIONS.find((a) => a[0] === other)[1]}에서 씀`, bad: true });
    else {
      setShortcut(capture.id, combo);
      capture = null;
    }
    return render();
  }
  const field = document.activeElement?.dataset;
  if (ev.key === "Escape" && field?.text === undefined && field?.otext === undefined) {
    ev.preventDefault();
    ev.stopPropagation();
    closeSettings();
  }
}

export function closeSettings() {
  if (!back) return;
  back.remove();
  back = null;
  capture = null;
  pressed = false;
  pending = false;
  document.removeEventListener("keydown", onKey, true);
  document.removeEventListener("mouseup", onUp, true);
  focusedPane() && focusedPane().focus();
}

// A reload that arrives while a button is held (an edited field saves on that button's mousedown) waits for the
// release, or the redraw would swallow the click.
let pressed = false;
let pending = false;
function onUp() {
  pressed = false;
  if (pending) {
    pending = false;
    setTimeout(render, 0);
  }
}

export const settingsOpen = () => !!back;

/** Open (or move to) a section: "general" | "look" | "terminal" | "keys" | "accounts" | "workspaces" | "orchestration"; without one,
 *  the last section shown. */
export function openSettings(sec) {
  if (sec) section = sec;
  if (back) return render();
  closeMenu();
  closeThemePanel(false);
  back = document.createElement("div");
  back.className = "modal-back";
  back.innerHTML = `<div class="modal settings" role="dialog" aria-label="설정" tabindex="-1"><nav class="snav" aria-label="설정 분류"></nav><section class="sbody"></section></div>`;
  document.body.appendChild(back);
  // The keyboard moves into the window (it stays out of the terminal behind it).
  back.querySelector(".modal").focus();
  back.addEventListener("mousedown", () => (pressed = true), true);
  document.addEventListener("mouseup", onUp, true);
  back.addEventListener("mousedown", (ev) => {
    if (ev.target === back) closeSettings();
  });
  back.addEventListener("click", onClick);
  back.addEventListener("change", (ev) => {
    if (themeChange(ev)) return;
    const el = ev.target;
    if (el.dataset.text) saveTerminal({ [el.dataset.text]: el.value.trim() });
    else if (el.dataset.otext) saveOrch({ [el.dataset.otext]: el.value.trim() });
  });
  back.addEventListener("input", themeInput);
  back.addEventListener("focusout", (ev) => {
    if (!afterField || !(ev.target.dataset.text || ev.target.dataset.otext)) return;
    afterField = false;
    setTimeout(() => back && settingsChanged(), 0);
  });
  back.addEventListener("keydown", (ev) => {
    const d = ev.target.dataset;
    if ((!d.text && !d.otext) || ev.isComposing) return;
    if (ev.key === "Enter") ev.target.blur();
    else if (ev.key === "Escape") {
      // Undo the typing and leave the field (no save); the next Escape closes the window.
      ev.target.value = (d.otext ? O()[d.otext] : T()[d.text]) ?? "";
      ev.target.blur();
      back.querySelector(".modal").focus();
      ev.preventDefault();
    }
  });
  document.addEventListener("keydown", onKey, true);
  render();
}

async function onClick(ev) {
  if (themeClick(ev)) return;
  const b = ev.target.closest("button");
  if (!b) return;
  const d = b.dataset;
  if (d.sec) {
    section = d.sec;
    capture = null;
  } else if (d.act === "close") return closeSettings();
  else if (d.act === "file") send({ t: "open-settings" });
  else if (d.act === "sidebar") {
    act.toggleSidebar && act.toggleSidebar();
    back && back.querySelector(".modal").focus();
  }
  else if (d.act === "browse") {
    const path = act.pickFolder && (await act.pickFolder(T().start_dir));
    if (path) saveTerminal({ start_dir: path });
  } else if (d.act === "add-ws") {
    closeSettings();
    return act.addWs && act.addWs();
  } else if (d.sw) saveTerminal({ [d.sw]: !T()[d.sw] });
  else if (d.seg) {
    const v = d.v;
    saveTerminal({ [d.seg]: d.seg === "line_height" ? Number(v) : v });
  } else if (d.step) {
    const size = Math.max(6, Math.min(48, (T().font_size || 14) + Number(d.step)));
    saveTerminal({ font_size: size });
  // A switch flips what it shows (a reload may be waiting for a focused field to let go: Astra 12/13).
  } else if (d.osw) saveOrch({ [d.osw]: !b.classList.contains("on") });
  else if (d.oseg) saveOrch({ [d.oseg]: d.v });
  else if (d.ostep) saveOrch({ max_fix_rounds: Math.max(1, Math.min(3, (O().max_fix_rounds ?? 2) + Number(d.ostep))) });
  else if (d.key) capture = { id: d.key };
  else if (d.off) {
    S.config.keys = { ...S.config.keys, [d.off]: "" };
    setShortcut(d.off, "");
  } else if (d.pick) selectAccount(d.pick, d.name);
  else if (d.add) {
    const n = (S.accounts.list || []).filter((a) => a.vendor === d.add).length + 1;
    const label = d.add === "claude" ? "Claude" : "Codex";
    closeSettings();
    const name = await promptBox(`${label} 계정 이름`, `${label} ${n}`, "추가");
    if (name) sendAddAccount(d.add, name);
    return;
  } else if (d.rename) {
    closeSettings();
    return act.renameWs && act.renameWs(d.rename);
  } else if (d.remove) {
    closeSettings();
    return act.closeWs && act.closeWs(d.remove);
  }
  render();
}

// Settings reloads (after a save here, or an edit of the file) redraw the open window. Not while a text field has the
// focus (the redraw would take it); then once it loses it, so no control is left showing an old value.
let afterField = false;
export function settingsChanged() {
  if (!back) return;
  if (document.activeElement?.dataset?.text || document.activeElement?.dataset?.otext) {
    afterField = true;
    return;
  }
  if (pressed) pending = true;
  else render();
}
