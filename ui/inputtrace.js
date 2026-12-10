// Korean IME doubling hunt (a syllable reaching the shell twice, mostly after switching to another window and back).
//
// Every terminal keeps its last few hundred keyboard/IME events in memory (nothing is written while typing).
// When a syllable goes out twice, the events around it are saved to data/input-trace/ for a look afterwards.
// Latin letters and digits are blanked in what is kept, so the files hold no passwords or commands.
//
// Two narrow fixes live here too:
// - the same 1–2 Hangul characters sent a second time by a different xterm code path with no key pressed in between
//   is dropped (xterm.js #6045: the input-event path and the delayed textarea diff both send it);
// - a syllable still being composed when the terminal loses focus is sent once instead of being lost.

const MAX = 400;
const BEFORE = 120;
const AFTER_MS = 400;
const MAX_DUMPS = 20;
const HANGUL = /^[ㄱ-ㆎ가-힣]{1,2}$/;
const HAS_HANGUL = /[ㄱ-ㆎ가-힣]/;
const REPEATED = /([가-힣])\1/;

const buf = [];
const stats = { drops: 0, dumps: 0, suspects: 0 };
let dumpTimer = null;
let dumpWhy = [];
let post = null;
let windowHooked = false;

const now = () => Math.round(performance.now() * 10) / 10;

function push(e) {
  buf.push(e);
  if (buf.length > MAX) buf.splice(0, buf.length - MAX);
}

/** Latin letters and digits become x and 0; Hangul, jamo and control characters stay. */
function blank(s) {
  if (typeof s !== "string") return s;
  return s.replace(/[A-Za-z]/g, "x").replace(/[0-9]/g, "0").replace(/[\x00-\x1f\x7f]/g, (c) => `\\x${c.charCodeAt(0).toString(16).padStart(2, "0")}`);
}

/** keyCode without the letter: 229 (IME took it), "ch" (a plain printable key), or the number for other keys. */
function kc(ev) {
  const c = ev.keyCode;
  if (c === 229) return 229;
  if (ev.key && ev.key.length === 1) return "ch";
  return c;
}

function keyName(ev) {
  return ev.key && ev.key.length === 1 ? "·" : ev.key;
}

/** The xterm functions that called triggerDataEvent (two frames): names if they have them, and where they are. */
function caller() {
  const out = [];
  for (const l of (new Error().stack || "").split("\n")) {
    if (!l.includes("xterm.mjs")) continue;
    const m = l.match(/at (?:([^\s(]+) )?\(?[^)]*xterm\.mjs:(\d+):(\d+)/);
    out.push(m ? `${m[1] || "?"}@${m[2]}:${m[3]}` : l.trim().slice(0, 60));
    if (out.length === 2) break;
  }
  return out.length ? out.join("<") : "page";
}

function flags(core) {
  const ch = core && core._compositionHelper;
  return (ch && ch._isComposing ? "C" : "-") + (ch && ch._isSendingComposition ? "S" : "-") + (core && core._keyDownSeen ? "K" : "-");
}

function scheduleDump(why) {
  stats.suspects++;
  if (stats.dumps >= MAX_DUMPS || !post) return;
  dumpWhy.push(why);
  if (dumpTimer) return;
  const upto = buf.length;
  const from = Math.max(0, upto - BEFORE);
  const startT = buf[from] ? buf[from].t : now();
  dumpTimer = setTimeout(() => {
    dumpTimer = null;
    stats.dumps++;
    const rows = buf.filter((e) => e.t >= startT);
    const head = [
      `# mine input trace ${new Date().toISOString()}`,
      `# why: ${dumpWhy.join(" | ")}`,
      `# ua: ${navigator.userAgent}`,
      "# flags: C=composing S=composition send pending K=keydown seen (xterm state before the event)",
      "",
    ];
    dumpWhy = [];
    const text = head.concat(rows.map((e) => JSON.stringify(e))).join("\n");
    try {
      post({ t: "input-trace", text });
    } catch {
      // Page going away.
    }
  }, AFTER_MS);
}

function hookWindow() {
  if (windowHooked) return;
  windowHooked = true;
  window.addEventListener("focus", () => push({ t: now(), ev: "win-focus" }));
  window.addEventListener("blur", () => push({ t: now(), ev: "win-blur" }));
  document.addEventListener("visibilitychange", () => push({ t: now(), ev: `vis-${document.visibilityState}` }));
}

/** Start watching one pane's terminal. `send` is the page's message channel to Rust. */
export function watchInput(pane, send) {
  const term = pane.term;
  const core = term._core;
  const ta = term.textarea;
  if (!core || !ta || !core.coreService || typeof core.coreService.triggerDataEvent !== "function") return;
  if (!post) post = send;
  hookWindow();
  const id = pane.id;
  const st = { last: null, keys: 0 };

  const onKey = (ev) => {
    if (ev.type === "keydown") st.keys++;
    push({ t: now(), p: id, ev: ev.type, k: keyName(ev), kc: kc(ev), ic: ev.isComposing || undefined, rep: ev.repeat || undefined, f: flags(core), vl: ta.value.length });
  };
  const onInput = (ev) =>
    push({ t: now(), p: id, ev: ev.type, it: ev.inputType, d: blank(ev.data), ic: ev.isComposing || undefined, f: flags(core), vl: ta.value.length });
  const onComp = (ev) => push({ t: now(), p: id, ev: ev.type, d: blank(ev.data), f: flags(core), vl: ta.value.length });
  const onFocus = (ev) => push({ t: now(), p: id, ev: `ta-${ev.type}`, vl: ta.value.length });
  for (const type of ["keydown", "keyup"]) ta.addEventListener(type, onKey, true);
  for (const type of ["beforeinput", "input"]) ta.addEventListener(type, onInput, true);
  for (const type of ["compositionstart", "compositionupdate", "compositionend"]) ta.addEventListener(type, onComp, true);
  for (const type of ["focus", "blur"]) ta.addEventListener(type, onFocus, true);

  // A syllable still being composed when the terminal loses focus (another window, another pane): the IME
  // finishes it, but xterm empties the textarea on blur, so its delayed send of the finished syllable finds
  // nothing. If nothing went out for that composition, send what the IME finished.
  const ch = core._compositionHelper;
  let cur = null;
  let rescued = null;
  const pending = new Set();
  ta.addEventListener("compositionstart", () => (cur = { last: "", blurred: false, sent: false }), true);
  ta.addEventListener("compositionupdate", (ev) => cur && (cur.last = ev.data || ""), true);
  ta.addEventListener(
    "blur",
    () => {
      if (cur) {
        cur.blurred = true;
        scheduleDump("left the terminal while composing");
        // Seen in WebView2 (12/09): leaving the window mid-syllable can end the composition with no
        // compositionend at all; the syllable is gone and xterm stays "composing". Finish it as a browser would.
        const rec = cur;
        setTimeout(() => {
          if (cur !== rec || rec.sent) return;
          cur = null;
          if (ch && ch._isComposing) {
            ch._isComposing = false;
            if (ch._compositionView) ch._compositionView.classList.remove("active");
          }
          if (!rec.last || pane.ended) return;
          rescued = { d: rec.last, t: now() };
          push({ t: now(), p: id, ev: "RESCUE-NOEND", d: blank(rec.last), f: flags(core), vl: ta.value.length });
          st.last = { d: rec.last, t: now(), src: "rescue" };
          st.keys = 0;
          original(rec.last, true);
        }, 300);
      }
      for (const r of pending) r.blurred = true;
    },
    true,
  );
  // Bubble phase, added after xterm's own listener: the check runs after xterm's delayed send.
  ta.addEventListener("compositionend", (ev) => {
    const rec = cur || { last: "", blurred: false, sent: false };
    cur = null;
    rec.end = ev.data || "";
    pending.add(rec);
    setTimeout(() => setTimeout(() => {
      pending.delete(rec);
      const text = rec.end || rec.last;
      if (!rec.blurred || rec.sent || !text || pane.ended) return;
      push({ t: now(), p: id, ev: "RESCUE", d: blank(text), f: flags(core), vl: ta.value.length });
      scheduleDump(`"${text}" was being composed when the terminal lost focus and nothing went out`);
      st.last = { d: text, t: now(), src: "rescue" };
      st.keys = 0;
      original(text, true);
    }, 0), 0);
  });

  const cs = core.coreService;
  const original = cs.triggerDataEvent.bind(cs);
  cs.triggerDataEvent = (data, wasUserInput) => {
    // Mouse reports would push everything else out of the buffer.
    if (typeof data !== "string" || data.startsWith("\x1b[<") || data.startsWith("\x1b[M")) return original(data, wasUserInput);
    // What went out for a finished composition comes after its compositionend; a composition cut short by a key
    // (xterm sends it at once) goes out while xterm no longer counts as composing.
    for (const r of pending) r.sent = true;
    if (cur && !(ch && ch._isComposing)) cur.sent = true;
    const t = now();
    const src = caller();
    const last = st.last;
    const keys = st.keys;
    const same = last && last.d === data && t - last.t < 300;
    // A finish that does come after all, late, for a syllable already sent on the way out.
    const late = !!(rescued && rescued.d === data && keys === 0 && t - rescued.t < 10000);
    const drop = late || !!(same && HANGUL.test(data) && keys === 0 && t - last.t < 150 && last.src !== src);
    push({ t, p: id, ev: drop ? "DROP" : "send", d: blank(data), src, keys, f: flags(core), vl: ta.value.length });
    if (drop) {
      stats.drops++;
      if (late) rescued = null;
      scheduleDump(late ? `late finish of "${data}", already sent when the terminal lost focus` : `same "${data}" again from another path ${Math.round(t - last.t)} ms later, no key between`);
      return;
    }
    if (rescued && keys > 0) rescued = null;
    if (same && HANGUL.test(data) && keys <= 1) scheduleDump(`same "${data}" twice ${Math.round(t - last.t)} ms apart, ${keys} key between`);
    else if (data.length >= 2 && data.length <= 8 && REPEATED.test(data) && keys <= 1) scheduleDump(`repeated syllable in one send`);
    else if (data.length > 3 && HAS_HANGUL.test(data) && keys <= 1 && !src.includes("paste") && wasUserInput) scheduleDump(`${data.length} chars of Hangul in one send`);
    st.last = { d: data, t, src };
    st.keys = 0;
    return original(data, wasUserInput);
  };
}

/** For smoke runs. */
export function inputTraceStats() {
  return { ...stats, events: buf.length };
}
