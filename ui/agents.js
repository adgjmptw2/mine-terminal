// Agent panes at run time: one state machine per pane (agent-state.js), the single timer that runs their checks
// (only while a check is due — none while every agent is idle or waiting), and what a change shows: header chip,
// tab glyph, side panel, and a toast + taskbar flash when the user is not looking at that pane.
import { S } from "./state.js";
import { send } from "./ipc.js";
import { AgentState, classify, nextMinuteDelay, stateLabel, formatDuration } from "./agent-state.js";
import { toast } from "./toasts.js";
import { logo } from "./icons.js";

export const AGENT_LABEL = { claude: "Claude Code", codex: "Codex", agy: "agy", opencode: "OpenCode" };
export const isAgent = (kind) => Object.hasOwn(AGENT_LABEL, kind || "");

const now = () => performance.now();
let timer = null;
let cb = { render() {}, goTo() {} };

/** `render(pane)` redraws its header, tab and the side; `goTo(pane)` shows and focuses it. */
export function initAgents(callbacks) {
  cb = callbacks;
}

/** Gives an agent pane its state machine (a shell gets none). */
export function attach(pane) {
  pane.agent = isAgent(pane.kind) ? new AgentState(pane.kind, now) : null;
}

/** On screen, in front, window focused: no toast needed. */
const watched = (pane) => pane.tab === S.activeTab && pane.tab.ws === S.activeWs && document.body.classList.contains("focused");
/** …and the keyboard is in it: finishing there is not news. */
const attended = (pane) => watched(pane) && pane.tab.focus === pane.id;

function changedState(pane) {
  const st = pane.agent.shown;
  cb.render(pane);
  if ((st === "waiting" || st === "finished") && !watched(pane)) notify(pane, st);
  else if (st !== "waiting" && st !== "finished") dismiss(pane.id);
  scheduleElapsed();
}

export function onInput(pane, d) {
  if (!pane.agent) return;
  let changed = false;
  // Enter while the screen asks something is an answer, not a new request (a trust question accepted with
  // ↓ Enter before the first check had seen it).
  if (d.endsWith("\r") && pane.agent.state !== "waiting" && pane.agent.state !== "ended" && classify(pane.kind, pane.tailLines(16)) === "waiting") {
    changed = pane.agent.set("waiting");
  }
  if (pane.agent.input(d) || changed) changedState(pane);
  schedule();
}

export function onOutput(pane) {
  if (!pane.agent) return;
  pane.agent.output();
  schedule();
}

export function onResize(pane) {
  if (pane.agent) pane.agent.resized();
}

export function onTitle(pane, t) {
  if (!pane.agent) return;
  if (pane.agent.title(t)) changedState(pane);
  schedule();
}

export function onBell(pane) {
  if (!pane.agent) return;
  pane.agent.bell();
  schedule();
}

export function onExit(pane) {
  if (pane.agent && pane.agent.exited()) changedState(pane);
}

/** The user looked at the pane. */
export function onSeen(pane) {
  if (pane && pane.agent && pane.agent.seen()) changedState(pane);
  if (pane) dismiss(pane.id);
}

export function forget(pane) {
  dismiss(pane.id);
  pane.agent = null;
  schedule();
  scheduleElapsed();
}

function schedule() {
  clearTimeout(timer);
  timer = null;
  let next = Infinity;
  for (const p of S.panes.values()) if (p.agent && p.agent.deadline != null) next = Math.min(next, p.agent.deadline);
  if (next !== Infinity) timer = setTimeout(checks, Math.max(0, next - now()));
}

function checks() {
  timer = null;
  const t = now();
  for (const p of S.panes.values()) {
    if (!p.agent || p.agent.deadline == null || p.agent.deadline > t) continue;
    if (p.agent.scan(p.tailLines(16), attended(p))) changedState(p);
  }
  schedule();
}

/** Whether a check is pending (tests: nothing runs while all agents rest). */
export const pending = () => timer !== null;

// ---- minutes shown next to "작업 중" / "확인 대기" --------------------------------------------------------------

let elapsedTimer = null;
const focused = () => document.body.classList.contains("focused");
const showingTime = () => [...S.panes.values()].filter((p) => p.agent && p.agent.elapsedFrom != null);

/** One timer, set for the next minute any running or waiting agent's number changes; none while nook is behind
 *  other windows or no agent shows a number. */
function scheduleElapsed() {
  clearTimeout(elapsedTimer);
  elapsedTimer = null;
  if (!focused()) return;
  const delay = nextMinuteDelay(showingTime().map((p) => p.agent), now());
  if (delay != null) elapsedTimer = setTimeout(elapsedTick, delay);
}

function elapsedTick() {
  elapsedTimer = null;
  for (const p of showingTime()) cb.render(p);
  scheduleElapsed();
}

/** nook came to the front or went behind: numbers catch up at once, and the timer runs only in front. */
export function focusChanged() {
  if (focused()) for (const p of showingTime()) cb.render(p);
  scheduleElapsed();
}

/** Whether the minutes timer is set (tests). */
export const elapsedPending = () => elapsedTimer !== null;

// ---- toasts ---------------------------------------------------------------------------------------------------

const open = new Map();

function dismiss(id) {
  const close = open.get(id);
  if (close) close();
  open.delete(id);
}

function notify(pane, st) {
  dismiss(pane.id);
  const ws = S.workspaces.find((w) => w.id === pane.tab.ws);
  const close = toast({
    icon: logo(pane.kind, 22),
    title: `${AGENT_LABEL[pane.kind]}${ws ? ` · ${ws.name}` : ""}`,
    body: st === "waiting" ? "확인 대기" : "작업 끝",
    kind: st === "waiting" ? "agent-wait" : "agent-done",
    timeout: st === "waiting" ? 15000 : 8000,
    actions: [
      { label: "보기", primary: true, run: () => cb.goTo(pane) },
      { label: "나중에", run: () => cb.refocus && cb.refocus() },
    ],
  });
  open.set(pane.id, close);
  if (!document.body.classList.contains("focused") && ((S.config.terminal || {}).bell_flash ?? true)) send({ t: "attention" });
}

const ORDER = ["waiting", "finished", "running"];

/** The pane with the strongest state among `panes` (waiting > finished > running; the longest at it first), or null. */
export function strongestPane(panes) {
  let best = null;
  for (const p of panes) {
    const s = p && p.agent && p.agent.shown;
    if (!ORDER.includes(s)) continue;
    if (!best) {
      best = p;
      continue;
    }
    const d = ORDER.indexOf(s) - ORDER.indexOf(best.agent.shown);
    if (d < 0 || (d === 0 && (p.agent.elapsedFrom ?? Infinity) < (best.agent.elapsedFrom ?? Infinity))) best = p;
  }
  return best;
}

/** What a row shows for `panes`: the strongest state, its text with minutes ("작업 중 3분"), and for "끝남" how
 *  long the work took (a tooltip); null when no agent there is doing anything. */
export function shownState(panes) {
  const p = strongestPane(panes);
  if (!p) return null;
  const a = p.agent;
  return { state: a.shown, label: stateLabel(a, now()), title: a.shown === "finished" ? formatDuration(a.lastDuration) : "" };
}

/** The strongest state among `panes` (waiting > finished > running), or null. */
export function strongest(panes) {
  const p = strongestPane(panes);
  return p ? p.agent.shown : null;
}
