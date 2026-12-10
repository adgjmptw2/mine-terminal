// Dev-only (used by scripts/gen-aynx-themes.mjs): Aynx's theme colours (MD3 roles from SchemeTonalSpot, its applied
// chrome and its 21 terminal colours) onto nook's CSS variables, with nook's readability floors applied on top:
// text 7:1 / 4.5:1 on the surfaces it sits on, and on a light terminal every ANSI colour PowerShell uses at 4.5:1.
import { contrast, hexToRgb, rgbToHex, nudge } from "../ui/color.js";

const mix = (a, b, t) => rgbToHex(hexToRgb(a).map((x, i) => x * (1 - t) + hexToRgb(b)[i] * t));

/** nook's variables for one theme and mode. `m3`: Aynx `m3Tokens` (--m3-* and --chip-*); `chrome`: Aynx's applied
 *  chrome (accent, bg, bg_panel, fg, border, err, ok, warn); `term`: its xterm theme. */
export function varsFrom(m3, chrome, term, mode) {
  const r = (k) => m3[`--m3-${k}`];
  const light = mode === "light";
  const v = {
    "--bg": chrome.bg,
    "--panel": chrome.bg_panel,
    "--surface-low": r("surface-container-low"),
    "--surface-card": light ? r("surface-container-lowest") : chrome.bg_panel,
    "--line-card": r("surface-container-highest"),
    "--surface-sel": mix(r("surface-container-high"), r("primary-container"), light ? 0.5 : 0.35),
    "--high": r("surface-container-high"),
    "--highest": r("surface-container-highest"),
    "--fg": chrome.fg,
    "--fg-2": r("on-surface-variant"),
    "--muted": r("outline"),
    "--accent": chrome.accent,
    "--on-accent": r("on-primary"),
    "--accent-soft": r("secondary-container"),
    "--tertiary": r("tertiary"),
    "--border": chrome.border,
    "--line": mix(chrome.bg_panel, chrome.border, 0.35),
    "--err": chrome.err,
    "--ok": chrome.ok,
    "--warn": chrome.warn,
    "--term-bg": term.background,
    "--field": term.background,
    "--chip-folder": m3["--chip-folder"],
    "--chip-branch": m3["--chip-branch"],
    "--chip-stat": r("outline"),
  };
  // nook's floors (ui/tests/theme.test.mjs): the colours stay Aynx's; only lightness moves where a floor is missed.
  const on = [v["--bg"], v["--panel"]];
  v["--fg"] = nudge(v["--fg"], [...on, v["--highest"], v["--term-bg"]], 7);
  v["--fg"] = nudge(v["--fg"], [v["--surface-sel"]], 4.5);
  v["--fg-2"] = nudge(v["--fg-2"], on, 4.5);
  v["--muted"] = nudge(v["--muted"], [...on, v["--surface-card"]], 4.5);
  for (const k of ["--accent", "--err", "--ok", "--warn", "--chip-folder", "--chip-branch", "--chip-stat"]) v[k] = nudge(v[k], on, 4.5);
  v["--on-accent"] = nudge(v["--on-accent"], [v["--accent"]], 4.5);
  return v;
}

const ANSI = ["foreground", "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite"];

/** Aynx's terminal colours; on a light background every colour PowerShell writes in reaches 4.5:1 (white and
 *  bright white become greys there, as in nook's own light terminal). */
export function termFrom(term, mode, fg) {
  const t = { ...term, foreground: fg };
  if (contrast(t.foreground, t.background) < 7) t.foreground = nudge(t.foreground, [t.background], 7);
  if (mode === "light") for (const k of ANSI) t[k] = nudge(t[k], [t.background], 4.5);
  return t;
}
