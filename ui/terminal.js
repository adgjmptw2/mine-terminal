// One terminal pane: xterm.js wired to a shell on the Rust side.
import { Terminal } from "./vendor/xterm.mjs";
import { FitAddon } from "./vendor/addon-fit.mjs";
import { WebglAddon } from "./vendor/addon-webgl.mjs";
import { Unicode11Addon } from "./vendor/addon-unicode11.mjs";
import { WebLinksAddon } from "./vendor/addon-web-links.mjs";
import { SearchAddon } from "./vendor/addon-search.mjs";
import { sanitizePaste, runsOnPaste } from "./text.js";
import { ICON } from "./icons.js";
import { DEFAULT_TERM } from "./theme.js";
import { watchInput } from "./inputtrace.js";

export const THEME = DEFAULT_TERM;

function decodeBase64(s) {
  if (Uint8Array.fromBase64) return Uint8Array.fromBase64(s);
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

/**
 * opts:  { build, fontFamily, fontSize, lineHeight, scrollback, cursorBlink, osc52, ctrlCCopies }
 * hooks: { focus(pane), title(pane, text), activity(pane), bell(pane), contextMenu(pane, ev), confirmPaste(text) → Promise<bool>,
 *          headAction(pane, "split" | "close") }
 *
 * The pane is a card (`.tile`) with a 32 px header (icon, title, chips, buttons) over the terminal (`.tile-term`);
 * the terminal is sized to `.tile-term` only, so the header never changes the shell's rows.
 */
export class Pane {
  constructor(id, host, send, opts, hooks) {
    this.id = id;
    this.send = send;
    this.hooks = hooks;
    this.opts = opts;
    this.el = document.createElement("div");
    this.el.className = "pane";
    this.el.dataset.id = String(id);
    this.el.innerHTML =
      '<div class="tile"><div class="tile-head"><span class="th-icon"></span><span class="th-title"></span>' +
      '<span class="th-chips"></span><span class="th-fill"></span>' +
      `<button class="ib th-split" tabindex="-1" title="오른쪽으로 분할" aria-label="오른쪽으로 분할">${ICON.splitRight()}</button>` +
      `<button class="ib th-close" tabindex="-1" title="칸 닫기" aria-label="칸 닫기">${ICON.close()}</button>` +
      '</div><div class="tile-term"></div></div>';
    this.headEl = this.el.querySelector(".tile-head");
    this.termEl = this.el.querySelector(".tile-term");
    // A click on the header keeps the keyboard in a terminal: on the bar it focuses this pane's terminal; on a
    // button it leaves focus where it was (closing another pane must not move focus to it first).
    this.headEl.addEventListener("mousedown", (ev) => {
      if (ev.button !== 0) return;
      ev.preventDefault();
      ev.stopPropagation();
      if (!ev.target.closest("button")) {
        hooks.focus && hooks.focus(this);
        this.focus();
      }
    });
    this.headEl.querySelector(".th-split").addEventListener("click", () => hooks.headAction && hooks.headAction(this, "split"));
    this.headEl.querySelector(".th-close").addEventListener("click", () => hooks.headAction && hooks.headAction(this, "close"));
    host.appendChild(this.el);
    this.lastParsed = 0;
    this.spawned = false;
    this.ended = false;
    this.size = null;
    this.title = "";

    const term = (this.term = new Terminal({
      allowProposedApi: true,
      fontFamily: opts.fontFamily,
      fontSize: opts.fontSize,
      lineHeight: opts.lineHeight,
      cursorBlink: opts.cursorBlink,
      // A bar between cells, like Windows Terminal: with a block over a character it was unclear which one
      // Backspace (left of the bar) or Delete (right of it) removes (user 12/11). Programs may still ask for another.
      cursorStyle: "bar",
      cursorWidth: 2,
      cursorInactiveStyle: "bar",
      scrollback: opts.scrollback,
      theme: opts.theme || THEME,
      allowTransparency: !!opts.transparent,
      windowsPty: { backend: "conpty", buildNumber: opts.build },
      drawBoldTextInBrightColors: false,
      // Links a program marks itself (OSC 8, as Claude Code prints them): Ctrl+click opens them like plain links,
      // instead of xterm's own "navigate? WARNING" question and a window inside nook.
      linkHandler: { activate: (ev, uri) => this.openLink(ev, uri), allowNonHttpProtocols: false },
    }));
    this.fit = new FitAddon();
    term.loadAddon(this.fit);
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = "11";
    this.search = new SearchAddon();
    term.loadAddon(this.search);
    term.loadAddon(
      new WebLinksAddon((ev, uri) => this.openLink(ev, uri)),
    );
    term.open(this.termEl);
    watchInput(this, send);
    this.renderer = "dom";
    this.gl = null;
    this.visible = true;
    this.attachGl();

    // Programs (tmux, vim, ...) can put text on the clipboard with OSC 52; reading it back is never allowed.
    term.parser.registerOscHandler(52, (data) => {
      if (!this.opts.osc52) return true;
      const semi = data.indexOf(";");
      const payload = semi >= 0 ? data.slice(semi + 1) : data;
      if (!payload || payload === "?") return true;
      try {
        const text = new TextDecoder().decode(decodeBase64(payload));
        if (text) send({ t: "copy", text });
      } catch {
        // Not base64: ignore.
      }
      return true;
    });

    term.onData((d) => {
      if (this.ended) {
        if (d === "\r") hooks.closeEnded && hooks.closeEnded(this);
        return;
      }
      hooks.input && hooks.input(this, d);
      send({ t: "input", id, d });
    });
    term.onBinary((d) => !this.ended && send({ t: "input-bin", id, d: btoa(d) }));
    term.onTitleChange((t) => {
      this.title = t;
      hooks.title && hooks.title(this, t);
    });
    term.onBell(() => hooks.bell && hooks.bell(this));
    // copy_on_select: a selection made with the mouse goes to the clipboard when the button comes up. Only mouse
    // selections count (find highlights select text too), and only if they hold more than blanks.
    this.el.addEventListener("mouseup", (ev) => {
      if (!this.opts.copyOnSelect || ev.button !== 0) return;
      clearTimeout(this.selTimer);
      this.selTimer = setTimeout(() => {
        const s = this.term.getSelection();
        if (s && s.trim()) send({ t: "copy", text: s });
      }, 0);
    });
    term.attachCustomKeyEventHandler((ev) => this.key(ev));
    term.textarea && term.textarea.addEventListener("focus", () => hooks.focus && hooks.focus(this));
    this.el.addEventListener("mousedown", () => hooks.focus && hooks.focus(this));
    this.el.addEventListener("contextmenu", (ev) => {
      ev.preventDefault();
      hooks.contextMenu && hooks.contextMenu(this, ev);
    });
    this.observer = new ResizeObserver(() => this.scheduleFit());
    this.observer.observe(this.termEl);
  }

  /** The header's icon (html), title, tooltip and chips ([{ cls, html, title }]). */
  setHead(icon, title, tip, chips) {
    this.headEl.querySelector(".th-icon").innerHTML = icon;
    const t = this.headEl.querySelector(".th-title");
    t.textContent = title;
    t.title = tip || title;
    const box = this.headEl.querySelector(".th-chips");
    box.replaceChildren(
      ...chips.map((c) => {
        const e = document.createElement("span");
        e.className = `chip ${c.cls || ""}`;
        e.innerHTML = c.html;
        if (c.title) e.title = c.title;
        return e;
      }),
    );
  }

  /** WebGL drawing for a visible pane; a lost context comes back the next time the pane is shown. */
  attachGl() {
    if (this.gl || !this.visible) return;
    try {
      const gl = new WebglAddon();
      gl.onContextLoss(() => this.detachGl());
      this.term.loadAddon(gl);
      this.gl = gl;
      this.renderer = "webgl";
    } catch {
      this.renderer = "dom";
    }
  }

  detachGl() {
    if (!this.gl) return;
    try {
      this.gl.dispose();
    } catch {
      // Already gone with its context.
    }
    this.gl = null;
    this.renderer = "dom";
  }

  /** Panes of hidden tabs give their WebGL context back (Chromium keeps only a few per page). */
  setVisible(visible) {
    if (this.visible === visible) return;
    this.visible = visible;
    if (visible) this.attachGl();
    else this.detachGl();
  }

  /** Cursor blinking only while nook is in front (and only if the settings want it). */
  setBlink(front) {
    const want = front && this.opts.cursorBlink;
    try {
      if (this.term.options.cursorBlink !== want) this.term.options.cursorBlink = want;
    } catch {
      // Keep the old value.
    }
  }

  /** Size the terminal to the pane and start the shell at that size (in `cwd` and with `accounts` if given; `ws`:
   *  the workspace, whose later account picks a PowerShell tab follows). */
  start(cwd, accounts, ws) {
    this.fitNow(false);
    this.size = [this.term.cols, this.term.rows];
    this.send({
      t: "spawn",
      id: this.id,
      cols: this.term.cols,
      rows: this.term.rows,
      kind: this.kind || "shell",
      ...(cwd ? { cwd } : {}),
      ...(accounts ? { accounts } : {}),
      ...(ws ? { ws } : {}),
    });
    this.spawned = true;
  }

  scheduleFit() {
    clearTimeout(this.fitTimer);
    this.fitTimer = setTimeout(() => this.fitNow(true), 30);
  }

  fitNow(notify) {
    if (!this.termEl.clientWidth || !this.termEl.clientHeight) return;
    try {
      this.fit.fit();
    } catch {
      return;
    }
    const c = this.term.cols;
    const r = this.term.rows;
    if (notify && this.spawned && !this.ended && (!this.size || this.size[0] !== c || this.size[1] !== r)) {
      this.size = [c, r];
      this.hooks.resized && this.hooks.resized(this);
      this.send({ t: "resize", id: this.id, cols: c, rows: r });
    }
  }

  applyOptions(opts) {
    this.opts = opts;
    const o = this.term.options;
    // xterm rejects some values by throwing; one bad value must not stop the rest (or the other panes).
    const set = (k, v) => {
      try {
        if (o[k] !== v) o[k] = v;
      } catch {
        // Keep the old value.
      }
    };
    set("fontFamily", opts.fontFamily);
    set("fontSize", opts.fontSize);
    set("lineHeight", opts.lineHeight);
    set("cursorBlink", opts.cursorBlink);
    set("scrollback", opts.scrollback);
    // Colours: only when they changed (a new theme rebuilds the glyph atlas).
    const key = JSON.stringify(opts.theme || THEME);
    if (key !== this.themeKey) {
      this.themeKey = key;
      set("theme", opts.theme || THEME);
    }
    // See-through background: WebGL picks its text drawing for it when attached, so attach again on a change.
    if (!!opts.transparent !== !!o.allowTransparency) {
      set("allowTransparency", !!opts.transparent);
      if (this.gl) {
        this.detachGl();
        this.attachGl();
      }
    }
    this.scheduleFit();
  }

  /** Output from the shell. The ack tells Rust the bytes are parsed, which releases more. */
  write(b64) {
    const bytes = decodeBase64(b64);
    this.bytesIn = (this.bytesIn || 0) + bytes.length;
    this.term.write(bytes, () => {
      this.lastParsed = performance.now();
      this.send({ t: "ack", id: this.id, n: bytes.length });
      this.hooks.output && this.hooks.output(this);
    });
    this.hooks.activity && this.hooks.activity(this);
  }

  /** Only the smart Ctrl+C lives here; every other shortcut is handled by the page's key map first. */
  key(ev) {
    if (ev.type !== "keydown") return true;
    if (ev.isComposing || ev.keyCode === 229) return true;
    if (this.opts.ctrlCCopies && ev.ctrlKey && !ev.shiftKey && !ev.altKey && ev.code === "KeyC" && this.term.hasSelection()) {
      this.copy();
      ev.preventDefault();
      return false;
    }
    return true;
  }

  copy() {
    const s = this.term.getSelection();
    if (!s) return false;
    this.send({ t: "copy", text: s });
    this.term.clearSelection();
    return true;
  }

  paste() {
    this.send({ t: "paste", id: this.id });
  }

  /** Clipboard text from Rust; null means no text (e.g. an image), so pass a plain Ctrl+V through. */
  async pasteText(text) {
    if (this.ended) return;
    if (text === null || text === undefined) {
      this.send({ t: "input", id: this.id, d: "\x16" });
      return;
    }
    const clean = sanitizePaste(text);
    if (runsOnPaste(clean) && this.hooks.confirmPaste && !(await this.hooks.confirmPaste(clean))) {
      this.focus();
      return;
    }
    if (this.ended) return;
    this.term.paste(clean);
    this.focus();
  }

  /** The last `n` lines of the buffer up to the cursor, trailing blanks trimmed (for "copy recent output"). */
  recentText(n = 200) {
    const b = this.term.buffer.active;
    const end = b.baseY + b.cursorY;
    const lines = [];
    for (let y = Math.max(0, end - n + 1); y <= end; y++) {
      const line = b.getLine(y);
      if (!line) continue;
      const s = line.translateToString(true);
      if (line.isWrapped && lines.length) lines[lines.length - 1] += s;
      else lines.push(s);
    }
    while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
    while (lines.length && !lines[0].trim()) lines.shift();
    return lines.join("\r\n");
  }

  /** Clear stuck keyboard/mouse modes and the screen, then ask the shell to redraw its prompt. */
  reset() {
    this.term.reset();
    if (!this.ended) this.send({ t: "input", id: this.id, d: "\x0c" });
  }

  /** The last `n` non-empty lines on screen (the visible rows at the bottom, not the scrollback above). */
  tailLines(n = 16) {
    const b = this.term.buffer.active;
    const out = [];
    for (let y = b.baseY + this.term.rows - 1; y >= b.baseY && out.length < n; y--) {
      const line = b.getLine(y);
      const s = line ? line.translateToString(true) : "";
      if (s.trim()) out.unshift(s);
    }
    return out;
  }

  exited(code) {
    this.ended = true;
    this.term.write(`\r\n\x1b[90m[종료됨 ${code} · Enter로 닫기]\x1b[0m\r\n`);
  }

  /** Ctrl+click on a link: the default browser opens it (Rust takes http and https only). */
  openLink(ev, uri) {
    if (ev.ctrlKey) this.send({ t: "open", url: uri });
  }

  focus() {
    this.term.focus();
  }

  dispose() {
    clearTimeout(this.fitTimer);
    clearTimeout(this.selTimer);
    this.observer.disconnect();
    this.term.dispose();
    this.el.remove();
  }
}
