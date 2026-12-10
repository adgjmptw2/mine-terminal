// Small pieces drawn over the terminals: a confirm box, the right-click menu and the find bar.
// All Korean text is short; no explanations on screen.
import { S } from "./state.js";
import { findColors } from "./theme.js";

const DEFAULT_FIND = findColors("dark");

const el = (tag, cls, text) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};

/** Resolves true (OK) or false (cancel, Esc, click outside). */
export function confirmBox(text, detail, okLabel = "확인") {
  return new Promise((resolve) => {
    const back = el("div", "modal-back");
    const box = el("div", "modal");
    box.appendChild(el("div", "modal-text", text));
    if (detail) box.appendChild(el("pre", "modal-detail", detail));
    const row = el("div", "modal-buttons");
    const cancel = el("button", "", "취소");
    const ok = el("button", "primary", okLabel);
    row.append(cancel, ok);
    box.appendChild(row);
    back.appendChild(box);
    document.body.appendChild(back);
    const done = (v) => {
      back.remove();
      document.removeEventListener("keydown", onKey, true);
      resolve(v);
    };
    const onKey = (ev) => {
      if (ev.key === "Escape") done(false);
      // Enter presses whichever button has focus (Tab can move it to Cancel).
      else if (ev.key === "Enter") done(document.activeElement !== cancel);
      else return;
      ev.preventDefault();
      ev.stopPropagation();
    };
    document.addEventListener("keydown", onKey, true);
    back.addEventListener("mousedown", (ev) => ev.target === back && done(false));
    cancel.addEventListener("click", () => done(false));
    ok.addEventListener("click", () => done(true));
    ok.focus();
  });
}

/** Resolves the typed text (trimmed), or null on cancel. */
export function promptBox(text, value = "", okLabel = "확인") {
  return new Promise((resolve) => {
    const back = el("div", "modal-back");
    const box = el("div", "modal");
    box.appendChild(el("div", "modal-text", text));
    const input = el("input", "modal-input");
    input.value = value;
    input.spellcheck = false;
    box.appendChild(input);
    const row = el("div", "modal-buttons");
    const cancel = el("button", "", "취소");
    const ok = el("button", "primary", okLabel);
    row.append(cancel, ok);
    box.appendChild(row);
    back.appendChild(box);
    document.body.appendChild(back);
    const done = (v) => {
      back.remove();
      document.removeEventListener("keydown", onKey, true);
      resolve(v);
    };
    // On the document, so Escape works wherever focus is in the dialog; Enter in the box submits, Enter on a
    // button presses that button.
    const onKey = (ev) => {
      if (ev.isComposing || ev.keyCode === 229) return;
      if (ev.key === "Escape") done(null);
      else if (ev.key === "Enter" && document.activeElement === input) done(input.value.trim() || null);
      else return;
      ev.preventDefault();
      ev.stopPropagation();
    };
    document.addEventListener("keydown", onKey, true);
    back.addEventListener("mousedown", (ev) => ev.target === back && done(null));
    cancel.addEventListener("click", () => done(null));
    ok.addEventListener("click", () => done(input.value.trim() || null));
    input.focus();
    input.select();
  });
}

/** items: [{ label, keys?, disabled?, run }] or "-" for a separator. */
export function showMenu(x, y, items, onClose) {
  closeMenu();
  const menu = el("div", "menu");
  for (const it of items) {
    if (it === "-") {
      menu.appendChild(el("div", "menu-sep"));
      continue;
    }
    const row = el("div", "menu-item" + (it.disabled ? " disabled" : "") + (it.header ? " header" : ""));
    row.appendChild(el("span", "menu-label", it.label));
    if (it.keys) row.appendChild(el("span", "menu-keys", it.keys));
    if (!it.disabled) {
      row.addEventListener("mouseup", (ev) => {
        if (ev.button > 2) return;
        closeMenu();
        it.run();
      });
    }
    menu.appendChild(row);
  }
  document.body.appendChild(menu);
  const r = menu.getBoundingClientRect();
  menu.style.left = Math.min(x, window.innerWidth - r.width - 4) + "px";
  menu.style.top = Math.min(y, window.innerHeight - r.height - 4) + "px";
  const away = (ev) => {
    if (ev.type === "keydown") {
      if (ev.key !== "Escape") return;
      // The Escape that closes the menu must not also reach the shell.
      ev.preventDefault();
      ev.stopPropagation();
    }
    if (ev.type === "mousedown" && menu.contains(ev.target)) return;
    closeMenu();
  };
  menu._away = away;
  menu._onClose = onClose;
  setTimeout(() => {
    document.addEventListener("mousedown", away, true);
    document.addEventListener("keydown", away, true);
    window.addEventListener("blur", away);
  });
  current = menu;
}

let current = null;
export function closeMenu() {
  if (!current) return;
  const m = current;
  current = null;
  document.removeEventListener("mousedown", m._away, true);
  document.removeEventListener("keydown", m._away, true);
  window.removeEventListener("blur", m._away);
  m.remove();
  m._onClose && m._onClose();
}

/** Find bar over the active tab. One instance; `open(pane)` points it at a pane. */
export class FindBar {
  constructor(host) {
    this.host = host;
    this.pane = null;
    this.bar = el("div", "find");
    this.input = el("input");
    this.input.placeholder = "찾기";
    this.input.spellcheck = false;
    this.count = el("span", "find-count", "");
    this.caseBtn = el("button", "find-toggle", "Aa");
    this.caseBtn.title = "대소문자 구분";
    this.regexBtn = el("button", "find-toggle", ".*");
    this.regexBtn.title = "정규식";
    const prev = el("button", "", "↑");
    prev.title = "이전 (Shift+Enter)";
    const next = el("button", "", "↓");
    next.title = "다음 (Enter)";
    const close = el("button", "", "×");
    close.title = "닫기 (Esc)";
    this.bar.append(this.input, this.count, this.caseBtn, this.regexBtn, prev, next, close);
    this.bar.hidden = true;
    host.appendChild(this.bar);
    this.caseSensitive = false;
    this.regex = false;
    const toggle = (btn, key) => {
      this[key] = !this[key];
      btn.classList.toggle("on", this[key]);
      this.find(true, true);
    };
    this.caseBtn.addEventListener("click", () => toggle(this.caseBtn, "caseSensitive"));
    this.regexBtn.addEventListener("click", () => toggle(this.regexBtn, "regex"));
    prev.addEventListener("click", () => this.find(false));
    next.addEventListener("click", () => this.find(true));
    close.addEventListener("click", () => this.close());
    this.input.addEventListener("input", () => this.find(true, true));
    this.input.addEventListener("keydown", (ev) => {
      // Enter that commits a Korean syllable is the IME's, not a search step.
      if (ev.isComposing || ev.keyCode === 229) return;
      if (ev.key === "Enter") this.find(!ev.shiftKey);
      else if (ev.key === "Escape") this.close();
      else return;
      ev.preventDefault();
      ev.stopPropagation();
    });
  }

  open(pane) {
    if (this.pane && this.pane !== pane) this.clear();
    this.pane = pane;
    this.bar.hidden = false;
    // At the top-right of the pane it searches.
    const box = (pane.termEl || pane.el).getBoundingClientRect();
    const host = this.host.getBoundingClientRect();
    this.bar.style.top = `${Math.max(4, box.top - host.top + 4)}px`;
    // Never past the left edge in a narrow pane.
    const room = host.width - this.bar.offsetWidth - 4;
    this.bar.style.right = `${Math.max(4, Math.min(host.right - box.right + 12, room))}px`;
    const sel = pane.term.getSelection();
    if (sel && !sel.includes("\n")) this.input.value = sel;
    if (!this.sub) this.subscribe();
    this.input.focus();
    this.input.select();
    if (this.input.value) this.find(true, true);
  }

  subscribe() {
    this.sub = this.pane.search.onDidChangeResults(({ resultIndex, resultCount }) => {
      this.count.textContent = resultCount ? `${resultIndex + 1}/${resultCount}` : this.input.value ? "없음" : "";
    });
  }

  find(forward, incremental = false) {
    if (!this.pane) return;
    const q = this.input.value;
    if (!q) {
      this.clear(false);
      return;
    }
    const opts = {
      caseSensitive: this.caseSensitive,
      regex: this.regex,
      incremental,
      decorations: (S.look && S.look.find) || DEFAULT_FIND,
    };
    try {
      if (forward) this.pane.search.findNext(q, opts);
      else this.pane.search.findPrevious(q, opts);
    } catch {
      this.count.textContent = "식 오류";
    }
  }

  clear(dropSub = true) {
    if (!this.pane) return;
    this.pane.search.clearDecorations();
    this.pane.term.clearSelection();
    this.count.textContent = "";
    if (dropSub && this.sub) {
      this.sub.dispose();
      this.sub = null;
    }
  }

  close() {
    this.bar.hidden = true;
    const pane = this.pane;
    this.clear();
    this.pane = null;
    pane && pane.focus();
  }

  /** New highlight colours (the theme changed): search again so every match is drawn with them. */
  refresh() {
    if (!this.pane || this.bar.hidden) return;
    this.pane.search.clearDecorations();
    if (this.input.value) this.find(true, true);
  }

  /** The pane went away. */
  forget(pane) {
    if (this.pane === pane) {
      this.bar.hidden = true;
      if (this.sub) this.sub.dispose();
      this.sub = null;
      this.pane = null;
    }
  }
}
