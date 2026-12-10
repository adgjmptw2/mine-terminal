// State shared by the page's modules: settings, tabs and panes, accounts, usage.
import { NOOK } from "./ipc.js";
import { compile } from "./keymap.js";

export const S = {
  config: NOOK.config || { terminal: {}, keys: {} },
  keymap: null,
  fontDelta: 0,
  tabs: [],
  panes: new Map(),
  activeTab: null,
  mru: [],
  nextPaneId: 1,
  nextTabId: 1,
  accounts: window.__NOOK_ACCOUNTS || { list: [], selected: {}, warnings: [], overriding: [] },
  /** What the page shows: Headroom's numbers, with fresher Codex reads merged in (ui/resets.js). */
  usage: [],
  /** Headroom's numbers as they came. */
  headroomUsage: [],
  /** GPT resets per Codex account, as Codex last said: [{ vendor, name, count, expires_at, title, windows, error }] */
  resets: [],
  /** The theme as shown (ui/theme.js `resolve`): mode, tone, xterm colours, see-through. */
  look: null,
  /** Bumped when the background picture changes (the page's image cache). */
  wallpaperV: Date.now(),
  /** { name, url }: the page the picture `name` came from when the random button fetched it; this run only. */
  wallpaperSource: null,
  /** A random picture is being fetched. */
  wallpaperFetching: false,
  /** [{ id, name, path, color, activeTab (runtime tab id), pending (saved tabs not opened yet this run) }] */
  workspaces: [],
  /** The last git branch reported for each workspace (kept when its tabs are closed). */
  wsBranch: new Map(),
  activeWs: null,
  sidebarExpanded: false,
  /** changed(): tabs or layout changed (redraw the side, save soon); side(): only redraw the side. Smoke hooks. */
  hooks: { accountAdded: null, stats: null, paneStats: null, changed: null, side: null, home: null, homeVis: null, openSettings: null, themeUi: null },
};
S.keymap = compile(S.config.keys);

export function termOptions() {
  const t = S.config.terminal || {};
  return {
    // The sideloaded ConPTY (Windows Terminal's) wraps and reflows like Windows 11's, so xterm should not apply
    // its old-ConPTY wrapping heuristics and may reflow on resize (xterm keys this on build 21376).
    build: NOOK.conptySideloaded ? Math.max(NOOK.build || 0, 22621) : NOOK.build || 19045,
    fontFamily: t.font_family || '"Cascadia Mono", Consolas, "Malgun Gothic", monospace',
    fontSize: Math.max(6, (t.font_size || 14) + S.fontDelta),
    lineHeight: t.line_height || 1,
    scrollback: t.scrollback ?? 10000,
    cursorBlink: t.cursor_blink ?? true,
    osc52: t.osc52 ?? true,
    ctrlCCopies: t.ctrl_c_copies ?? true,
    copyOnSelect: t.copy_on_select ?? false,
    theme: S.look ? S.look.xterm : undefined,
    transparent: S.look ? S.look.transparent : false,
  };
}

export const keyLabel = (action) => S.keymap.shown(action)[0] || "";

export const wsById = (id) => S.workspaces.find((w) => w.id === id);

/** A field the user types into (not a terminal's own hidden textarea): shortcuts and refocusing leave it alone. */
export const typingField = (el) => !!el && (el.tagName === "INPUT" || (el.tagName === "TEXTAREA" && !el.classList.contains("xterm-helper-textarea")));
export const wsTabs = (id = S.activeWs) => S.tabs.filter((t) => t.ws === id);
export const changed = () => S.hooks.changed && S.hooks.changed();
export const sideChanged = () => S.hooks.side && S.hooks.side();

export function focusedPane(tab = S.activeTab) {
  return tab ? S.panes.get(tab.focus) : null;
}

export const esc = (s) =>
  String(s ?? "").replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/** Redraws inside `root` with `draw()` and puts the keyboard back on the same control (found again by its tag and
 *  data-* attributes), so a redraw under a focused slider or button does not drop the focus. */
export function keepFocus(root, draw) {
  const a = document.activeElement;
  const sel = a && a !== root && root.contains(a) ? focusSel(a) : null;
  draw();
  if (sel && !root.contains(a)) root.querySelector(sel)?.focus({ preventScroll: true });
}

function focusSel(el) {
  const attrs = Object.entries(el.dataset);
  if (!attrs.length) return null;
  const kebab = (k) => k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
  return el.tagName.toLowerCase() + attrs.map(([k, v]) => `[data-${kebab(k)}="${CSS.escape(v)}"]`).join("");
}
