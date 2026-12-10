// The pipeline panel (right side, where the side chat goes; one of them at a time): who said what in the user's dev
// pipeline, per task — Jev picking the depth, Claude's briefs, Neon's plan, Astra's or Carbon's review, Jev's next
// step. Read only from the pipeline's own log (src/pipeline.rs reads events.jsonl while this is open); no agent is
// asked anything, so it costs no tokens. Briefs and answers load when opened.
import { send, on } from "./ipc.js";
import { S, esc, focusedPane } from "./state.js";
import { ICON, logo } from "./icons.js";
import { render } from "./chat-md.js";
import { toggleChat, chatOpen } from "./chat.js";
import { parseLines, group, bubbles, ACTOR, STATE, repoName, fmtTime } from "./pipeline-model.js";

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
};
let wired = false;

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
    P.loaded = false;
    // Files are read again (they may have changed), and a reply asked for before closing is not waited for.
    P.files.clear();
    P.pending.clear();
    send({ t: "pipeline-open" });
    draw();
  } else {
    // Closed: nothing reads the file any more.
    send({ t: "pipeline-close" });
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
    : `<b class="phead-name">파이프라인</b><span class="cws">토큰 안 씀 · 기록만 읽음</span>`;
  return `<div class="chead">${title}<span class="fill"></span><button class="ib" data-a="close" title="닫기" aria-label="닫기">${ICON.close()}</button></div>`;
}

function listHtml() {
  if (!P.loaded) return `<div class="cnote">읽는 중…</div>`;
  if (P.missing) return `<div class="cempty"><span>기록 파일이 없습니다</span><span class="pmono">${esc(P.path)}</span></div>`;
  if (!P.tasks.length) return `<div class="cempty"><span>아직 기록이 없습니다</span></div>`;
  return P.tasks
    .map(
      (t) =>
        `<button class="ptask" data-task="${esc(t.id)}">` +
        `<span class="prow"><span class="prepo">${esc(repoName(t.repo))}</span><span class="pstate s-${t.state}">${STATE[t.state]}</span><span class="ptime">${esc(fmtTime(t.last))}</span></span>` +
        `<span class="ptitle">${esc(t.title || "(제목 없음)")}</span></button>`,
    )
    .join("");
}

function fileHtml(f) {
  const open = P.openFiles.has(f.path);
  return `<details class="pfile" data-path="${esc(f.path)}"${open ? " open" : ""}><summary>${esc(f.label)}</summary><div class="pbody md"></div></details>`;
}

function taskHtml(task) {
  const rows = [];
  for (const e of task.events) {
    const time = fmtTime(e.t);
    for (const b of bubbles(e)) {
      const lines = b.lines.map((l) => `<div>${esc(l)}</div>`).join("");
      const inner = `<div class="phead">${esc(b.head)}<span class="ptime">${esc(time)}</span></div>${lines}${b.file ? fileHtml(b.file) : ""}`;
      rows.push(
        b.side === "right"
          ? `<div class="cmsg user pmsg"><div class="bubble">${inner}</div><span class="cavatar">${logo(ACTOR[b.who].logo, 22)}</span></div>`
          : `<div class="cmsg bot pmsg"><span class="cavatar">${logo(ACTOR[b.who].logo, 22)}</span><div class="bubble">${inner}</div></div>`,
      );
    }
  }
  return rows.join("") || `<div class="cnote">단계가 없습니다</div>`;
}

const near = (el) => el.scrollHeight - el.scrollTop - el.clientHeight < 40;

function draw() {
  const el = box();
  if (!el || el.hidden) return;
  if (!el.querySelector(".clist")) el.innerHTML = `<div class="chead-slot"></div><div class="clist plist" role="log"></div>`;
  el.querySelector(".chead-slot").innerHTML = head();
  const list = el.querySelector(".clist");
  const task = P.view && P.tasks.find((t) => t.id === P.view);
  if (P.view && !task) P.view = null;
  const stick = task && near(list);
  const top = list.scrollTop;
  list.innerHTML = task ? taskHtml(task) : listHtml();
  for (const path of new Set([...list.querySelectorAll("details.pfile[open]")].map((d) => d.dataset.path))) fillFile(path);
  list.scrollTop = stick ? list.scrollHeight : top;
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
    }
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
    if (ev.key === "Escape") {
      ev.preventDefault();
      if (P.view) {
        P.view = null;
        draw();
      } else togglePipeline(false);
    }
  });
  S.hooks.closePipeline = () => togglePipeline(false);
}

/** Draws the panel again (the agent pictures changed between characters and logos). */
export const redrawPipeline = () => draw();

/** Smoke tests read the panel's state through this. */
export const pipelineState = () => ({ ...P, open: pipelineOpen() });
