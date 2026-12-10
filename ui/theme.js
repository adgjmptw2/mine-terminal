// Colour themes: tokens for the page and colours for xterm, from a mode (dark/light), a seed colour and a terminal
// tone. Pure functions up top (node tests check contrast); `applyTheme` at the bottom touches the DOM.
//
// Colours are made in OKLCH (perceptual lightness, chroma, hue): neutrals take the seed's hue at very low chroma,
// the accent keeps the seed's hue at a fixed lightness per mode, and text tokens are nudged until they reach
// 4.5:1 against the surfaces they sit on. The default (blue, dark) is the user's palette, pinned as it was.

import { hexToRgb, rgbToHex, hexToOklch, oklch, luminance, contrast, readable } from "./color.js";
import { COLOR_THEMES } from "./color-themes.js";
export { hexToRgb, rgbToHex, hexToOklch, oklch, luminance, contrast };

// ---- presets and tokens --------------------------------------------------------------------------------------

export const PRESETS = [
  ["blue", "파랑", "#9fcafc"],
  ["violet", "보라", "#b8a5fc"],
  ["emerald", "초록", "#7cd69c"],
  ["amber", "호박", "#f0bc68"],
  ["rose", "장미", "#f4a2b6"],
  ["slate", "회색", "#a6b0bc"],
];

export const isHex = (s) => typeof s === "string" && /^#[0-9a-fA-F]{6}$/.test(s);

/** The colour themes (precomputed in ui/color-themes.js from Aynx's, MIT): whole palettes, chrome and terminal,
 *  per mode. */
export { COLOR_THEMES };
export const isColorTheme = (c) => typeof c === "string" && Object.hasOwn(COLOR_THEMES.themes, c);
/** Ids an older nook wrote, read as today's. */
const OLD_IDS = { aynx: "azure" };

export function seedOf(color) {
  if (isColorTheme(color)) return COLOR_THEMES.themes[color].swatch;
  const p = PRESETS.find((x) => x[0] === color);
  if (p) return p[2];
  return isHex(color) ? color.toLowerCase() : PRESETS[0][2];
}

/** The user's palette, exactly as nook looked before themes. */
export const DEFAULT_DARK = {
  "--bg": "#101418",
  "--panel": "#1d2024",
  "--surface-low": "#171b20",
  "--surface-card": "#1e2228",
  "--line-card": "#2a3038",
  "--surface-sel": "#2a3140",
  "--high": "#282a2f",
  "--highest": "#33353a",
  "--fg": "#e1e2e8",
  "--fg-2": "#c4c6d0",
  "--muted": "#8e9099",
  "--accent": "#9fcafc",
  "--on-accent": "#0b305f",
  "--accent-soft": "#3e4759",
  "--tertiary": "#d6bee4",
  "--border": "#42474e",
  "--line": "#2c3036",
  "--err": "#ffb4ab",
  "--ok": "#8bd09c",
  "--warn": "#e1bd5c",
  "--term-bg": "#0c141e",
  "--field": "#0c141e",
  "--chip-folder": "#feb868",
  "--chip-branch": "#c1c1ff",
  "--chip-stat": "#a9abb4",
};

const DARK_FIXED = {
  "--err": "#ffb4ab",
  "--ok": "#8bd09c",
  "--warn": "#e1bd5c",
  "--chip-folder": "#feb868",
  "--chip-branch": "#c1c1ff",
  "--chip-stat": "#a9abb4",
};

const LIGHT_FIXED = {
  "--err": "#ba1a1a",
  "--ok": "#1f6b35",
  "--warn": "#7d5700",
  "--chip-folder": "#8a4b00",
  "--chip-branch": "#4444ac",
  "--chip-stat": "#575a62",
};

/** Non-colour tokens that differ by mode: hover inks, scrim, shadows. */
const MODE_EXTRA = {
  dark: {
    "--hover-1": "rgba(255, 255, 255, 0.04)",
    "--hover-2": "rgba(255, 255, 255, 0.08)",
    "--hover-3": "rgba(255, 255, 255, 0.12)",
    "--press": "rgba(255, 255, 255, 0.14)",
    "--scrim": "rgba(0, 0, 0, 0.4)",
    "--shadow-tile": "0 1px 2px rgba(0, 0, 0, 0.3), 0 3px 10px rgba(0, 0, 0, 0.18)",
    "--shadow-modal": "0 8px 32px rgba(0, 0, 0, 0.55)",
  },
  light: {
    "--hover-1": "rgba(0, 0, 0, 0.035)",
    "--hover-2": "rgba(0, 0, 0, 0.06)",
    "--hover-3": "rgba(0, 0, 0, 0.09)",
    "--press": "rgba(0, 0, 0, 0.12)",
    "--scrim": "rgba(0, 0, 0, 0.25)",
    "--shadow-tile": "0 1px 2px rgba(0, 0, 0, 0.1), 0 3px 10px rgba(0, 0, 0, 0.07)",
    "--shadow-modal": "0 8px 32px rgba(0, 0, 0, 0.18)",
  },
};

/** Colour tokens for `mode` ("dark" | "light") from a seed colour. */
export function tokens(color, mode) {
  if (isColorTheme(color)) return { ...COLOR_THEMES.themes[color][mode].vars };
  const seed = seedOf(color);
  if (mode === "dark" && seed === PRESETS[0][2]) return { ...DEFAULT_DARK };
  const [, sc, h] = hexToOklch(seed);
  const grey = sc < 0.04; // a grey seed keeps its neutrals grey
  const n = (L, c) => oklch(L, grey ? c * 0.4 : c, h);
  const t = {};
  if (mode === "dark") {
    Object.assign(t, {
      "--bg": n(0.185, 0.009),
      "--panel": n(0.235, 0.008),
      "--surface-low": n(0.215, 0.01),
      "--surface-card": n(0.245, 0.012),
      "--line-card": n(0.29, 0.014),
      "--surface-sel": oklch(0.3, grey ? 0.012 : 0.03, h),
      "--high": n(0.285, 0.008),
      "--highest": n(0.325, 0.008),
      "--border": n(0.41, 0.012),
      "--line": n(0.3, 0.01),
      "--term-bg": n(0.17, 0.02),
      "--accent-soft": oklch(0.4, grey ? 0.012 : 0.035, h),
    });
    t["--field"] = t["--term-bg"];
    t["--fg"] = readable(0.915, 0.008, h, [t["--bg"], t["--panel"], t["--highest"]], 7);
    t["--fg-2"] = readable(0.83, 0.015, h, [t["--bg"], t["--panel"]], 4.5);
    t["--muted"] = readable(0.665, 0.012, h, [t["--bg"], t["--panel"], t["--surface-card"]], 4.5);
    t["--accent"] = readable(0.82, Math.min(0.12, Math.max(grey ? 0.02 : 0.06, sc)), h, [t["--bg"], t["--panel"], t["--surface-card"]], 4.5);
    t["--on-accent"] = readable(0.32, grey ? 0.02 : 0.08, h, [t["--accent"]], 4.5);
    t["--tertiary"] = oklch(0.8, 0.07, (h + 60) % 360);
    Object.assign(t, DARK_FIXED);
  } else {
    Object.assign(t, {
      "--bg": n(0.975, 0.006),
      "--panel": n(0.94, 0.008),
      "--surface-low": n(0.955, 0.008),
      "--surface-card": n(0.985, 0.005),
      "--line-card": n(0.9, 0.012),
      "--surface-sel": oklch(0.9, grey ? 0.012 : 0.045, h),
      "--high": n(0.91, 0.008),
      "--highest": n(0.875, 0.01),
      "--border": n(0.78, 0.012),
      "--line": n(0.91, 0.01),
      "--term-bg": n(0.99, 0.004),
      "--field": n(0.995, 0.003),
      "--accent-soft": oklch(0.9, grey ? 0.012 : 0.045, h),
    });
    t["--fg"] = readable(0.24, 0.012, h, [t["--bg"], t["--panel"], t["--highest"]], 7);
    t["--fg-2"] = readable(0.42, 0.015, h, [t["--bg"], t["--panel"], t["--surface-sel"]], 4.5);
    t["--muted"] = readable(0.53, 0.012, h, [t["--bg"], t["--panel"], t["--surface-card"]], 4.5);
    t["--accent"] = readable(0.5, Math.min(0.17, Math.max(grey ? 0.02 : 0.08, sc)), h, [t["--bg"], t["--panel"], t["--surface-card"]], 4.5);
    t["--on-accent"] = readable(0.99, 0.01, h, [t["--accent"]], 4.5);
    t["--tertiary"] = oklch(0.52, 0.1, (h + 60) % 360);
    Object.assign(t, LIGHT_FIXED);
  }
  return t;
}

// ---- terminal colours ----------------------------------------------------------------------------------------

/** The terminal palette before themes (dark, blue). */
export const DEFAULT_TERM = {
  background: "#0c141e",
  foreground: "#e1e2e8",
  cursor: "#9fcafc",
  cursorAccent: "#0c141e",
  selectionBackground: "#34618e66",
  black: "#1d2024",
  red: "#ed919e",
  green: "#76ba87",
  yellow: "#b8ad4f",
  blue: "#82aee8",
  magenta: "#bb9fe6",
  cyan: "#59b8cd",
  white: "#d2d4da",
  brightBlack: "#5c5e64",
  brightRed: "#fcb4bd",
  brightGreen: "#90d6a1",
  brightYellow: "#d4c867",
  brightBlue: "#a2c9fe",
  brightMagenta: "#d5baff",
  brightCyan: "#76d4e9",
  brightWhite: "#eff0f7",
};

/** Light terminal: every colour PowerShell and PSReadLine use stays at 4.5:1 or more on the light background
 *  (white/brightWhite are dark here because PowerShell writes plain text and operators in them). */
const LIGHT_ANSI = {
  black: "#2b3038",
  red: "#b3261e",
  green: "#22692c",
  yellow: "#7a5500",
  blue: "#1d58b8",
  magenta: "#8a3aa8",
  cyan: "#0c6a82",
  white: "#4b515c",
  brightBlack: "#5a606b",
  brightRed: "#a4221b",
  brightGreen: "#1d5c26",
  brightYellow: "#664700",
  brightBlue: "#174a9c",
  brightMagenta: "#74308e",
  brightCyan: "#0a5a6e",
  brightWhite: "#2b3038",
};

export function termTheme(color, tone) {
  if (isColorTheme(color)) return { ...COLOR_THEMES.themes[color][tone].term };
  const t = tokens(color, tone);
  if (tone === "dark") {
    if (seedOf(color) === PRESETS[0][2]) return { ...DEFAULT_TERM };
    return {
      ...DEFAULT_TERM,
      background: t["--term-bg"],
      foreground: t["--fg"],
      cursor: t["--accent"],
      cursorAccent: t["--term-bg"],
      selectionBackground: t["--accent-soft"] + "aa",
      black: t["--panel"],
    };
  }
  return {
    background: t["--term-bg"],
    foreground: t["--fg"],
    cursor: t["--accent"],
    cursorAccent: t["--term-bg"],
    selectionBackground: t["--accent-soft"] + "cc",
    ...LIGHT_ANSI,
  };
}

/** Search highlight colours for the find bar, by terminal tone. */
export function findColors(tone) {
  return tone === "light"
    ? { matchBackground: "#b9d3f5", matchBorder: "#7aa3d8", matchOverviewRuler: "#1d58b8", activeMatchBackground: "#f3d58a", activeMatchBorder: "#7a5500", activeMatchColorOverviewRuler: "#7a5500" }
    : { matchBackground: "#34618e", matchBorder: "#34618e", matchOverviewRuler: "#9fcafc", activeMatchBackground: "#8a6d1d", activeMatchBorder: "#e1bd5c", activeMatchColorOverviewRuler: "#e1bd5c" };
}

// ---- settings → what to show ---------------------------------------------------------------------------------

export const DEFAULT_THEME = {
  mode: "dark",
  color: "blue",
  term_tone: "match",
  material: "solid",
  chrome_opacity: 0.72,
  terminal_opacity: 1,
  wallpaper: "",
  icons: "character",
  wallpaper_seed: "",
  wallpaper_dim: 40,
  wallpaper_blur: 0,
  wallpaper_fit: "cover",
};

export const WALLPAPER_FITS = ["cover", "contain", "tile", "center"];

/** A checked copy of `[theme]` (bad values back to defaults). */
export function cleanTheme(t) {
  const d = DEFAULT_THEME;
  const x = { ...d, ...(t || {}) };
  if (Object.hasOwn(OLD_IDS, x.color)) x.color = OLD_IDS[x.color];
  const num = (v, lo, hi, def) => (typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : def);
  return {
    mode: ["dark", "light", "system"].includes(x.mode) ? x.mode : d.mode,
    color: PRESETS.some((p) => p[0] === x.color) || isHex(x.color) || isColorTheme(x.color) || x.color === "wallpaper" ? x.color : d.color,
    term_tone: ["match", "dark", "light"].includes(x.term_tone) ? x.term_tone : d.term_tone,
    material: ["solid", "glass"].includes(x.material) ? x.material : d.material,
    chrome_opacity: num(x.chrome_opacity, 0.25, 1, d.chrome_opacity),
    terminal_opacity: num(x.terminal_opacity, 0.5, 1, d.terminal_opacity),
    wallpaper: typeof x.wallpaper === "string" && /^wallpaper\.(png|jpe?g|webp)$/.test(x.wallpaper) ? x.wallpaper : "",
    icons: ["character", "logo"].includes(x.icons) ? x.icons : d.icons,
    wallpaper_seed: isHex(x.wallpaper_seed) ? x.wallpaper_seed.toLowerCase() : "",
    wallpaper_dim: Math.round(num(x.wallpaper_dim, 0, 100, d.wallpaper_dim)),
    wallpaper_blur: Math.round(num(x.wallpaper_blur, 0, 20, d.wallpaper_blur)),
    wallpaper_fit: WALLPAPER_FITS.includes(x.wallpaper_fit) ? x.wallpaper_fit : d.wallpaper_fit,
  };
}

/** How the picture sits in the window (Aynx's four), its blur and the black over it, as CSS values. A blurred
 *  picture is drawn 4 % larger: blur mixes in transparency at the edges, which would show as a soft frame. */
export function wallpaperLayer(t) {
  const fit = {
    cover: { size: "cover", repeat: "no-repeat", position: "center" },
    contain: { size: "contain", repeat: "no-repeat", position: "center" },
    tile: { size: "auto", repeat: "repeat", position: "top left" },
    center: { size: "auto", repeat: "no-repeat", position: "center" },
  }[t.wallpaper_fit] || { size: "cover", repeat: "no-repeat", position: "center" };
  const blur = t.wallpaper_blur;
  return {
    ...fit,
    filter: blur > 0 ? `blur(${blur}px)` : "",
    transform: blur > 0 ? "scale(1.04)" : "",
    dim: `rgba(0, 0, 0, ${(t.wallpaper_dim / 100).toFixed(2)})`,
  };
}

/** A dark terminal over a light window (or the reverse) mixes into grey that neither text colour can be read on:
 *  then it stays at least 90 % opaque. */
export const termOpacity = (t, mode, tone) => (mode === tone ? t.terminal_opacity : Math.max(0.9, t.terminal_opacity));

/**
 * Everything the page needs for a theme and the system's dark/light: CSS variables, the attributes for <html>,
 * the xterm theme and whether terminals draw a see-through background.
 */
export function resolve(theme, systemDark) {
  const t = cleanTheme(theme);
  const mode = t.mode === "system" ? (systemDark ? "dark" : "light") : t.mode;
  const tone = t.term_tone === "match" ? mode : t.term_tone;
  // "wallpaper": the colour taken from the background picture, made into a theme like a picked colour.
  const color = t.color === "wallpaper" ? t.wallpaper_seed || DEFAULT_THEME.color : t.color;
  const chrome = tokens(color, mode);
  const tile = tone === mode ? chrome : tokens(color, tone);
  const vars = { ...chrome, ...MODE_EXTRA[mode] };
  // The pane card is drawn in the terminal's tone; its header text follows that tone, not the app's.
  Object.assign(vars, {
    "--term-bg": tile["--term-bg"],
    "--tile-fg": tile["--fg"],
    "--tile-fg-2": tile["--fg-2"],
    "--tile-muted": tile["--muted"],
    "--tile-accent": tile["--accent"],
    "--tile-hover": MODE_EXTRA[tone]["--hover-2"],
    "--tile-chip-folder": tile["--chip-folder"],
    "--tile-chip-branch": tile["--chip-branch"],
    "--tile-chip-stat": tile["--chip-stat"],
    "--chrome-pct": `${Math.round(t.chrome_opacity * 100)}%`,
    "--term-opacity": String(termOpacity(t, mode, tone)),
  });
  const transparent = termOpacity(t, mode, tone) < 1;
  const xterm = termTheme(color, tone);
  // Clear but with the terminal's own colour: xterm uses it for reverse video, selection blending and OSC 11.
  if (transparent) xterm.background = xterm.background.slice(0, 7) + "00";
  return { theme: t, mode, tone, vars, xterm, transparent, find: findColors(tone) };
}

// ---- DOM -----------------------------------------------------------------------------------------------------

let media = null;
let current = null;

/**
 * Applies `theme` to the page and calls `onChange(resolved)` (also later, when Windows switches dark/light while
 * the mode is "system"). Returns the resolved theme.
 */
/** The picture layer (#wallpaper: the picture, then the black over it). Without a picture the image goes, so the
 *  decoded bitmap is dropped, not just hidden. `data-loaded` names the picture once it has loaded (smoke tests). */
function showWallpaper(wp, url, t) {
  const img = wp.firstElementChild;
  const dim = wp.lastElementChild;
  if (!url) {
    wp.hidden = true;
    img.style.backgroundImage = "none";
    delete wp.dataset.url;
    delete wp.dataset.loaded;
    return;
  }
  const L = wallpaperLayer(t);
  Object.assign(img.style, { backgroundSize: L.size, backgroundRepeat: L.repeat, backgroundPosition: L.position, filter: L.filter, transform: L.transform });
  dim.style.background = L.dim;
  if (wp.dataset.url !== url) {
    wp.dataset.url = url;
    delete wp.dataset.loaded;
    img.style.backgroundImage = `url("${url}")`;
    const probe = new Image();
    probe.onload = () => {
      if (wp.dataset.url === url) wp.dataset.loaded = url;
    };
    probe.src = url;
  }
  wp.hidden = false;
}

export function applyTheme(theme, onChange, wallpaperUrl) {
  if (!media && typeof matchMedia === "function") {
    media = matchMedia("(prefers-color-scheme: dark)");
    media.addEventListener("change", () => current && current.theme.mode === "system" && applyTheme(current.theme, current.onChange, current.wallpaperUrl));
  }
  const r = resolve(theme, media ? media.matches : true);
  const root = document.documentElement;
  root.dataset.theme = r.mode;
  root.dataset.termTone = r.tone;
  if (r.theme.material === "glass") root.dataset.material = "glass";
  else delete root.dataset.material;
  root.style.colorScheme = r.mode;
  for (const [k, v] of Object.entries(r.vars)) root.style.setProperty(k, v);
  // The backdrop exists only when something can show through: glass, a wallpaper, or see-through terminals.
  const backdrop = document.getElementById("backdrop");
  const wp = document.getElementById("wallpaper");
  const url = r.theme.wallpaper && wallpaperUrl ? wallpaperUrl(r.theme.wallpaper) : "";
  const show = r.theme.material === "glass" || !!url || r.transparent;
  if (backdrop) backdrop.hidden = !show;
  root.classList.toggle("see-through", show);
  root.classList.toggle("has-wallpaper", !!(url && show));
  if (wp) showWallpaper(wp, url && show ? url : "", r.theme);
  current = { ...r, onChange, wallpaperUrl };
  if (onChange) onChange(r);
  return r;
}
