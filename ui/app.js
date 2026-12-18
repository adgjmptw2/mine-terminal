// Page entry: shortcuts, messages from Rust, the title strip's window buttons, boot and the smoke-test bridge.
import { NOOK, send, on } from "./ipc.js";
import { S, termOptions, keyLabel, focusedPane, typingField, wsById } from "./state.js";
import { compile, LABELS } from "./keymap.js";
import { quotePath } from "./text.js";
import { notice } from "./toasts.js";
import { setNewTab, renderStatus, showAccountWarnings, initStatus, accountMenu, resetUsed, applyStatusBar, accountsArrived, setStripMerged, accountsFor } from "./statusbar.js";
import { initStrip, stripStage, hiddenTabs } from "./titlebar.js";
import { mergeUsage, putReads } from "./resets.js";
import * as P from "./panes.js";
import { characters } from "./icons.js";
import { toggleChat, chatState, redrawChat } from "./chat.js";
import { togglePipeline, pipelineState, redrawPipeline } from "./pipeline.js";
import { initAgents, onSeen, onExit as agentExited, pending as agentCheckPending, focusChanged as agentsFocusChanged, elapsedPending } from "./agents.js";
import { initHome, renderHome, clockPending } from "./home.js";
import { initWorkspaces, resetWorkspaces, addWs, switchWs, toggleSidebar, saveNow, pickFolder, renameWsById, closeWsById } from "./workspaces.js";
import { initPalette, paletteTest, openPalette } from "./palette.js";
import { initSettings, settingsChanged, openSettings, settingsOpen } from "./settings.js";
import { renderSide } from "./sidebar.js";
import { applyLook, setLookHook, themeTest, toggleThemePanel, themePanelChanged, keepPendingTheme } from "./theme-panel.js";

const btnMax = document.getElementById("btn-max");
const MAX_ICON =
  '<svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><rect x=".5" y=".5" width="9" height="9" stroke="currentColor" fill="none"></rect></svg>';
const RESTORE_ICON =
  '<svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true" fill="none" stroke="currentColor"><rect x=".5" y="2.5" width="7" height="7"></rect><path d="M2.5 2.5v-2h7v7h-2"></path></svg>';

// Shortcuts are caught before xterm sees the key, so a shortcut never also reaches the shell.
document.addEventListener(
  "keydown",
  (ev) => {
    // A dialog is open: keys belong to it. One still aimed at a terminal behind it (focus left there) goes nowhere.
    const modal = document.querySelector(".modal-back");
    if (modal) {
      if (!modal.contains(ev.target)) {
        ev.preventDefault();
        ev.stopPropagation();
      }
      return;
    }
    if (ev.isComposing || ev.keyCode === 229) return;
    const action = S.keymap.find(ev);
    // Typing in a field (the chat, a dialog's box): only the chat's own toggle is a shortcut there.
    if (typingField(ev.target) && action !== "toggle-chat") return;
    if (!action) return;
    ev.preventDefault();
    ev.stopPropagation();
    P.run(action);
  },
  true,
);

// ---- messages from Rust -----------------------------------------------------------------------------

function warn(problems) {
  if (problems.length) notice(null, problems.slice(0, 4).join("\n"), "warn");
}

const paneOf = (m) => (m.id !== undefined ? S.panes.get(m.id) : null);

on("o", (m) => {
  const pane = paneOf(m);
  if (pane) pane.write(m.d);
  else send({ t: "ack", id: m.id, n: 0 });
});
on("paste", (m) => {
  const pane = paneOf(m);
  if (pane) pane.pasteText(m.text);
});
// The exit notice waits for "eof" so the shell's last output is written first.
on("exit", (m) => {
  const pane = paneOf(m);
  if (!pane) return;
  pane.exitCode = m.code;
  if (pane.eof) P.finishExit(pane);
});
on("eof", (m) => {
  const pane = paneOf(m);
  if (!pane) return;
  pane.eof = true;
  if (pane.exitCode !== undefined) P.finishExit(pane);
});
on("spawn-failed", (m) => {
  const pane = paneOf(m);
  if (!pane) return;
  pane.ended = true;
  pane.term.write(`\x1b[31m${pane.agent ? "" : "셸을 "}못 열었습니다: ${m.error}\x1b[0m\r\n\x1b[90m[Enter로 닫기]\x1b[0m`);
  agentExited(pane); // state → ended: header, tab, side and home redraw like any other exit
  P.renderHead(pane);
});
on("config", (m) => {
  S.config = m.config;
  // A slider still waiting to be saved keeps its value (its save follows); the rest is the file's.
  S.config.theme = keepPendingTheme(S.config.theme);
  S.keymap = compile(S.config.keys);
  applyLook();
  applyStatusBar();
  for (const p of S.panes.values()) p.applyOptions(termOptions());
  settingsChanged();
  themePanelChanged();
  renderHome();
  document.getElementById("new-tab").title = `새 탭 (${keyLabel("new-tab")})`;
  warn([...(m.warnings || []), ...S.keymap.problems]);
});
on("accounts", (m) => {
  accountsArrived(m);
  renderStatus();
  renderSide();
  renderHome();
  settingsChanged();
  showAccountWarnings(m.warnings);
});
on("stats", (m) => S.hooks.stats && S.hooks.stats(m));
S.hooks.paneHead = (pane) => P.renderHead(pane);
on("pane-accounts", (m) => {
  const pane = paneOf(m);
  if (!pane) return;
  // A PowerShell tab that takes later picks of its workspace at its next claude/codex (Rust's accounts::SHELL_SETUP)
  // shows the workspace's accounts as they are now (a pick made while it was starting is the one it will use).
  pane.follows = !!m.follows;
  const mine = { claude: m.claude, codex: m.codex };
  const now = pane.follows ? accountsFor(wsById(pane.tab.ws)) : mine;
  // A workspace pick that is no longer listed: Rust fell back to its own, so show what it used.
  const listed = (v) => S.accounts.list.some((a) => a.vendor === v && a.name === (wsById(pane.tab.ws)?.accounts || {})[v]);
  pane.accounts = { claude: listed("claude") ? now.claude : mine.claude, codex: listed("codex") ? now.codex : mine.codex };
  pane.cwd = m.cwd || null;
  pane.folder = m.folder || null;
  pane.branch = m.branch || null;
  P.renderHead(pane);
  if (pane.tab.focus === pane.id) renderStatus();
  if (pane.branch) S.wsBranch.set(pane.tab.ws, pane.branch);
  renderSide();
});
on("pane-branch", (m) => {
  const pane = paneOf(m);
  if (!pane) return;
  pane.branch = m.branch || null;
  P.renderHead(pane);
  // No longer a repository (.git removed): the workspace keeps a branch only if another of its panes has one.
  const other = [...S.panes.values()].find((p) => p.tab && p.tab.ws === pane.tab.ws && p.branch);
  if (other) S.wsBranch.set(pane.tab.ws, pane.branch || other.branch);
  else S.wsBranch.delete(pane.tab.ws);
  renderSide();
});
on("pane-stats", (m) => {
  for (const s of m.list || []) {
    const pane = S.panes.get(s.id);
    if (!pane) continue;
    pane.stat = s.mem ? { cpu: s.cpu, mem: s.mem } : null;
    P.renderHead(pane);
  }
  if (S.hooks.paneStats) S.hooks.paneStats(m);
});
function showUsage() {
  S.usage = mergeUsage(S.headroomUsage, S.resets);
  renderStatus();
  renderSide();
  renderHome();
}
on("usage", (m) => {
  S.headroomUsage = m.list || [];
  showUsage();
});
on("resets", (m) => {
  S.resets = putReads(S.resets, m.list);
  showUsage();
  if (S.hooks.resets) S.hooks.resets(m);
});
on("reset-used", (m) => resetUsed(m));
on("account-added", (m) => {
  const p = P.newTab();
  if (!p) {
    focusedPane() && focusedPane().focus();
    return;
  }
  // The new folder has no sign-in yet: start the tool's own login in the new tab.
  if (!NOOK.smoke) send({ t: "input", id: p.id, d: m.login + "\r" });
  if (S.hooks.accountAdded) S.hooks.accountAdded(m, p);
});
on("account-error", (m) => {
  notice(null, `계정을 못 만들었습니다: ${m.error}`);
  if (focusedPane()) focusedPane().focus();
});
// A dialog already open (e.g. a close question) answers first; a second Alt+F4 within 5 s still closes (Rust side).
on("close-requested", () => {
  if (document.querySelector(".modal-back")) send({ t: "close-cancelled" });
  else P.closeWindow();
});
on("drop", (m) => {
  const r = window.devicePixelRatio || 1;
  const target = document.elementFromPoint(m.x / r, m.y / r);
  // On the pipeline panel: pictures for the room's message box, not paths for a terminal.
  if (target && target.closest("#pipeline")) {
    if (S.hooks.pipelineDrop) S.hooks.pipelineDrop(m.paths);
    return;
  }
  const el = target && target.closest(".pane");
  const p = el ? S.panes.get(Number(el.dataset.id)) : focusedPane();
  if (p && !p.ended && m.paths.length) {
    send({ t: "input", id: p.id, d: m.paths.map(quotePath).join(" ") });
    P.focusPane(p.id);
  }
});
on("win", (m) => {
  document.body.classList.toggle("maximized", !!m.maximized);
  document.body.classList.toggle("focused", !!m.focused);
  // No cursor blinking while nook is behind other windows (saves redraws while gaming).
  for (const p of S.panes.values()) p.setBlink(!!m.focused);
  agentsFocusChanged();
  btnMax.innerHTML = m.maximized ? RESTORE_ICON : MAX_ICON;
  btnMax.title = m.maximized ? "이전 크기로" : "최대화";
  btnMax.setAttribute("aria-label", btnMax.title);
  if (m.focused) {
    if (S.activeTab) S.activeTab.el.classList.remove("bell");
    onSeen(focusedPane());
    const p = focusedPane();
    if (p && !document.querySelector(".modal-back") && !typingField(document.activeElement)) p.focus();
  }
});

// ---- title strip ------------------------------------------------------------------------------------

document.getElementById("btn-min").addEventListener("click", () => send({ t: "win", op: "min" }));
btnMax.addEventListener("click", () => send({ t: "win", op: "toggle-max" }));
document.getElementById("btn-close").addEventListener("click", () => P.closeWindow());
const newTabBtn = document.getElementById("new-tab");
newTabBtn.addEventListener("click", () => P.newTab());
document.getElementById("chat-btn").addEventListener("click", () => toggleChat());
document.getElementById("pipe-btn").addEventListener("click", () => togglePipeline());
newTabBtn.title = `새 탭 (${keyLabel("new-tab")})`;
P.initTabStrip();
initStrip({ merge: setStripMerged, more: P.showHiddenTabs });
/** Whether a press on `el` in the title strip moves the window. Never on a button: dragging takes the mouse, so the
 *  button would never get its click (the chat button did, 12/10). */
export const startsDrag = (el) => !el.closest("button, #caption, .tab, #strip-usage, input");
document.getElementById("titlebar").addEventListener("mousedown", (ev) => {
  if (ev.button !== 0) return;
  if (!startsDrag(ev.target)) return;
  const edge = ev.target.dataset && ev.target.dataset.edge;
  if (edge) {
    send({ t: "resize-edge", dir: edge });
    return;
  }
  ev.preventDefault();
  if (ev.detail >= 2) send({ t: "win", op: "toggle-max" });
  else send({ t: "drag" });
});
document.getElementById("titlebar").addEventListener("mouseup", (ev) => {
  // Not from the tab close button or the rename box (focusing the terminal would end the rename).
  if (!ev.target.closest(".x, input")) focusedPane() && focusedPane().focus();
});

async function boot() {
  if (NOOK.hasPretendard) document.body.classList.add("pretendard");
  // Colours first, so the first panes start with them (the window shows only after "ready").
  let drawnCharacters = characters();
  setLookHook((r, toneChanged) => {
    renderSide();
    renderHome();
    if (toneChanged) P.find.refresh();
    if (characters() !== drawnCharacters) {
      drawnCharacters = characters();
      P.redrawLogos();
      renderStatus();
      redrawChat();
      redrawPipeline();
    }
  });
  applyLook();
  document.body.dataset.statusBar = (S.config.terminal || {}).status_bar || "expanded";
  initPalette({ run: P.run, switchWs: (id) => switchWs(id), activateTab: (t) => P.activateTab(t) });
  S.hooks.openSettings = openSettings;
  initSettings({
    toggleSidebar: () => toggleSidebar(),
    pickFolder,
    addWs,
    renameWs: renameWsById,
    closeWs: closeWsById,
  });
  try {
    await document.fonts.load(`${termOptions().fontSize}px "Cascadia Mono"`);
  } catch {
    // Fall back to whatever the font list finds.
  }
  setNewTab(P.newTab);
  initAgents({
    render(pane) {
      P.renderHead(pane);
      P.renderTabGlyph(pane.tab);
      renderSide();
      renderHome();
    },
    goTo: (pane) => P.goToPane(pane),
    refocus: () => focusedPane() && focusedPane().focus(),
  });
  initHome({
    start: (kind) => P.newTab(kind),
    goTo: (tab) => P.activateTab(tab),
    switchWs: (id) => switchWs(id),
    addWs: () => addWs(),
    accountMenu: (vendor, el) => accountMenu(vendor, el),
  });
  let first;
  try {
    first = initWorkspaces();
  } catch (e) {
    // A saved state the page cannot use must never leave nook without a window: start fresh (the file is
    // rewritten on the next change).
    send({ t: "log", msg: `workspaces not restored: ${(e && e.stack) || e}` });
    first = resetWorkspaces();
  }
  initStatus();
  showAccountWarnings(S.accounts.warnings);
  requestAnimationFrame(() => requestAnimationFrame(() => send({ t: "ready" })));
  warn([...(NOOK.warnings || []), ...S.keymap.problems]);
  if (NOOK.smoke) {
    const m = await import("./smoke.js");
    m.run(NOOK.smoke, first, send, {
      newTab: P.newTab,
      splitFocused: P.splitFocused,
      closePane: P.closePane,
      run: P.run,
      panes: S.panes,
      tabs: S.tabs,
      active: () => S.activeTab,
      focused: () => focusedPane(),
      accounts: () => S.accounts,
      statusText: () => document.getElementById("acct-btn").textContent,
      onAccountAdded: (fn) => (S.hooks.accountAdded = fn),
      stats: () =>
        new Promise((resolve) => {
          S.hooks.stats = (m) => {
            S.hooks.stats = null;
            resolve(m);
          };
          send({ t: "stats" });
        }),
      closeTab: (tab) => P.removeTabNow(tab),
      activate: (tab) => P.activateTab(tab),
      state: S,
      ws: { add: addWs, switchTo: switchWs, toggle: toggleSidebar, save: saveNow },
      theme: { ...themeTest, toggle: toggleThemePanel },
      palette: { ...paletteTest, open: openPalette },
      settings: { open: openSettings, isOpen: settingsOpen },
      home: { clockPending },
      chat: { toggle: toggleChat, state: chatState },
      pipeline: { toggle: togglePipeline, state: pipelineState },
      startsDrag,
      strip: { stage: stripStage, hidden: hiddenTabs },
      agents: { pending: agentCheckPending, elapsedPending, newTab: P.newTab, split: P.splitFocused, goTo: P.goToPane },
    });
  }
}

window.addEventListener("error", (e) => send({ t: "log", msg: `page error: ${e.message} @${e.filename}:${e.lineno}` }));
window.addEventListener("unhandledrejection", (e) => send({ t: "log", msg: `page rejection: ${e.reason}` }));
// LABELS is re-exported for smoke tests that list actions.
export { LABELS };
boot();
