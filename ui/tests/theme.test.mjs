import test from "node:test";
import assert from "node:assert/strict";
import { tokens, termTheme, contrast, hexToOklch, oklch, PRESETS, DEFAULT_DARK, DEFAULT_TERM, cleanTheme, resolve, DEFAULT_THEME } from "../theme.js";

import { COLOR_THEMES as AYNX } from "../color-themes.js";
const SEEDS = [...PRESETS.map((p) => p[0]), ...Object.keys(AYNX.themes), "#000000", "#ffffff", "#ff0000", "#00ff00", "#0000ff", "#808080", "#ffff00"];

test("Aynx's Ocean is nook's old default, to the digit", () => {
  assert.deepEqual(tokens("ocean", "dark"), { ...tokens("blue", "dark"), ...tokens("ocean", "dark") });
  assert.equal(tokens("ocean", "dark")["--bg"], DEFAULT_DARK["--bg"]);
  assert.equal(tokens("ocean", "dark")["--accent"], DEFAULT_DARK["--accent"]);
  assert.equal(termTheme("ocean", "dark").background, DEFAULT_TERM.background);
  assert.equal(AYNX.families.map((f) => f.variants.length).join(), "6,7,3");
});

test("a colour taken from the wallpaper is a theme like a picked colour", () => {
  const r = resolve({ color: "wallpaper", wallpaper_seed: "#C05030" }, true);
  assert.equal(r.theme.wallpaper_seed, "#c05030");
  assert.deepEqual(r.xterm, termTheme("#c05030", "dark"));
  assert.equal(resolve({ color: "wallpaper" }, true).vars["--bg"], DEFAULT_DARK["--bg"], "no colour yet: the default");
});

test("the default is the palette nook had before themes", () => {
  assert.deepEqual(tokens("blue", "dark"), DEFAULT_DARK);
  assert.deepEqual(termTheme("blue", "dark"), DEFAULT_TERM);
  const r = resolve(DEFAULT_THEME, true);
  assert.equal(r.mode, "dark");
  assert.equal(r.transparent, false);
  assert.equal(r.xterm.background, "#0c141e");
  assert.equal(r.vars["--term-bg"], "#0c141e");
});

test("oklch round trip", () => {
  for (const hex of ["#9fcafc", "#101418", "#e1e2e8", "#feb868"]) {
    const [L, C, H] = hexToOklch(hex);
    assert.equal(oklch(L, C, H), hex);
  }
});

for (const mode of ["dark", "light"]) {
  test(`readable text in ${mode} for every preset and odd custom colours`, () => {
    for (const seed of SEEDS) {
      const t = tokens(seed, mode);
      const where = `${seed} ${mode}`;
      const atLeast = (a, b, min, what) => assert.ok(contrast(t[a], t[b]) >= min, `${where}: ${what} ${t[a]} on ${t[b]} = ${contrast(t[a], t[b]).toFixed(2)}`);
      for (const bg of ["--bg", "--panel"]) {
        atLeast("--fg", bg, 7, "fg");
        atLeast("--fg-2", bg, 4.5, "fg-2");
        atLeast("--muted", bg, 4.5, "muted");
        atLeast("--accent", bg, 4.5, "accent");
        for (const c of ["--err", "--ok", "--warn", "--chip-folder", "--chip-branch", "--chip-stat"]) atLeast(c, bg, 4.5, c);
      }
      atLeast("--muted", "--surface-card", 4.5, "muted on card");
      atLeast("--fg", "--surface-sel", 4.5, "fg on selected row");
      atLeast("--on-accent", "--accent", 4.5, "on-accent");
      atLeast("--fg", "--term-bg", 7, "fg on terminal");
    }
  });
}

test("light terminal: every ANSI colour PowerShell uses is readable", () => {
  for (const seed of SEEDS) {
    const th = termTheme(seed, "light");
    for (const k of ["foreground", "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite"]) {
      assert.ok(contrast(th[k], th.background) >= 4.5, `${seed}: ${k} ${th[k]} on ${th.background} = ${contrast(th[k], th.background).toFixed(2)}`);
    }
  }
});

test("bad settings fall back", () => {
  const t = cleanTheme({ mode: "neon", color: "#12", term_tone: 3, material: "metal", chrome_opacity: 9, terminal_opacity: -1, wallpaper: "..\\x.png" });
  assert.deepEqual(t, { ...DEFAULT_THEME, chrome_opacity: 1, terminal_opacity: 0.5 });
  assert.equal(cleanTheme({ color: "#AbCdEf" }).color, "#AbCdEf");
  assert.equal(cleanTheme({ wallpaper: "wallpaper.jpg" }).wallpaper, "wallpaper.jpg");
});

test("system mode follows Windows; the terminal tone can differ from the app", () => {
  assert.equal(resolve({ mode: "system" }, false).mode, "light");
  assert.equal(resolve({ mode: "system" }, true).mode, "dark");
  const r = resolve({ mode: "light", term_tone: "dark" }, true);
  assert.equal(r.tone, "dark");
  assert.equal(r.vars["--term-bg"], DEFAULT_DARK["--term-bg"]);
  assert.equal(r.vars["--tile-fg"], DEFAULT_DARK["--fg"]);
  assert.notEqual(r.vars["--fg"], DEFAULT_DARK["--fg"]);
  const see = resolve({ terminal_opacity: 0.8 }, true);
  assert.equal(see.transparent, true);
  assert.equal(see.xterm.background, "#0c141e00", "clear, but still the terminal's own colour");
  // Other tone than the window: never below 90 %.
  assert.equal(resolve({ mode: "light", term_tone: "dark", terminal_opacity: 0.5 }, true).vars["--term-opacity"], "0.9");
  assert.equal(resolve({ mode: "dark", terminal_opacity: 0.5 }, true).vars["--term-opacity"], "0.5");
});

test("an older nook's theme id reads as today's; picture settings are whole numbers in range", async () => {
  const { cleanTheme, wallpaperLayer } = await import("../theme.js");
  assert.equal(cleanTheme({ color: "aynx" }).color, "azure");
  assert.equal(AYNX.families.flatMap((f) => f.variants).includes("aynx"), false);
  assert.deepEqual(AYNX.families.map((f) => f.name), ["선명", "클래식", "흑백"]);
  const d = cleanTheme({});
  assert.deepEqual([d.wallpaper_dim, d.wallpaper_blur, d.wallpaper_fit], [40, 0, "cover"]);
  const t = cleanTheme({ wallpaper_dim: 140, wallpaper_blur: 7.6, wallpaper_fit: "stretch" });
  assert.deepEqual([t.wallpaper_dim, t.wallpaper_blur, t.wallpaper_fit], [100, 8, "cover"]);
  assert.deepEqual(wallpaperLayer(cleanTheme({ wallpaper_fit: "tile", wallpaper_dim: 25 })), {
    size: "auto", repeat: "repeat", position: "top left", filter: "", transform: "", dim: "rgba(0, 0, 0, 0.25)",
  });
  const b = wallpaperLayer(cleanTheme({ wallpaper_blur: 12, wallpaper_fit: "contain" }));
  assert.deepEqual([b.size, b.filter, b.transform], ["contain", "blur(12px)", "scale(1.04)"]);
});
