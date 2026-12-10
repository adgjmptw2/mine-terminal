// What an agent pane is doing, read only from what it writes and what the user types (no hooks into the tools):
// running (working on something), waiting (asking the user), finished (done while nobody was looking), idle,
// ended. No DOM here (node tests drive it with a fake clock).
//
// The screen decides: a check runs once output has been quiet for a moment (1.2 s, again at 2.5 s and 8 s while
// still unsure) and reads the bottom of the screen for the tool's own words. Titles and bells are extra hints when
// a tool sends them. Nothing runs while every agent is idle or waiting.

export const QUIET = [1200, 2500, 8000];

/** Each tool's words: asking the user, working, and ready for input. Checked in that order. */
export const PATTERNS = {
  claude: {
    waiting: [
      /Enter to confirm\s*[·•]\s*Esc to cancel/i,
      /Yes,\s*I trust this folder/i,
      /Do you want to (?:proceed|make this edit|create|run|allow|continue|overwrite)\b/i,
      /^\s*[❯>]\s*1\.\s*Yes\b/m,
    ],
    working: [/\besc to interrupt\b/i],
    ready: [/\?\s*for shortcuts/i, /shift\+tab to cycle/i, /^\s*[❯>]\s*(?:Try\s+"|$)/m],
  },
  codex: {
    waiting: [
      /enter\s+continue\s*[·•]\s*esc\s+back/i,
      /›\s*1\.\s*Trust and continue/i,
      /Would you like to (?:run|apply|make|allow)/i,
      /Press enter to confirm or esc to cancel/i,
      /›\s*1\.\s*(?:Yes|Approve|Allow|Run)\b/i,
    ],
    working: [/\besc to interrupt\b/i],
    ready: [/›\s*Ask Codex to do anything/i, /^\s*\?\s*for shortcuts\s*$/m, /%\s*context left/i],
  },
  // OpenCode's TUI (anomalyco/opencode packages/tui: the prompt's "esc interrupt", the permission view). Not yet
  // checked against a live screen.
  opencode: {
    waiting: [/\bPermission required\b/, /\bAllow once\b.*\bReject\b/s, /\bAlways allow\b/],
    working: [/\besc\s+(?:again to\s+)?interrupt\b/i],
    ready: [/\bctrl\+p\s+commands\b/i, /\btab\s+agents?\b/i],
  },
  agy: {
    waiting: [/↑\/↓\s*Navigate\s*[·•]\s*enter\s*Confirm/i, /Choose your color scheme:/i, /\bAllow (?:once|always)\b/i],
    working: [/^\s*[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏⣷⣯⣟⡿⢿⣻⣽⣾]\s+\S/m, /\b(?:esc|ctrl\+c) to (?:interrupt|cancel|stop)\b/i],
    ready: [/^\s*[>❯›]\s*$/m],
  },
};

/** "waiting" | "working" | "ready" | null for the bottom lines of the screen (last line last). */
export function classify(kind, lines) {
  const p = PATTERNS[kind];
  if (!p) return null;
  const tail = (n) => lines.slice(-n).join("\n");
  const any = (list, text) => list.some((re) => re.test(text));
  if (any(p.waiting, tail(12))) return "waiting";
  const bottom = tail(6);
  // "press ctrl+c again to exit" is not work.
  if (any(p.working, bottom.replace(/press ctrl\+c again to exit/gi, ""))) return "working";
  if (any(p.ready, bottom)) return "ready";
  return null;
}

/** Replies the terminal sends for the program (focus, mouse, cursor/device reports, OSC/DCS) are not typing. */
export function isReply(d) {
  return (
    /^\x1b\[[IO]$/.test(d) ||
    /^\x1b\[<[\d;]+[mM]$/.test(d) ||
    /^\x1b\[\??[\d;]*[cRnt]$/.test(d) ||
    d.startsWith("\x1b]") ||
    d.startsWith("\x1bP")
  );
}

export class AgentState {
  /** `now()` gives milliseconds (performance.now in the page, a fake clock in tests). */
  constructor(kind, now) {
    this.kind = kind;
    this.now = now;
    this.state = "starting";
    this.hasWork = false;
    this.dirty = false;
    this.cancelled = false;
    this.deadline = null;
    this.step = 0;
    this.lastOutput = now();
    this.since = now();
    /** When the current request started (kept across a question in between), or null. */
    this.workStarted = null;
    /** How long the last finished request took, or null. */
    this.lastDuration = null;
  }

  /** There is a request being worked on (from Enter, a spinner title, or the tool's own words). */
  work() {
    this.hasWork = true;
    if (this.workStarted == null) {
      this.workStarted = this.now();
      this.lastDuration = null;
    }
  }

  /** Where the shown time counts from: the request's start while running, the question's while waiting. */
  get elapsedFrom() {
    if (this.state === "running") return this.workStarted ?? this.since;
    if (this.state === "waiting") return this.since;
    return null;
  }

  /** What to show: "idle" | "running" | "waiting" | "finished" | "ended". */
  get shown() {
    return this.state === "starting" ? "idle" : this.state;
  }

  set(state) {
    if (this.state === state) return false;
    this.state = state;
    this.since = this.now();
    return true;
  }

  check(after) {
    this.deadline = this.now() + after;
    this.step = 0;
  }

  /** Something the user typed or pasted (xterm's onData). Returns true when the shown state changed. */
  input(d) {
    if (this.state === "ended" || isReply(d)) return false;
    // A chunk with Enter at the end (a paste, or text sent in one go): the text, then Enter.
    if (d.length > 1 && !d.startsWith("\x1b") && d.endsWith("\r")) {
      const before = this.shown;
      this.input(d.slice(0, -1));
      this.input("\r");
      return before !== this.shown;
    }
    const before = this.shown;
    if (this.state === "waiting") {
      if (d === "\r" || /^[1-9yYaA]$/.test(d)) {
        this.set(this.hasWork ? "running" : "starting");
        this.check(QUIET[0]);
      } else if (d === "\x1b" || d === "\x03" || /^[nN]$/.test(d)) {
        this.cancelled = true;
        this.check(QUIET[0]);
      }
      return before !== this.shown;
    }
    if (d === "\r") {
      if (this.dirty) {
        this.dirty = false;
        this.work();
        this.cancelled = false;
        this.set("running");
      }
      this.check(QUIET[0]);
    } else if (d === "\x03" || d === "\x1b") {
      if (this.state === "running") {
        this.cancelled = true;
        this.check(QUIET[0]);
      }
    } else if (!d.startsWith("\x1b") || d.startsWith("\x1b[200~") || /^\x1b\[[AB]$/.test(d)) {
      // Typing, a paste, or history up/down: there is something to send.
      this.dirty = true;
      if (this.state === "finished") this.set("idle");
    }
    return before !== this.shown;
  }

  /** Output arrived: check again once it has been quiet. */
  output() {
    if (this.state === "ended") return;
    this.lastOutput = this.now();
    // A check already due stays due: a tool that repaints all the time (a spinner, a footer) must not push a
    // question or the end off forever.
    if (this.deadline == null) this.check(QUIET[0]);
  }

  /** A resize makes the tool redraw. Nothing to do: the check reads the screen, and a redraw reads the same. */
  resized() {}

  /** OSC 0/2 title: a Braille spinner in front means working. */
  title(t) {
    if (this.state === "ended") return false;
    if (/^[⠀-⣿]/.test(t || "")) {
      this.work();
      return this.set("running");
    }
    if (this.state === "running") this.deadline = Math.min(this.deadline ?? Infinity, this.now() + 250);
    return false;
  }

  bell() {
    if (this.state !== "ended") this.deadline = Math.min(this.deadline ?? Infinity, this.now() + 200);
  }

  /** The check: `lines` are the bottom of the screen; `attended` = the user is looking at this pane. */
  scan(lines, attended) {
    if (this.state === "ended") return false;
    const before = this.shown;
    const c = classify(this.kind, lines);
    const done = () => {
      const real = this.hasWork && !this.cancelled;
      this.lastDuration = real && this.workStarted != null ? this.now() - this.workStarted : null;
      this.workStarted = null;
      this.set(real && !attended ? "finished" : "idle");
      this.hasWork = false;
      this.cancelled = false;
    };
    this.deadline = null;
    if (c === "waiting") this.set("waiting");
    else if (c === "working") {
      if (this.state !== "running") {
        this.work();
        this.set("running");
      }
      // Stay working; new output re-arms the check.
    } else if (c === "ready") {
      if (this.state === "running" || this.state === "waiting") done();
      else if (this.state === "starting") this.set("idle");
    } else if (this.state === "running" || this.state === "starting") {
      // Unsure: look again later; without any words, only real silence (8 s) ends it.
      const quiet = this.now() - this.lastOutput;
      if (quiet < QUIET[2]) {
        const next = QUIET.find((q) => q > quiet) ?? QUIET[2];
        this.deadline = this.now() + Math.max(200, next - quiet);
      } else if (this.state === "running") done();
      else this.set("idle");
    } else if (this.state === "waiting") {
      // The question went away without an answer from here (answered by mouse, or the tool moved on).
      this.set(this.hasWork ? "running" : "idle");
      if (this.state === "running") this.check(QUIET[1]);
    }
    return before !== this.shown;
  }

  exited() {
    this.deadline = null;
    this.workStarted = null;
    return this.set("ended");
  }

  /** The user looked at the pane: "finished" is read. */
  seen() {
    return this.state === "finished" ? this.set("idle") : false;
  }
}

// ---- shown text --------------------------------------------------------------------------------------------------

export const STATE_TEXT = { running: "작업 중", waiting: "확인 대기", finished: "끝남", ended: "종료됨" };

/** Whole minutes as "3분" / "1시간" / "1시간 5분"; nothing under a minute. */
export function formatElapsed(ms) {
  const m = Math.floor((ms || 0) / 60000);
  if (m < 1) return "";
  if (m < 60) return `${m}분`;
  return m % 60 ? `${Math.floor(m / 60)}시간 ${m % 60}분` : `${Math.floor(m / 60)}시간`;
}

/** How long a finished request took, for a tooltip: "24초 걸림" / "3분 걸림", or "". */
export function formatDuration(ms) {
  if (ms == null) return "";
  return ms < 60000 ? `${Math.max(1, Math.round(ms / 1000))}초 걸림` : `${formatElapsed(ms)} 걸림`;
}

/** "작업 중 3분" / "확인 대기" / "끝남" for an agent at `now`. */
export function stateLabel(agent, now) {
  const st = agent.shown;
  const text = STATE_TEXT[st] || "";
  const from = agent.elapsedFrom;
  const e = from == null ? "" : formatElapsed(now - from);
  return e ? `${text} ${e}` : text;
}

/** Milliseconds until the next shown minute changes for any of `agents` (+50 ms), or null when none shows one. */
export function nextMinuteDelay(agents, now) {
  let best = null;
  for (const a of agents) {
    const from = a && a.elapsedFrom;
    if (from == null) continue;
    const d = 60000 - ((now - from) % 60000) + 50;
    best = best == null ? d : Math.min(best, d);
  }
  return best;
}
