// The title strip when the tabs do not fit (user's choice, 12/10: the usage chips give way first). Stages, applied
// only while needed and measured from the strip itself (not the window width):
//   0  everything as drawn
//   1  usage chips without their text (rings only)
//   2  the chips merged into one (the fullest ring; pressing it lists them all)
//   3  tabs shrink evenly (down to MIN_TAB)
//   4  tabs still do not fit: "▾ N" lists the ones scrolled out of sight
// One ResizeObserver on the strip plus tab changes; each check reads widths once, then sets one attribute.
export const MIN_TAB = 96;
const MAX_TAB = 220;
const MIN_NATURAL = 72;
/** Going back to a roomier stage needs this much spare, so the strip does not flip at a boundary. */
export const SLACK = 16;
const DRAG_MIN = 48;

/**
 * The stage for measured widths `m`: { avail, tabsNat, tabCount, gap, chipsFull, chipsRing, chipsOne }.
 * `avail` is what the tabs and chips share; `tabsNat` the tabs at their natural widths (with gaps).
 */
export function pickStage(cur, m) {
  const tabsMin = m.tabCount * MIN_TAB + Math.max(0, m.tabCount - 1) * m.gap;
  const need = [m.tabsNat + m.chipsFull, m.tabsNat + m.chipsRing, m.tabsNat + m.chipsOne, tabsMin + m.chipsOne];
  for (let s = 0; s < need.length; s++) if (need[s] + (s < cur ? SLACK : 0) <= m.avail) return s;
  return 4;
}

let stage = 0;
/** Strip widths last seen per chip form (they depend on usage text); estimates until seen. */
const chipW = { full: 0, ring: 0, one: 0 };
let queued = false;
let titleTimer = null;
let hooks = { merge: () => {}, more: () => {} };

const bar = () => document.getElementById("titlebar");
const tabsEl = () => document.getElementById("tabs");
const strip = () => document.getElementById("strip-usage");
const moreBtn = () => document.getElementById("tabs-more");

export const stripStage = () => stage;

/** The tabs of the workspace in front. */
const shownTabs = () => [...tabsEl().children].filter((el) => el.classList.contains("tab") && !el.hidden);

/** A tab's width with its whole title and no shrinking (the title's text measured as text, not its box). */
function naturalWidth(el) {
  const title = el.querySelector(".title");
  if (!title) return el.offsetWidth;
  const r = document.createRange();
  r.selectNodeContents(title);
  const text = r.getBoundingClientRect().width;
  return Math.min(MAX_TAB, Math.max(MIN_NATURAL, Math.ceil(el.offsetWidth - title.clientWidth + text)));
}

function measure() {
  const b = bar();
  const cs = getComputedStyle(b);
  const gap = parseFloat(cs.columnGap) || 0;
  let fixed = 0;
  let items = 0;
  for (const el of b.children) {
    const ecs = getComputedStyle(el);
    if (el.hidden || ecs.position === "absolute" || ecs.display === "none") continue;
    items++;
    // Every item's side margins take room, the growing ones' too.
    fixed += (parseFloat(ecs.marginLeft) || 0) + (parseFloat(ecs.marginRight) || 0);
    if (el === tabsEl() || el === strip() || el === moreBtn() || el.id === "drag") continue;
    fixed += el.getBoundingClientRect().width;
  }
  const avail = b.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight) - fixed - DRAG_MIN - Math.max(0, items - 1) * gap;
  const tabs = shownTabs();
  const tgap = parseFloat(getComputedStyle(tabsEl()).columnGap) || 0;
  const tabsNat = tabs.reduce((a, el) => a + naturalWidth(el), 0) + Math.max(0, tabs.length - 1) * tgap;
  // How many chips there are, also while they are drawn as one.
  const chips = Number(strip().dataset.count) || strip().querySelectorAll(".uchip").length;
  const w = strip().getBoundingClientRect().width;
  if (stage === 0) chipW.full = w;
  else if (stage === 1) chipW.ring = w;
  else chipW.one = w;
  return {
    avail,
    tabsNat,
    tabCount: tabs.length,
    gap: tgap,
    chipsFull: chipW.full || chips * 64,
    chipsRing: chipW.ring || chips * 30,
    chipsOne: chipW.one || 34,
  };
}

/** The tabs not fully in sight. `extra`: px the strip would gain (the ▾ button's room, were it gone). */
export function hiddenTabs(extra = 0) {
  const box = tabsEl().getBoundingClientRect();
  return shownTabs().filter((el) => {
    const r = el.getBoundingClientRect();
    return r.left < box.left - 1 || r.right > box.right + extra + 1;
  });
}

/** What the ▾ button takes from the tabs while it shows (its width and the gap before it). */
function moreRoom() {
  const more = moreBtn();
  if (more.hidden) return 0;
  return more.getBoundingClientRect().width + (parseFloat(getComputedStyle(bar()).columnGap) || 0);
}

/** Counts in a row caused by the button itself changing (its own width moves the tabs); kept small. */
let recounts = 0;

function countHidden() {
  const more = moreBtn();
  // From stage 3 on: also when shrunk tabs were measured to fit but do not quite. Whether the button is needed at
  // all is asked as if it were gone (it must not keep a tab out of sight by itself).
  const needed = stage >= 3 && hiddenTabs(moreRoom()).length > 0;
  const n = needed ? hiddenTabs().length : 0;
  const before = `${more.hidden}|${more.textContent}`;
  more.hidden = !needed || n === 0;
  if (!more.hidden) {
    more.textContent = `▾ ${n}`;
    more.title = `안 보이는 탭 ${n}개`;
  }
  // The button's own width (shown, hidden, one digit more) moves the tabs: count again, a couple of times at most.
  if (before !== `${more.hidden}|${more.textContent}` && recounts < 2) {
    recounts++;
    updateStrip();
  } else recounts = 0;
}

function check() {
  queued = false;
  if (!bar() || !strip()) return;
  const next = pickStage(stage, measure());
  if (next !== stage) {
    const merged = next >= 2;
    const wasMerged = stage >= 2;
    stage = next;
    bar().dataset.strip = String(stage);
    if (merged !== wasMerged) hooks.merge(merged);
  }
  countHidden();
}

/** Check again at the next frame (several changes in one frame count once). */
export function updateStrip() {
  if (queued) return;
  queued = true;
  requestAnimationFrame(check);
}

/** A tab's title changed: titles can change many times a second (a busy program), so this waits a moment. */
export function titleChanged() {
  if (titleTimer) return;
  titleTimer = setTimeout(() => {
    titleTimer = null;
    updateStrip();
  }, 300);
}

/** `h`: { merge(on) — draw the chips as one or each, more(anchor) — list the hidden tabs }. */
export function initStrip(h) {
  hooks = { ...hooks, ...h };
  bar().dataset.strip = "0";
  new ResizeObserver(updateStrip).observe(bar());
  // Tabs added or closed, and what is inside them (an agent's state glyph): titles have their own, slower path.
  new MutationObserver((records) => {
    if (records.some((r) => !(r.target.classList && r.target.classList.contains("title")) && r.target.nodeType === 1)) updateStrip();
  }).observe(tabsEl(), { childList: true, subtree: true });
  new MutationObserver(updateStrip).observe(tabsEl(), { subtree: true, attributes: true, attributeFilter: ["hidden"] });
  tabsEl().addEventListener("scroll", () => stage >= 3 && updateStrip(), { passive: true });
  moreBtn().addEventListener("click", () => hooks.more(moreBtn()));
  updateStrip();
}
