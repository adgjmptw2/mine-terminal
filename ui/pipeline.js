// The pipeline panel (right side, where the side chat goes; one of them at a time): the user's dev pipeline as group
// chats, one room per task, drawn like Instagram DMs in mine's colours (user 12/13) — the agents' bubbles on the left
// in runs (name over the first, picture by the last), Jev's decisions as centred notes, time lines between, who is
// typing; the user's own messages on the right. Read from the pipeline's own log (src/pipeline.rs reads events.jsonl
// while this is open). A room started from a mine tab (jev.py start records the pane) has a message box: what is sent
// is typed into that tab's Claude Code as if typed there, pictures (Ctrl+V, the button, or dropped) by their path.
import { send, on } from "./ipc.js";
import { S, esc, focusedPane } from "./state.js";
import { ICON, logo } from "./icons.js";
import { render } from "./chat-md.js";
import { toggleChat, chatOpen } from "./chat.js";
import { parseLines, group, messages, typing, lastLine, annotate, fmtWait, ACTOR, STATE, repoName, fmtTime } from "./pipeline-model.js";

const box = () => document.getElementById("pipeline");

const P = {
  events: [],
  tasks: [],
  /** The task shown, or null for the list. */
  view: null,
  missing: false,
  path: "",
  loaded: false,
  /** path -> { text, truncated, error } */
  files: new Map(),
  /** Files whose <details> are open (kept across redraws). */
  openFiles: new Set(),
  req: 0,
  pending: new Map(),
  /** task id -> its `last` when the user last looked at it (unread dots); kept in localStorage, read on first open. */
  seen: null,
  /** This mine's run (MINE_RUN in its tabs): only rooms started in it can type into their tab. */
  run: "",
  /** task id -> { text, images: [{ req, name }] (in the order picked; no name while it uploads), note } — what is
   * being written in each room, and why its last try went wrong. */
  drafts: new Map(),
  /** picture request -> task id it was added in. */
  imgReq: new Map(),
  /** The message on its way: { req, task, text, names }. */
  sending: null,
};
let wired = false;
/** Ticks the "입력 중 · N분" text while someone types, and redraws when a typing step goes stale (no log line comes
 * then). */
let typingTimer = 0;
/** Who types in each task when last drawn: a change on a tick (a step went stale) redraws. */
let typingKey = "";
const typingNow = (now) => P.tasks.map((t) => typing(t, now).length).join();
const SEEN_KEY = "nook.pipeline.seen";

function loadSeen() {
  try {
    const v = JSON.parse(localStorage.getItem(SEEN_KEY) || "null");
    return v && typeof v === "object" ? v : null;
  } catch {
    return null;
  }
}

function saveSeen() {
  try {
    // Only the newest 200 rooms are remembered.
    const when = (v) => String(v && typeof v === "object" ? v.t : v);
    const keep = Object.entries(P.seen).sort((a, b) => when(b[1]).localeCompare(when(a[1]))).slice(0, 200);
    localStorage.setItem(SEEN_KEY, JSON.stringify(Object.fromEntries(keep)));
  } catch {
    // storage full or off: dots just come back
  }
}

/** First time ever: everything already there counts as read. A room on screen is read. */
function markSeen() {
  let changed = false;
  if (!P.seen) {
    P.seen = Object.fromEntries(P.tasks.map((t) => [t.id, mark(t)]));
    changed = true;
  }
  const task = P.view && P.tasks.find((t) => t.id === P.view);
  if (task && !sameMark(P.seen[task.id], mark(task))) {
    P.seen[task.id] = mark(task);
    changed = true;
  }
  if (changed) saveSeen();
}

/** What "read" means for a task: its last time and how many lines (two lines in the same second still count). */
const mark = (t) => ({ t: t.last, n: t.events.filter((e) => e.kind !== "gist").length });
const sameMark = (a, b) => !!a && typeof a === "object" && a.t === b.t && a.n === b.n;

function unread(t) {
  if (!P.seen || t.id === P.view) return false;
  const s = P.seen[t.id];
  if (s === undefined) return true;
  if (typeof s === "string") return String(t.last) > s;
  const m = mark(t);
  return String(m.t) > String(s.t) || (m.t === s.t && m.n > (Number(s.n) || 0));
}

export const pipelineOpen = () => !!box() && !box().hidden;

export function togglePipeline(force) {
  const el = box();
  const show = force ?? el.hidden;
  if (show === !el.hidden) return;
  el.hidden = !show;
  document.body.classList.toggle("pipeline-open", show);
  if (show) {
    // One panel on the right at a time.
    if (chatOpen()) toggleChat(false);
    if (!wired) wire();
    if (!P.seen) P.seen = loadSeen();
    P.loaded = false;
    // Files are read again (they may have changed), and a reply asked for before closing is not waited for.
    P.files.clear();
    P.pending.clear();
    send({ t: "pipeline-open" });
    draw();
  } else {
    // Closed: nothing reads the file any more.
    send({ t: "pipeline-close" });
    stopTyping();
    const p = focusedPane();
    if (p) p.focus();
  }
}

on("pipeline-lines", (m) => {
  if (m.reset) {
    // A reply to a request made before the reset (refused: the list it was checked against was empty) is dropped;
    // draw() asks again for open files.
    P.events = [];
    P.files.clear();
    P.pending.clear();
  }
  P.events.push(...parseLines(m.lines));
  P.tasks = group(P.events);
  P.missing = !!m.missing;
  P.path = m.path || "";
  if (m.run) P.run = m.run;
  P.loaded = true;
  draw();
});

on("pipeline-file", (m) => {
  const path = P.pending.get(m.req);
  if (!path) return;
  P.pending.delete(m.req);
  P.files.set(path, { text: m.text || "", truncated: !!m.truncated, error: m.error || "" });
  fillFile(path);
});

function head() {
  const task = P.view && P.tasks.find((t) => t.id === P.view);
  const title = task
    ? `<button class="ib" data-a="back" title="목록" aria-label="목록">${ICON.back(14)}</button><span class="ptitle-head" title="${esc(task.title)}">${esc(task.title || repoName(task.repo))}</span>`
    : `<b class="phead-name">파이프라인</b>`;
  return `<div class="chead">${title}<span class="fill"></span><button class="ib" data-a="close" title="닫기" aria-label="닫기">${ICON.close()}</button></div>`;
}

function listHtml() {
  if (!P.loaded) return `<div class="cnote">읽는 중…</div>`;
  if (P.missing) return `<div class="cempty"><span>기록 파일이 없습니다</span><span class="pmono">${esc(P.path)}</span></div>`;
  if (!P.tasks.length) return `<div class="cempty"><span>아직 기록이 없습니다</span></div>`;
  const now = Date.now();
  // Like a list of chats: the picture of who spoke last (or is typing), the title and time, then the last line.
  return P.tasks
    .map((t) => {
      const last = lastLine(t, now);
      return (
        `<button class="ptask${unread(t) ? " unread" : ""}" data-task="${esc(t.id)}">` +
        `<span class="cavatar">${avatar(last.who, 32)}</span><span class="pcol">` +
        `<span class="plrow"><span class="ptitle" title="${esc(t.title)}">${esc(t.title || "(제목 없음)")}</span><span class="prepo">${esc(repoName(t.repo))}</span><span class="ptime">${esc(fmtTime(t.last))}</span></span>` +
        `<span class="plrow"><span class="plast">${esc(last.text)}</span><span class="pstate s-${t.state}">${STATE[t.state]}</span><span class="pdot" aria-label="새 말"></span></span>` +
        `</span></button>`
      );
    })
    .join("");
}

function fileHtml(f) {
  const open = P.openFiles.has(f.path);
  return `<details class="pfile" data-path="${esc(f.path)}"${open ? " open" : ""}><summary>${esc(f.label)}</summary><div class="pbody md"></div></details>`;
}

const avatar = (who, n = 32) => logo(ACTOR[who]?.logo || "claude", n);

const imgUrl = (n) => `/pipeline-images/${n}`;

/** A message bubble: the user's on the right; an agent's on the left with its name over the first of a run and its
 * picture by the last; an answer shows what it replies to above it. */
function msgHtml(m) {
  const me = !!m.self;
  const head = !me && (m.pos === "first" || m.pos === "single");
  const pic = !me && (m.pos === "last" || m.pos === "single");
  const to = m.to ? `<span class="pto">@${esc(ACTOR[m.to]?.name || m.to)}</span> ` : "";
  const text = m.text.length || to ? `<div class="ptext">${to}${m.text.map(esc).join("<br>")}</div>` : "";
  const imgs = (m.images || []).map((n) => `<img class="pimg" src="${imgUrl(n)}" alt="사진" data-img="${esc(n)}">`).join("");
  const files = m.files.map(fileHtml).join("");
  const tag = m.tag ? `<span class="ptag">${esc(m.tag)}</span>` : "";
  const reply = m.reply ? `<div class="preply"><span class="prlabel">${esc(m.reply.name)}에게 답장</span><span class="prquote">${esc(m.reply.text)}</span></div>` : "";
  const name = head ? `<div class="pname">${esc(m.name)}${tag}</div>` : "";
  const meta = [m.meta, !head && tag ? m.tag : ""].filter(Boolean).join(" · ");
  const sub = m.sub ? `<div class="psub">${esc(m.sub)}</div>` : "";
  const only = !text && !files && imgs ? " only" : "";
  const avatarCell = me ? "" : `<span class="cavatar">${pic ? avatar(m.who, 28) : ""}</span>`;
  return (
    `<div class="pmsg pos-${m.pos}${me ? " me" : ""}">${reply}${name}` +
    `<div class="pmrow">${avatarCell}<div class="pbubble${only}" title="${esc(m.t || "")}">${text}${imgs}${files}</div></div>` +
    `${meta ? `<div class="pmeta">${esc(meta)}</div>` : ""}${sub}</div>`
  );
}

/** A room as Instagram DMs (pipeline-model `annotate`): time lines, runs of bubbles, Jev as centred notes, typing. */
function taskHtml(task) {
  const rows = [];
  for (const m of annotate(messages(task))) {
    if (m.stamp) rows.push(`<div class="pday"><span>${esc(m.stamp)}</span></div>`);
    if (m.note) {
      const meta = m.meta ? `<div class="psub">${esc(m.meta)}</div>` : "";
      const sub = m.sub ? `<div class="psub">${esc(m.sub)}</div>` : "";
      rows.push(`<div class="pnote"><div class="ptext"><b>${esc(m.name)}</b> ${m.text.map(esc).join(" · ")}</div>${meta}${sub}</div>`);
      continue;
    }
    rows.push(msgHtml(m));
  }
  const now = Date.now();
  for (const b of typing(task, now)) {
    rows.push(
      `<div class="ptyping" data-since="${b.since}"><div class="pmrow"><span class="cavatar">${avatar(b.who, 28)}</span>` +
        `<div class="pbubble ptybub"><span class="pdots"><i></i><i></i><i></i></span></div></div>` +
        `<div class="pmeta"><b>${esc(b.name)}</b> <span class="pwait">입력 중 · ${esc(fmtWait(b.since, now))}</span></div></div>`,
    );
  }
  return rows.join("") || `<div class="cnote">단계가 없습니다</div>`;
}

// ---- the message box -------------------------------------------------------------------------------------------

const PHOTO_ICON =
  '<svg width="18" height="18" viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><rect x="2" y="3" width="14" height="12" rx="3"></rect><circle cx="6.5" cy="7.5" r="1.4"></circle><path d="M2.5 13l4-4 3 3 2-2 4 4"></path></svg>';
const COMPOSER =
  `<div class="pcomp" hidden><div class="pthumbs"></div><div class="pbar">` +
  `<button class="ib round" data-a="pick" title="사진" aria-label="사진">${PHOTO_ICON}</button>` +
  `<textarea rows="1" aria-label="메시지"></textarea><button class="psend" data-a="psend">보내기</button></div>` +
  `<div class="pcnote" role="status"></div><input type="file" accept="image/png,image/jpeg,image/gif,image/webp" multiple hidden></div>`;
const MAX_IMAGES = 6;
const MAX_IMAGE_BYTES = 10 * 1024 * 1024;

const current = () => (P.view && P.tasks.find((t) => t.id === P.view)) || null;
const draft = (id) => {
  if (!P.drafts.has(id)) P.drafts.set(id, { text: "", images: [], note: "" });
  return P.drafts.get(id);
};
const uploading = (d) => d.images.filter((x) => !x.name).length;

/** The room can type into its task's Claude Code: it was started from a tab of this mine run (Rust checks the rest:
 * the tab still open, Claude Code running in it, no later task there). */
const canSend = (task) => !!task && !!task.pane && !!task.mineRun && task.mineRun === P.run;
const whyNot = (task) =>
  !task.pane || !task.mineRun ? "mine 탭에서 시작한 작업에만 보낼 수 있어요" : "전에 켠 mine에서 시작한 작업이에요";

function autosize(ta) {
  ta.style.height = "";
  ta.style.height = `${Math.min(ta.scrollHeight, 140)}px`;
  ta.style.overflowY = ta.scrollHeight > 140 ? "auto" : "hidden";
}

/** Shows the box for the room on screen (hidden on the list); switching rooms swaps the drafts. */
function syncComposer(task) {
  const c = box().querySelector(".pcomp");
  if (!c) return;
  c.hidden = !task;
  if (!task) return;
  const ta = c.querySelector("textarea");
  if (c.dataset.task !== task.id) {
    if (c.dataset.task) draft(c.dataset.task).text = ta.value;
    c.dataset.task = task.id;
    ta.value = draft(task.id).text;
    autosize(ta);
  }
  const ok = canSend(task);
  const d = draft(task.id);
  // While its message is on the way the box stays as it is (what was sent is taken out when it has gone).
  const busy = P.sending?.task === task.id;
  c.classList.toggle("off", !ok);
  ta.disabled = !ok;
  ta.readOnly = busy;
  ta.placeholder = ok ? "메시지 보내기…" : "보낼 수 없는 방이에요";
  c.querySelector('[data-a="pick"]').disabled = !ok || busy;
  c.querySelector(".pthumbs").innerHTML = d.images
    .map((x) =>
      x.name
        ? `<span class="pthumb"><img src="${imgUrl(x.name)}" alt=""><button data-a="unpick" data-req="${x.req}" aria-label="빼기">×</button></span>`
        : `<span class="pthumb wait">올리는 중</span>`,
    )
    .join("");
  // Why its last try went wrong (red), or why this room cannot write (grey).
  const note = c.querySelector(".pcnote");
  note.textContent = d.note || (ok ? "" : whyNot(task));
  note.classList.toggle("info", !d.note);
  note.hidden = !note.textContent;
  c.classList.toggle("has", ok && !P.sending && (!!ta.value.trim() || d.images.length > 0));
}

/** Pictures for the room on screen (pasted, picked or dropped), kept by Rust in data\pipeline-images. */
function addImageFiles(files) {
  const task = current();
  if (!canSend(task)) return;
  if (P.sending?.task === task.id) return;
  const d = draft(task.id);
  for (const f of files) {
    if (d.images.length >= MAX_IMAGES) {
      d.note = `사진은 한 번에 ${MAX_IMAGES}장까지예요`;
      break;
    }
    if (f.size > MAX_IMAGE_BYTES) {
      d.note = "사진은 10MB까지예요";
      continue;
    }
    // Its place is kept from now: pictures go in the order they were picked, whichever uploads first.
    const req = ++P.req;
    d.images.push({ req, name: "" });
    P.imgReq.set(req, task.id);
    const r = new FileReader();
    r.onload = () => send({ t: "pipeline-image", req, data: String(r.result).split(",")[1] || "" });
    r.onerror = () => {
      P.imgReq.delete(req);
      d.images = d.images.filter((x) => x.req !== req);
      d.note = "사진을 읽지 못했어요";
      syncComposer(current());
    };
    r.readAsDataURL(f);
  }
  syncComposer(task);
}

/** Files dropped on the panel (app.js): the pictures among them go into the room on screen. */
function dropOnPanel(paths) {
  const task = current();
  if (!canSend(task)) return;
  if (P.sending?.task === task.id) return;
  const d = draft(task.id);
  for (const path of paths.filter((p) => /\.(png|jpe?g|gif|webp)$/i.test(p))) {
    if (d.images.length >= MAX_IMAGES) {
      d.note = `사진은 한 번에 ${MAX_IMAGES}장까지예요`;
      break;
    }
    const req = ++P.req;
    d.images.push({ req, name: "" });
    P.imgReq.set(req, task.id);
    send({ t: "pipeline-import-image", req, path });
  }
  syncComposer(task);
}

on("pipeline-image", (m) => {
  const id = P.imgReq.get(m.req);
  if (!id) return;
  P.imgReq.delete(m.req);
  const d = draft(id);
  const slot = d.images.find((x) => x.req === m.req);
  if (m.name && slot) {
    slot.name = m.name;
    if (d.note === "사진 올리는 중이에요" && !uploading(d)) d.note = "";
  }
  else {
    // Taken out while it uploaded (or refused): nothing waits for it.
    if (m.name) send({ t: "pipeline-discard-image", name: m.name });
    d.images = d.images.filter((x) => x.req !== m.req);
    if (!m.name) d.note = m.error || "사진을 못 올렸어요";
  }
  syncComposer(current());
});

function sendRoom() {
  const task = current();
  const c = box().querySelector(".pcomp");
  if (!canSend(task) || P.sending || !c) return;
  const ta = c.querySelector("textarea");
  const d = draft(task.id);
  const text = ta.value.trim();
  if (!text && !d.images.length) return;
  if (uploading(d)) {
    d.note = "사진 올리는 중이에요";
    return syncComposer(task);
  }
  const req = ++P.req;
  const names = d.images.map((x) => x.name);
  P.sending = { req, task: task.id, text: ta.value, names };
  d.note = "";
  send({ t: "pipeline-send", req, task: task.id, text, images: names });
  syncComposer(task);
}

on("pipeline-sent", (m) => {
  if (!P.sending || P.sending.req !== m.req) return;
  const { task: id, text, names } = P.sending;
  P.sending = null;
  const d = draft(id);
  if (m.ok) {
    // Only what was sent goes; anything added meanwhile stays.
    d.images = d.images.filter((x) => !names.includes(x.name));
    d.note = "";
    const c = box().querySelector(".pcomp");
    const ta = c && c.dataset.task === id ? c.querySelector("textarea") : null;
    if (ta && ta.value === text) {
      ta.value = "";
      autosize(ta);
    }
    if (!ta && d.text === text) d.text = "";
  } else d.note = m.error || "못 보냈어요";
  syncComposer(current());
});

/** Only the minutes change while someone types: one text node each, no redraw (selection and open files stay). A
 * step that went stale meanwhile redraws (room and list). */
function tickTyping() {
  const el = box();
  if (!el || el.hidden) return stopTyping();
  const now = Date.now();
  if (typingNow(now) !== typingKey) return draw();
  for (const r of el.querySelectorAll(".ptyping")) {
    const w = r.querySelector(".pwait");
    if (w) w.textContent = `입력 중 · ${fmtWait(Number(r.dataset.since), now)}`;
  }
}

function stopTyping() {
  if (typingTimer) clearInterval(typingTimer);
  typingTimer = 0;
}

const near = (el) => el.scrollHeight - el.scrollTop - el.clientHeight < 40;

function draw() {
  const el = box();
  if (!el || el.hidden) return;
  // The message box is made once, outside the list: redrawing the list keeps what is being typed (and composed).
  if (!el.querySelector(".clist")) el.innerHTML = `<div class="chead-slot"></div><div class="clist plist" role="log"></div>${COMPOSER}`;
  el.querySelector(".chead-slot").innerHTML = head();
  const list = el.querySelector(".clist");
  const task = P.view && P.tasks.find((t) => t.id === P.view);
  if (P.view && !task) P.view = null;
  const stick = task && near(list);
  const top = list.scrollTop;
  list.classList.toggle("proom", !!task);
  list.innerHTML = task ? taskHtml(task) : listHtml();
  for (const path of new Set([...list.querySelectorAll("details.pfile[open]")].map((d) => d.dataset.path))) fillFile(path);
  list.scrollTop = stick ? list.scrollHeight : top;
  syncComposer(task);
  if (P.loaded) markSeen();
  typingKey = typingNow(Date.now());
  if (/[1-9]/.test(typingKey)) {
    if (!typingTimer) typingTimer = setInterval(tickTyping, 30000);
  } else stopTyping();
}

/** Put a loaded file into every open <details> showing it (one brief can go to two agents), asking Rust for it the
 * first time. */
function fillFile(path) {
  const open = [...box().querySelectorAll("details.pfile[open]")].filter((x) => x.dataset.path === path);
  if (!open.length) return;
  const f = P.files.get(path);
  if (!f && ![...P.pending.values()].includes(path)) {
    const req = ++P.req;
    P.pending.set(req, path);
    send({ t: "pipeline-read", req, path });
  }
  for (const d of open) {
    const body = d.querySelector(".pbody");
    if (!f) {
      body.textContent = "읽는 중…";
      continue;
    }
    body.textContent = "";
    if (f.error) {
      body.textContent = f.error;
      continue;
    }
    body.appendChild(render(f.text || "(비어 있음)"));
    if (f.truncated) body.insertAdjacentHTML("beforeend", `<p class="cnote">256 KB까지만 보입니다</p>`);
  }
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
    const zoom = ev.target.closest(".pzoom");
    if (zoom) return zoom.remove();
    const img = ev.target.closest("img.pimg");
    if (img) {
      el.insertAdjacentHTML("beforeend", `<div class="pzoom" role="dialog" aria-label="사진"><img src="${esc(img.getAttribute("src"))}" alt="사진"></div>`);
      return;
    }
    const t = ev.target.closest(".ptask");
    if (t) {
      P.view = t.dataset.task;
      draw();
      const list = el.querySelector(".clist");
      list.scrollTop = list.scrollHeight;
      return;
    }
    const b = ev.target.closest("button");
    if (!b) return;
    if (b.dataset.a === "close") togglePipeline(false);
    else if (b.dataset.a === "back") {
      P.view = null;
      draw();
    } else if (b.dataset.a === "pick") el.querySelector('.pcomp input[type="file"]').click();
    else if (b.dataset.a === "psend") sendRoom();
    else if (b.dataset.a === "unpick") {
      const task = current();
      if (!task || P.sending?.task === task.id) return;
      const d = draft(task.id);
      const gone = d.images.find((x) => String(x.req) === b.dataset.req);
      d.images = d.images.filter((x) => x !== gone);
      // Never sent: its file goes too.
      if (gone?.name) send({ t: "pipeline-discard-image", name: gone.name });
      syncComposer(task);
    }
  });
  el.addEventListener("change", (ev) => {
    const input = ev.target.closest('.pcomp input[type="file"]');
    if (!input) return;
    addImageFiles([...input.files]);
    input.value = "";
  });
  // Ctrl+V with a picture on the clipboard: it goes with the message (text on the clipboard pastes as usual).
  el.addEventListener("paste", (ev) => {
    if (!ev.target.closest(".pcomp textarea")) return;
    const files = [...(ev.clipboardData?.files || [])].filter((f) => /^image\//.test(f.type));
    if (!files.length) return;
    if (!ev.clipboardData.getData("text/plain")) ev.preventDefault();
    addImageFiles(files);
  });
  el.addEventListener("input", (ev) => {
    const ta = ev.target.closest(".pcomp textarea");
    if (!ta) return;
    autosize(ta);
    const task = current();
    if (task) draft(task.id).text = ta.value;
    syncComposer(task);
  });
  // <details> toggles do not bubble: listen in the capture phase.
  el.addEventListener(
    "toggle",
    (ev) => {
      const d = ev.target;
      if (!d.matches || !d.matches("details.pfile")) return;
      if (d.open) {
        P.openFiles.add(d.dataset.path);
        fillFile(d.dataset.path);
      } else P.openFiles.delete(d.dataset.path);
    },
    true,
  );
  el.addEventListener("keydown", (ev) => {
    // Enter sends, Shift+Enter is a new line; never while the IME is composing a syllable.
    if (ev.target.closest(".pcomp textarea") && ev.key === "Enter" && !ev.shiftKey && !ev.isComposing && ev.keyCode !== 229) {
      ev.preventDefault();
      return sendRoom();
    }
    if (ev.key === "Escape" && el.querySelector(".pzoom")) {
      ev.preventDefault();
      return el.querySelector(".pzoom").remove();
    }
    if (ev.key === "Escape") {
      ev.preventDefault();
      if (P.view) {
        P.view = null;
        draw();
      } else togglePipeline(false);
    }
  });
  S.hooks.closePipeline = () => togglePipeline(false);
  S.hooks.pipelineDrop = dropOnPanel;
}

/** Draws the panel again (the agent pictures changed between characters and logos). */
export const redrawPipeline = () => draw();

/** Smoke tests read the panel's state through this. */
export const pipelineState = () => ({ ...P, open: pipelineOpen(), typingTimer: !!typingTimer });
