// The theme panel (gear button, Ctrl+Shift+,): mode, colour, terminal tone, material, opacities, background
// picture. Every change shows at once; saving to settings.toml waits a moment while a slider moves.
// `applyLook` is also what boot and settings reloads use.
import { send, on, NOOK } from "./ipc.js";
import { S, termOptions, focusedPane, esc, keepFocus } from "./state.js";
import { PRESETS, COLOR_THEMES, isColorTheme, applyTheme, cleanTheme, seedOf, isHex, DEFAULT_THEME } from "./theme.js";
import { ICON } from "./icons.js";
import { notice } from "./toasts.js";

let panel = null;
/** The gear button the panel opened from (found again by selector: the side panel redraws its buttons). */
let anchorSel = null;
const anchorEl = () => (anchorSel ? document.querySelector(anchorSel) : null);
const GEAR = '#side [data-act="settings"]';
let saveTimer = null;
let onLook = () => {};

const wallpaperUrl = (name) => `data/${name}?v=${S.wallpaperV || 0}`;

/** `after(resolved)` runs after each apply (the side panel redraws avatars there). */
export function setLookHook(after) {
  onLook = after;
}

/** Apply S.config.theme to the page and every terminal. */
export function applyLook() {
  return applyTheme(S.config.theme, (r) => {
    const toneChanged = S.look && S.look.tone !== r.tone;
    S.look = r;
    for (const p of S.panes.values()) p.applyOptions(termOptions());
    onLook(r, toneChanged);
  }, wallpaperUrl);
}

function save(now) {
  clearTimeout(saveTimer);
  saveTimer = null;
  const go = () => {
    saveTimer = null;
    pendingKeys.clear();
    send({ t: "save-theme", theme: S.config.theme });
  };
  if (now) go();
  else saveTimer = setTimeout(go, 250);
}

/** The page the current picture came from (the random button), or "". */
const source = () => (S.wallpaperSource && S.wallpaperSource.name === S.config.theme.wallpaper ? S.wallpaperSource.url : "");

/** The theme keys changed since the last save (a slider or the colour picker while it moves). */
const pendingKeys = new Set();

/** `theme` from a settings reload, with the changes still waiting to be saved laid over it (a reload meanwhile must
 *  not undo a slider; the other keys are the file's). */
export function keepPendingTheme(theme) {
  if (!saveTimer || !pendingKeys.size) return theme;
  const out = { ...theme };
  for (const k of pendingKeys) out[k] = S.config.theme[k];
  return out;
}

/** Send a slider change still waiting (before a picture change, or when the panel closes). */
function flush() {
  if (saveTimer) save(true);
}

/** Settings were reloaded (a save done or refused, or the file edited): show what is in force. */
export function themePanelChanged() {
  // A source link belongs to the picture it came with: another name (also one set in settings.toml) drops it.
  if (S.wallpaperSource && S.wallpaperSource.name !== S.config.theme.wallpaper) S.wallpaperSource = null;
  if (panel) render();
}

/** Redraw whoever shows the controls (this panel, the settings window's 모양 section). */
function redraw() {
  render();
  if (S.hooks.themeUi) S.hooks.themeUi();
}

function set(change, now = true) {
  S.config.theme = cleanTheme({ ...S.config.theme, ...change });
  applyLook();
  redraw();
  save(now);
}

on("wallpaper", (m) => {
  S.wallpaperV = m.v;
  // The link belongs to that picture: another one (also one named in settings.toml by hand) has none.
  S.wallpaperSource = m.source ? { name: m.name, url: m.source } : null;
  S.config.theme = cleanTheme({ ...S.config.theme, wallpaper: m.name });
  applyLook();
  redraw();
  // The theme follows the picture: take the new one's colour.
  if (m.name && S.config.theme.color === "wallpaper") extractFromWallpaper();
});

on("wallpaper-fetch", (m) => {
  S.wallpaperFetching = !!m.busy;
  redraw();
});

on("notice", (m) => notice(null, m.text, m.kind || "err"));

const seg = (key, options) =>
  `<div class="seg" role="radiogroup">${options
    .map(([v, label]) => `<button data-k="${key}" data-v="${v}" class="${S.config.theme[key] === v ? "on" : ""}" role="radio" aria-checked="${S.config.theme[key] === v}">${label}</button>`)
    .join("")}</div>`;

/** Unit "ratio" (0–1 shown as %), "%" or "px". */
const shown = (v, unit) => (unit === "ratio" ? `${Math.round(v * 100)}%` : `${v}${unit}`);

const slider = (key, min, max, step = 0.01, unit = "ratio") => {
  const v = S.config.theme[key];
  return `<div class="tp-slider"><input type="range" data-s="${key}" data-unit="${unit}" min="${min}" max="${max}" step="${step}" value="${v}"><output>${shown(v, unit)}</output></div>`;
};

/** The theme controls (mode, colour, terminal, material, opacities, picture, defaults) — the panel and the
 *  settings window's 모양 section both show these; events go through themeClick / themeInput / themeChange. */
export function themeControlsHtml() {
  const t = cleanTheme(S.config.theme);
  // Three families: a chip each, showing its variant in use (or its first); pressing the chip in use moves
  // to the next variant. Then a colour of one's own, and the colour taken from the background picture.
  const fam = isColorTheme(t.color) ? COLOR_THEMES.themes[t.color].family : null;
  const families = COLOR_THEMES.families
    .map((f) => {
      const id = fam === f.id ? t.color : f.variants[0];
      const th = COLOR_THEMES.themes[id];
      const dots = f.variants.map((v) => `<i style="background:${COLOR_THEMES.themes[v].swatch}"></i>`).join("");
      return (
        `<button class="tfam${fam === f.id ? " on" : ""}" data-family="${f.id}" title="${esc(`${f.name} · ${f.variants.map((v) => COLOR_THEMES.themes[v].name).join(" → ")}`)}">` +
        `<span class="tfam-dots">${dots}</span><span class="tfam-name">${esc(f.name)}</span><b>${esc(th.name)}</b></button>`
      );
    })
    .join("");
  const custom = isHex(t.color) || PRESETS.some((p) => p[0] === t.color);
  const seed = t.color === "wallpaper" ? t.wallpaper_seed || seedOf("blue") : seedOf(t.color);
  const swatches =
    `<div class="tfams">${families}</div>` +
    `<div class="tfam-row"><label class="swatch swatch-custom${custom ? " on" : ""}" title="직접 고르기"${custom ? ` style="background:${esc(seed)}"` : ""}><input type="color" data-custom value="${esc(seed)}" aria-label="직접 고르기"></label>` +
    `<button class="tfam-pic${t.color === "wallpaper" ? " on" : ""}" data-act="extract"${t.wallpaper ? "" : " disabled"} title="배경 그림의 대표 색으로">` +
    `${t.color === "wallpaper" && t.wallpaper_seed ? `<i style="background:${esc(t.wallpaper_seed)}"></i>` : ""}배경 그림에서</button></div>`;
  return (
    `<div class="theme-controls">` +
    `<div class="tp-row"><span>모드</span>${seg("mode", [["dark", "어둡게"], ["light", "밝게"], ["system", "시스템"]])}</div>` +
    `<div class="tp-row"><span>색</span><div class="swatches">${swatches}</div></div>` +
    `<div class="tp-row"><span>터미널</span>${seg("term_tone", [["match", "앱 따라"], ["dark", "어둡게"], ["light", "밝게"]])}</div>` +
    `<div class="tp-row"><span>재질</span>${seg("material", [["solid", "단색"], ["glass", "유리"]])}</div>` +
    (t.material === "glass" ? `<div class="tp-row"><span>유리 판</span>${slider("chrome_opacity", 0.25, 1)}</div>` : "") +
    `<div class="tp-row"><span>터미널 바탕</span>${slider("terminal_opacity", 0.5, 1)}</div>` +
    `<div class="tp-row"><span>배경 그림</span><div class="tp-buttons"><button data-act="pick">고르기</button>` +
    `<button data-act="random" title="konachan.net에서 그림 하나를 받아 씀"${S.wallpaperFetching ? " disabled" : ""}>${S.wallpaperFetching ? "받는 중…" : "랜덤"}</button>` +
    `<button data-act="desktop">바탕화면</button><button data-act="clear"${t.wallpaper ? "" : " disabled"}>지우기</button></div></div>` +
    (source()
      ? `<div class="tp-row"><span></span><button class="link tp-source" data-act="source" title="${esc(source())}">출처: ${esc(source().replace(/^https:\/\//, ""))}</button></div>`
      : "") +
    (t.wallpaper
      ? `<div class="tp-row"><span>어둡게</span>${slider("wallpaper_dim", 0, 100, 5, "%")}</div>` +
        `<div class="tp-row"><span>블러</span>${slider("wallpaper_blur", 0, 20, 1, "px")}</div>` +
        `<div class="tp-row"><span>배치</span>${seg("wallpaper_fit", [["cover", "채움"], ["contain", "맞춤"], ["tile", "반복"], ["center", "가운데"]])}</div>`
      : "") +
    `<div class="tp-row"><span>에이전트</span>${seg("icons", [["character", "캐릭터"], ["logo", "로고"]])}</div>` +
    `<div class="tp-row"><span></span><div class="tp-buttons"><button data-act="glass-look">유리 느낌</button><button data-act="reset">기본값</button></div></div>` +
    `</div>`
  );
}

function render() {
  if (!panel) return;
  keepFocus(panel, () => {
    panel.innerHTML =
      `<div class="tp-head"><b>테마</b><button class="ib" data-act="close" aria-label="닫기">${ICON.close()}</button></div>` +
      themeControlsHtml() +
      `<div class="tp-foot"><button class="link" data-act="settings">설정</button><button class="link" data-act="file">settings.toml</button></div>`;
  });
  // Rows come and go with the picture: fit the window again.
  place();
}

/** A click inside theme controls; true when it was one of theirs. */
export function themeClick(ev) {
  const b = ev.target.closest("button");
  if (!b || !b.closest(".theme-controls")) return false;
  if (b.dataset.k) set({ [b.dataset.k]: b.dataset.v });
  else if (b.dataset.color) set({ color: b.dataset.color });
  else if (b.dataset.family) {
    const f = COLOR_THEMES.families.find((x) => x.id === b.dataset.family);
    const cur = S.config.theme.color;
    const i = f.variants.indexOf(cur);
    set({ color: i < 0 ? f.variants[0] : f.variants[(i + 1) % f.variants.length] });
  } else if (b.dataset.act === "extract") extractFromWallpaper();
  else if (["pick", "clear", "desktop", "random"].includes(b.dataset.act)) {
    // A slider save still waiting must reach Rust first, or it would put the old picture back afterwards.
    flush();
    send({ t: { pick: "pick-wallpaper", clear: "clear-wallpaper", desktop: "desktop-wallpaper", random: "random-wallpaper" }[b.dataset.act] });
    if (b.dataset.act === "random") {
      S.wallpaperFetching = true;
      redraw();
    }
  } else if (b.dataset.act === "source") {
    if (source()) send({ t: "open", url: source() });
  } else if (b.dataset.act === "glass-look") {
    // Glass over a picture with see-through terminals; without a picture of its own, the desktop's.
    set({ mode: "dark", term_tone: "match", material: "glass", chrome_opacity: 0.55, terminal_opacity: 0.75 });
    if (!S.config.theme.wallpaper) {
      flush();
      send({ t: "desktop-wallpaper" });
    }
  } else if (b.dataset.act === "reset") {
    flush();
    // Clearing also drops a random picture still on its way.
    if (S.config.theme.wallpaper || S.wallpaperFetching) send({ t: "clear-wallpaper" });
    set({ ...DEFAULT_THEME, wallpaper: "" });
  }
  return true;
}

// ---- the colour of the background picture (Material colour quantiser + score, as Aynx does it) --------------------

const MAX_SAMPLE = 128;

/** The picture's representative colour as "#rrggbb". The colour library loads only now (102 KB, not at start). */
async function pictureColor(url) {
  const M = await import("./vendor/material-color.mjs");
  const res = await fetch(url);
  if (!res.ok) throw new Error(`그림을 못 읽음 (${res.status})`);
  const bitmap = await createImageBitmap(await res.blob());
  let data;
  try {
    // Quantising looks at the distribution: a 128 px copy gives the same answer in milliseconds.
    const scale = Math.min(1, MAX_SAMPLE / Math.max(bitmap.width, bitmap.height));
    const w = Math.max(1, Math.round(bitmap.width * scale));
    const h = Math.max(1, Math.round(bitmap.height * scale));
    const canvas = document.createElement("canvas");
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext("2d");
    ctx.drawImage(bitmap, 0, 0, w, h);
    data = ctx.getImageData(0, 0, w, h).data;
  } finally {
    bitmap.close();
  }
  const pixels = [];
  for (let i = 0; i + 3 < data.length; i += 4) if (data[i + 3] === 255) pixels.push(M.argbFromRgb(data[i], data[i + 1], data[i + 2]));
  if (!pixels.length) throw new Error("그림에 색이 없음");
  return M.hexFromArgb(M.Score.score(M.QuantizerCelebi.quantize(pixels, 128))[0]);
}

/** Makes the background picture's colour the theme (and again whenever the picture changes while it is). */
export async function extractFromWallpaper() {
  const name = S.config.theme.wallpaper;
  if (!name) return;
  try {
    const hex = await pictureColor(wallpaperUrl(name));
    if (S.config.theme.wallpaper !== name) return;
    set({ color: "wallpaper", wallpaper_seed: hex });
  } catch (e) {
    notice(null, `배경 그림에서 색을 못 뽑음: ${e.message || e}`, "warn");
  }
}

/** Sliders and the custom colour while they move (saved after a pause). */
export function themeInput(ev) {
  const el = ev.target;
  if (!el.closest || !el.closest(".theme-controls")) return false;
  if (el.dataset.s) {
    const v = Number(el.value);
    el.nextElementSibling.textContent = shown(v, el.dataset.unit || "ratio");
    S.config.theme = cleanTheme({ ...S.config.theme, [el.dataset.s]: v });
    pendingKeys.add(el.dataset.s);
    applyLook();
    save(false);
  } else if (el.dataset.custom !== undefined && isHex(el.value)) {
    S.config.theme = cleanTheme({ ...S.config.theme, color: el.value });
    pendingKeys.add("color");
    applyLook();
    save(false);
  }
  return true;
}

/** The colour picker closes with a "change": redraw the swatches then. */
export function themeChange(ev) {
  if (ev.target.dataset && ev.target.dataset.custom !== undefined) {
    redraw();
    return true;
  }
  return false;
}

function place() {
  if (!panel) return;
  const a = anchorEl();
  // Never past the window's bottom: below the strip (48 px) when not opened from the gear, else 8 px margins.
  panel.style.maxHeight = `${Math.max(120, innerHeight - (a ? 16 : 56))}px`;
  const h = panel.getBoundingClientRect().height;
  if (a) {
    const r = a.getBoundingClientRect();
    panel.style.left = `${Math.min(innerWidth - 308, r.right + 8)}px`;
    panel.style.top = `${Math.max(8, Math.min(innerHeight - h - 8, r.bottom - h))}px`;
  } else {
    panel.style.left = `${Math.max(8, innerWidth - 316)}px`;
    panel.style.top = "48px";
  }
}

function onKey(ev) {
  if (ev.key === "Escape") {
    ev.preventDefault();
    ev.stopPropagation();
    closeThemePanel();
  }
}

function onOutside(ev) {
  // The gear button itself toggles the panel on its own click.
  if (panel && !panel.contains(ev.target) && !ev.target.closest(GEAR)) closeThemePanel();
}

export function closeThemePanel(refocus = true) {
  if (!panel) return;
  flush();
  panel.remove();
  panel = null;
  document.removeEventListener("keydown", onKey, true);
  document.removeEventListener("mousedown", onOutside, true);
  removeEventListener("resize", place);
  if (refocus) focusedPane() && focusedPane().focus();
}

export function toggleThemePanel(anchor) {
  if (panel) return closeThemePanel();
  anchorSel = anchor ? GEAR : null;
  panel = document.createElement("div");
  panel.className = "theme-panel";
  panel.setAttribute("role", "dialog");
  panel.setAttribute("aria-label", "테마");
  document.body.appendChild(panel);
  render();
  place();
  panel.addEventListener("click", (ev) => {
    if (themeClick(ev)) return place();
    const b = ev.target.closest("button");
    if (!b) return;
    if (b.dataset.act === "close") closeThemePanel();
    else if (b.dataset.act === "file") send({ t: "open-settings" });
    else if (b.dataset.act === "settings") {
      closeThemePanel(false);
      if (S.hooks.openSettings) S.hooks.openSettings("look");
    }
  });
  panel.addEventListener("input", themeInput);
  panel.addEventListener("change", themeChange);
  document.addEventListener("keydown", onKey, true);
  document.addEventListener("mousedown", onOutside, true);
  // A smaller window must not leave the panel's lower rows below its edge.
  addEventListener("resize", place);
}

/** Smoke tests drive the panel through these. */
export const themeTest = { set, render: () => render(), isOpen: () => !!panel, smoke: () => NOOK.smoke };
