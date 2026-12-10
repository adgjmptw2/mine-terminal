// The side chat: a panel on the right where Claude Code or Codex answers in bubbles, with permission and question
// cards (after Aynx's side chat, MIT). One conversation, in the folder of the workspace it started in, with that
// workspace's account. The program starts with the first message (never by itself), stops when the chat is closed
// or a new one begins; sending again later continues the same conversation (Claude `--resume`, Codex
// `thread/resume`). Rust only carries lines (src/chat.rs); the protocols are ui/chat-claude.js and ui/chat-codex.js.
import { send, on } from "./ipc.js";
import { S, esc, wsById, focusedPane } from "./state.js";
import { ICON, logo } from "./icons.js";
import { ClaudeChat } from "./chat-claude.js";
import { CodexChat } from "./chat-codex.js";
import { render } from "./chat-md.js";
import { accountsFor } from "./statusbar.js";

const LABEL = { claude: "Claude", codex: "Codex" };
const box = () => document.getElementById("chat");

/** The conversation. `items`: { kind: "user"|"bot"|"tool"|"ask"|"note", … } in order. */
const chat = {
  cli: "claude",
  ws: null,
  items: [],
  epoch: null,
  adapter: null,
  /** "idle" | "starting" | "busy" */
  phase: "idle",
  /** what continues the conversation in a new program */
  session: null,
  queued: [],
  starting: false,
};

let wired = false;
let drawQueued = false;
/** The bubble being streamed into (its item). */
let live = null;

export const chatOpen = () => !box().hidden;

export function toggleChat(force) {
  const el = box();
  const show = force ?? el.hidden;
  el.hidden = !show;
  document.body.classList.toggle("chat-open", show);
  if (show) {
    // One panel on the right at a time.
    if (S.hooks.closePipeline) S.hooks.closePipeline();
    if (!wired) wire();
    draw();
    const ta = el.querySelector("textarea");
    if (ta) ta.focus();
  } else {
    // A closed chat costs nothing: its program ends (the conversation can go on later).
    stopProgram();
    const p = focusedPane();
    if (p) p.focus();
  }
}

function stopProgram() {
  if (chat.epoch !== null || chat.starting) send({ t: "chat-close" });
  chat.epoch = null;
  chat.adapter = null;
  chat.starting = false;
  if (chat.phase !== "idle") {
    chat.phase = "idle";
    live = null;
  }
}

function newChat() {
  stopProgram();
  chat.items = [];
  chat.session = null;
  chat.queued = [];
  chat.ws = S.activeWs;
  draw();
  focusInput();
}

function setCli(cli) {
  if (chat.cli === cli) return;
  // Another tool is another conversation.
  newChat();
  chat.cli = cli;
  draw();
}

const write = (lines) => {
  for (const line of lines || []) if (chat.epoch !== null) send({ t: "chat-write", epoch: chat.epoch, line });
};

function sendText(text) {
  text = text.trim();
  if (!text) return;
  chat.items.push({ kind: "user", text });
  if (!chat.ws) chat.ws = S.activeWs;
  if (chat.adapter && chat.adapter.ready && chat.phase !== "starting") {
    write(chat.adapter.user(text));
    chat.phase = "busy";
  } else {
    chat.queued.push(text);
    if (chat.epoch === null && !chat.starting) startProgram();
  }
  draw();
}

function startProgram() {
  const ws = wsById(chat.ws) || wsById(S.activeWs);
  chat.starting = true;
  chat.phase = "starting";
  send({
    t: "chat-start",
    cli: chat.cli,
    ...(ws ? { cwd: ws.path, accounts: accountsFor(ws) } : {}),
    ...(chat.cli === "claude" && chat.session ? { resume: chat.session } : {}),
  });
}

on("chat-started", (m) => {
  if (!chat.starting || m.cli !== chat.cli) return;
  chat.starting = false;
  chat.epoch = m.epoch;
  const ws = wsById(chat.ws);
  chat.adapter = chat.cli === "claude" ? new ClaudeChat() : new CodexChat(ws ? ws.path : null, chat.session);
  write(chat.adapter.start());
});

on("chat-error", (m) => {
  chat.starting = false;
  chat.phase = "idle";
  chat.queued = [];
  chat.items.push({ kind: "note", text: `${LABEL[chat.cli]}: ${m.error}`, warn: true });
  draw();
});

on("chat-line", (m) => {
  if (m.epoch !== chat.epoch || !chat.adapter) return;
  const { events, out } = chat.adapter.line(m.line);
  write(out);
  for (const e of events) apply(e);
  if (events.length) drawSoon();
});

on("chat-exit", (m) => {
  if (m.epoch !== chat.epoch) return;
  const was = chat.phase;
  chat.epoch = null;
  chat.adapter = null;
  chat.phase = "idle";
  live = null;
  for (const it of chat.items) if (it.kind === "ask" && !it.done) it.done = "gone";
  if (was !== "idle") chat.items.push({ kind: "note", text: m.detail ? `끝남: ${m.detail.split("\n").slice(-2).join(" ")}` : "끝남", warn: true });
  draw();
});

function apply(e) {
  const a = chat.adapter;
  switch (e.type) {
    case "ready":
      if (a.session) chat.session = a.session;
      chat.phase = "idle";
      for (const text of chat.queued.splice(0)) {
        write(a.user(text));
        chat.phase = "busy";
      }
      break;
    case "turn":
      chat.phase = "busy";
      live = null;
      break;
    case "delta":
      if (!live) {
        live = { kind: "bot", text: "" };
        chat.items.push(live);
      }
      live.text += e.text;
      break;
    case "say":
      chat.items.push({ kind: "bot", text: e.text });
      live = null;
      break;
    case "tool":
      live = null;
      chat.items.push({ kind: "tool", id: e.id, name: e.name, title: e.title, state: "run" });
      break;
    case "tool-end": {
      const t = chat.items.find((x) => x.kind === "tool" && x.id === e.id);
      if (t) t.state = e.error ? "err" : "ok";
      break;
    }
    case "ask":
      live = null;
      // The card's own kind (permission / question) must not replace the item's.
      chat.items.push({ ...e, ask: e.kind, kind: "ask", done: null });
      break;
    case "ask-gone": {
      const q = chat.items.find((x) => x.kind === "ask" && x.id === e.id);
      if (q && !q.done) q.done = "gone";
      break;
    }
    case "end":
      live = null;
      chat.phase = "idle";
      if (a && a.session) chat.session = a.session;
      if (e.status === "stopped") chat.items.push({ kind: "note", text: "중지됨" });
      else if (e.status === "error") chat.items.push({ kind: "note", text: e.error || "오류", warn: true });
      break;
    case "note":
      chat.items.push({ kind: "note", text: e.text, warn: true });
      break;
  }
}

// ---- drawing --------------------------------------------------------------------------------------------------

function drawSoon() {
  if (drawQueued) return;
  drawQueued = true;
  requestAnimationFrame(() => {
    drawQueued = false;
    draw();
  });
}

const near = (list) => list.scrollHeight - list.scrollTop - list.clientHeight < 60;

function itemNode(it, i) {
  const div = document.createElement("div");
  div.dataset.i = String(i);
  if (it.kind === "user") {
    div.className = "cmsg user";
    const b = document.createElement("div");
    b.className = "bubble";
    b.textContent = it.text;
    div.appendChild(b);
  } else if (it.kind === "bot") {
    div.className = "cmsg bot";
    div.innerHTML = `<span class="cavatar">${logo(chat.cli, 22)}</span>`;
    const b = document.createElement("div");
    b.className = "bubble md";
    b.appendChild(render(it.text));
    div.appendChild(b);
  } else if (it.kind === "tool") {
    div.className = `ctool ${it.state}`;
    div.innerHTML = `<span class="cdot"></span><b>${esc(it.name || "")}</b><span class="mono">${esc(it.title || "")}</span>`;
  } else if (it.kind === "note") {
    div.className = `cnote${it.warn ? " warn" : ""}`;
    div.textContent = it.text;
  } else if (it.kind === "ask") {
    div.className = `cask${it.done ? " done" : ""}`;
    if (it.kind === "ask" && it.questions) {
      div.innerHTML =
        `<div class="ct">${esc(it.title)}</div>` +
        it.questions
          .map(
            (q, qi) =>
              `<div class="cq" data-q="${qi}">${q.header ? `<span class="chdr">${esc(q.header)}</span>` : ""}<div>${esc(q.question)}</div>` +
              `<div class="copts">${q.options.map((o, oi) => `<button data-opt="${oi}" title="${esc(o.description || "")}"${it.done ? " disabled" : ""}>${esc(o.label)}</button>`).join("")}</div>` +
              `<input class="field" data-free="${qi}" placeholder="직접 쓰기"${it.done ? " disabled" : ""}></div>`,
          )
          .join("") +
        (it.done
          ? `<div class="cdone">${it.done === "gone" ? "닫힘" : it.done === "answer" ? `답함: ${esc(Object.values(it.answers || {}).join(", "))}` : "거절함"}</div>`
          : `<div class="cbtns"><button class="primary" data-a="answer">보내기</button><button data-a="deny">거절</button></div>`);
    } else {
      div.innerHTML =
        `<div class="ct">${esc(it.title)}</div>` +
        (it.detail ? `<div class="cdetail mono">${esc(it.detail)}</div>` : "") +
        (it.reason ? `<div class="creason">${esc(it.reason)}</div>` : "") +
        (it.done
          ? `<div class="cdone">${it.done === "allow" ? "허용함" : it.done === "deny" ? "거절함" : "닫힘"}</div>`
          : `<div class="cbtns"><button class="primary" data-a="allow">한 번 허용</button><button data-a="deny">거절</button></div>`);
    }
  }
  return div;
}

function head() {
  const ws = wsById(chat.ws || S.activeWs);
  const seg = ["claude", "codex"]
    .map((c) => `<button data-cli="${c}" class="${chat.cli === c ? "on" : ""}" title="${LABEL[c]}">${logo(c, 16)}<span>${LABEL[c]}</span></button>`)
    .join("");
  return (
    `<div class="chead"><div class="seg cseg">${seg}</div><span class="cws" title="${esc(ws ? ws.path : "")}">${esc(ws ? ws.name : "")}</span>` +
    `<span class="fill"></span><button class="ib" data-a="new" title="새 대화" aria-label="새 대화">${ICON.plus(14)}</button>` +
    `<button class="ib" data-a="close" title="닫기" aria-label="닫기">${ICON.close()}</button></div>`
  );
}

let drawnCount = 0;
let drawnCli = null;

/** The agent pictures changed between characters and logos: swap them in place (a half-answered card, the
 * scroll position and everything else stay as they are). */
export function redrawChat() {
  const el = box();
  if (!el || el.hidden || !el.querySelector(".clist")) return;
  el.querySelector(".chead-slot").innerHTML = head();
  for (const a of el.querySelectorAll(".clist .cavatar")) a.innerHTML = logo(chat.cli, 22);
  const empty = el.querySelector(".clist .cempty");
  if (empty) empty.innerHTML = `${logo(chat.cli, 44)}<span>${LABEL[chat.cli]}</span>`;
}

function draw() {
  const el = box();
  if (!el || el.hidden) return;
  if (!el.querySelector(".clist")) {
    el.innerHTML =
      `<div class="chead-slot"></div><div class="clist" role="log"></div>` +
      `<div class="cinput"><textarea rows="1" placeholder="메시지" aria-label="메시지"></textarea><button class="csend primary" data-a="send" aria-label="보내기">보내기</button></div>`;
    drawnCount = 0;
  }
  el.querySelector(".chead-slot").innerHTML = head();
  const list = el.querySelector(".clist");
  const stick = near(list);
  // Items are appended; the last few may change (a streaming bubble, a tool finishing, a card answered).
  if (drawnCli !== chat.cli || drawnCount > chat.items.length) {
    list.textContent = "";
    drawnCount = 0;
    drawnCli = chat.cli;
  }
  const from = Math.max(0, Math.min(drawnCount, chat.items.length) - 3);
  for (let i = from; i < chat.items.length; i++) {
    const old = list.querySelector(`[data-i="${i}"]`);
    const node = itemNode(chat.items[i], i);
    if (old) {
      // Keep a card being typed into.
      if (old.contains(document.activeElement) && chat.items[i].kind === "ask" && !chat.items[i].done) continue;
      old.replaceWith(node);
    } else list.appendChild(node);
  }
  drawnCount = chat.items.length;
  if (!chat.items.length) list.innerHTML = `<div class="cempty">${logo(chat.cli, 44)}<span>${LABEL[chat.cli]}</span></div>`;
  else list.querySelector(".cempty")?.remove();
  if (stick) list.scrollTop = list.scrollHeight;
  const btn = el.querySelector(".csend");
  const busy = chat.phase !== "idle";
  btn.textContent = busy ? "중지" : "보내기";
  btn.dataset.a = busy ? "stop" : "send";
  btn.classList.toggle("primary", !busy);
}

function focusInput() {
  const ta = box().querySelector("textarea");
  if (ta) ta.focus();
}

function wire() {
  wired = true;
  const el = box();
  el.addEventListener("click", (ev) => {
    const link = ev.target.closest("a[data-href]");
    if (link) {
      ev.preventDefault();
      send({ t: "open", url: link.dataset.href });
      return;
    }
    const b = ev.target.closest("button");
    if (!b) return;
    if (b.dataset.cli) return setCli(b.dataset.cli);
    const card = b.closest(".cask");
    const item = card ? chat.items[Number(card.dataset.i)] : null;
    if (b.dataset.opt !== undefined && item && !item.done) {
      const q = b.closest(".cq");
      for (const o of q.querySelectorAll("[data-opt]")) o.classList.toggle("on", o === b);
      q.querySelector("[data-free]").value = "";
      return;
    }
    switch (b.dataset.a) {
      case "close":
        return toggleChat(false);
      case "new":
        return newChat();
      case "send": {
        const ta = el.querySelector("textarea");
        sendText(ta.value);
        ta.value = "";
        ta.style.height = "";
        return;
      }
      case "stop":
        if (chat.adapter) write(chat.adapter.stop());
        return;
      case "allow":
      case "deny":
        if (!item || item.done || !chat.adapter) return;
        write(chat.adapter.decide(item.id, b.dataset.a === "allow"));
        item.done = b.dataset.a;
        if (item.questions) item.done = "deny";
        return draw();
      case "answer": {
        if (!item || item.done || !chat.adapter) return;
        const answers = {};
        item.questions.forEach((q, qi) => {
          const box = card.querySelector(`.cq[data-q="${qi}"]`);
          const free = box.querySelector("[data-free]").value.trim();
          const picked = box.querySelector("[data-opt].on");
          const a = free || (picked ? q.options[Number(picked.dataset.opt)].label : "");
          if (a) answers[q.key] = a;
        });
        if (!Object.keys(answers).length) return;
        write(chat.adapter.answer(item.id, answers));
        item.done = "answer";
        item.answers = answers;
        return draw();
      }
    }
  });
  el.addEventListener("keydown", (ev) => {
    const ta = ev.target.closest("textarea");
    if (!ta) return;
    // Enter sends, Shift+Enter is a new line; never while the IME is composing a syllable.
    if (ev.key === "Enter" && !ev.shiftKey && !ev.isComposing && ev.keyCode !== 229) {
      ev.preventDefault();
      if (chat.phase === "idle" || ta.value.trim()) {
        sendText(ta.value);
        ta.value = "";
        ta.style.height = "";
      }
    } else if (ev.key === "Escape") {
      ev.preventDefault();
      toggleChat(false);
    }
  });
  el.addEventListener("input", (ev) => {
    const ta = ev.target.closest("textarea");
    if (!ta) return;
    ta.style.height = "";
    ta.style.height = `${Math.min(ta.scrollHeight, 160)}px`;
  });
}

/** Tests: the conversation as data. */
export const chatState = () => chat;
