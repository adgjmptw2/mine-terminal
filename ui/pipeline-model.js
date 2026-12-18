// The pipeline panel's data: the dev pipeline's events (lines of events.jsonl, written by jev.py, astra.py,
// agy-review.ps1, scribe.py and claude-watch.py) grouped into tasks, each read as a group chat. Pure (node tests);
// ui/pipeline.js draws it.
//
// A step (plan, review, recheck) may come as two lines sharing a step_id: phase "begin" when it starts (Claude's ask,
// and the agent shows as typing) and the end (the agent's answer; `say` is its own TLDR line). A "gist" line is a
// summary of that answer written later by a cheaper model (shown in the same bubble, tagged). A "say" line is
// someone talking (Claude's progress). Older lines have no step_id: the end line then carries the ask too.

/** Who speaks: the name shown and whose picture (ui/icons.js `logo`). */
export const ACTOR = {
  jev: { name: "Jev", logo: "opencode" },
  neon: { name: "Neon", logo: "agy" },
  carbon: { name: "Carbon", logo: "agy" },
  astra: { name: "Astra", logo: "codex" },
  sol: { name: "Sol", logo: "codex" },
  claude: { name: "Claude", logo: "claude" },
  deepseek: { name: "DeepSeek", logo: "opencode" },
  // The user, writing in a room (12/13): on the right, no picture.
  user: { name: "나", logo: "" },
};
const KIND = { start: "시작", plan: "계획", review: "검수", recheck: "재확인", next: "다음 단계", scout: "정찰" };
/** Lines that move a task along; "say", "gist" and a scout's lookup are talk about it. */
const LIFECYCLE = new Set(["start", "plan", "review", "recheck", "next"]);
/** Kinds that come as a begin line and an end line sharing a step_id. */
const STEP = new Set(["plan", "review", "recheck", "scout"]);
const BY = { deepseek: "요약", auto: "자동" };
/** A step that began this long ago without an end has died: it no longer shows as typing. */
export const STALE_MS = 45 * 60 * 1000;
/** Lines of one speaker this close together read as one message (one picture and name). */
const TUCK_MS = 7 * 60 * 1000;
export const STATE = { run: "진행 중", fix: "고치는 중", ask: "확인 필요", done: "끝", error: "오류" };

/** Lines of the file as events; lines that are not a JSON object are skipped. */
export function parseLines(lines) {
  const out = [];
  for (const l of lines || []) {
    try {
      const e = JSON.parse(l);
      if (e && typeof e === "object" && !Array.isArray(e)) out.push(e);
    } catch {
      // a line being written, or not ours
    }
  }
  return out;
}

const str = (v) => (typeof v === "string" ? v : "");

/**
 * Tasks, newest first: { id, repo, title, t, last, state, events }. An event with a task id is that task's, even when
 * its start is not in what was read. One without belongs to the latest task started in its repo before it (older
 * pipelines did not pass ids), else to that repo's "기타".
 */
export function group(events) {
  const tasks = new Map();
  const latest = new Map();
  /** step_id -> the task its first line went to: a step's later lines (gist, end) follow it even without an id. */
  const stepTask = new Map();
  for (const e of events) {
    const repo = str(e.repo);
    let id = str(e.task_id) || stepTask.get(str(e.step_id)) || "";
    if (e.kind === "start" && id) {
      const had = tasks.get(id);
      const title = str(e.say) || str(e.title);
      // Where its Claude Code runs (mine's pane and run, recorded by jev.py start): only then can the room type there.
      const where = { pane: str(e.pane), mineRun: str(e.mine_run) };
      if (!had) tasks.set(id, { id, repo, title, t: str(e.t), last: str(e.t), events: [], ...where });
      else {
        // Its steps came first (their start was read later): the start's title and repo win.
        had.title ||= title;
        had.repo ||= repo;
        Object.assign(had, where);
      }
      latest.set(repo, id);
    }
    if (!id) id = latest.get(repo) || `other:${repo}`;
    let task = tasks.get(id);
    if (!task) {
      task = { id, repo, title: "", t: str(e.t), last: str(e.t), events: [] };
      tasks.set(id, task);
    }
    if (str(e.step_id) && !stepTask.has(e.step_id)) stepTask.set(e.step_id, id);
    task.events.push(e);
    // A summary arriving after the task ended must not bring it back to the top.
    if (e.kind !== "gist") task.last = str(e.t) || task.last;
  }
  return [...tasks.values()].map((t) => ({ ...t, state: stateOf(t.events) })).sort((a, b) => b.last.localeCompare(a.last));
}

/** Where a task stands: the last decision, or an error, or still going. Talk (say, gist) does not move it. */
export function stateOf(events) {
  let last;
  for (const e of events) if (LIFECYCLE.has(e.kind)) last = e;
  if (!last) return "run";
  if (last.kind === "next") return ["fix", "ask", "done"].includes(last.summary?.decision) ? last.summary.decision : "run";
  if (last.phase === "begin") return "run";
  return last.status === "error" ? "error" : "run";
}

/** The folder's last part, or "기타". */
export const repoName = (repo) => (str(repo).split("/").filter(Boolean).pop() || "기타");

export function fmtTokens(n) {
  if (typeof n !== "number" || !(n > 0)) return "";
  return n >= 10000 ? `${(n / 10000).toFixed(1).replace(/\.0$/, "")}만 토큰` : `${n} 토큰`;
}

export function fmtSec(s) {
  if (typeof s !== "number" || !(s >= 0)) return "";
  return s >= 60 ? `${Math.floor(s / 60)}분 ${Math.round(s % 60)}초` : `${Math.round(s)}초`;
}

/** The log's local "YYYY-MM-DD HH:MM:SS" as ms, or NaN. */
export function parseT(t) {
  const m = /^(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}):(\d{2})/.exec(str(t));
  if (!m) return NaN;
  const d = new Date(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6]);
  // A day that does not exist (04-31) would roll over to the next month: not a time.
  return d.getMonth() === +m[2] - 1 && d.getDate() === +m[3] && d.getHours() === +m[4] ? d.getTime() : NaN;
}

/** "17:26" today, "12/09 17:26" another day. */
export function fmtTime(t, today = new Date()) {
  const m = /^(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2})/.exec(str(t));
  if (!m) return "";
  const same = Number(m[1]) === today.getFullYear() && Number(m[2]) === today.getMonth() + 1 && Number(m[3]) === today.getDate();
  return same ? `${m[4]}:${m[5]}` : `${m[2]}/${m[3]} ${m[4]}:${m[5]}`;
}

/** ㅋㅋ·ㅎㅎ·ㅠ go (the user: "ㅋㅋ 같은 건 하지 말고"); a file name such as 버그ㅠ목록.py keeps its letters (same rule as
 * events.unlaugh in the pipeline scripts). */
const FILE_TOKEN = /[\p{L}\p{N}_.-]+\.[A-Za-z0-9]{1,5}(?![A-Za-z0-9])/gu;
export function unlaugh(s) {
  const keep = [];
  return s
    .replace(FILE_TOKEN, (f) => `\u0000${keep.push(f) - 1}\u0000`)
    .replace(/[ \t]*[ㅋㅎㅠㅜ]+/g, "")
    .replace(/\u0000(\d+)\u0000/g, (_, i) => keep[Number(i)]);
}
const textLines = (v) => str(v).split(/\r?\n/).map((l) => unlaugh(l).trim()).filter(Boolean).slice(0, 4);
/** The user's own words as written, all of them (no laugh filter; Rust caps a message at 8000 characters). */
const ownLines = (v) => str(v).split(/\r?\n/).map((l) => l.trimEnd());
/** A picture the panel kept (data\pipeline-images), by its file name; other paths are not shown. */
export const IMAGE_NAME = /^\d{10,16}-[0-9a-f]{8}\.(png|jpg|gif|webp)$/;
export const imageNames = (v) =>
  (Array.isArray(v) ? v : []).map((p) => str(p).split(/[\\/]/).pop()).filter((n) => IMAGE_NAME.test(n));
const who = (a) => (ACTOR[a] ? a : "claude");
const nameOf = (a) => ACTOR[who(a)].name;

/** Claude asking an agent for a step: from its begin line, or (older lines, skipped steps) its end line. */
function ask(e) {
  const kind = KIND[e.kind] || str(e.kind);
  const to = who(e.to || e.actor);
  return {
    type: "msg",
    who: "claude",
    name: "Claude",
    to,
    text: textLines(e.say).length && e.phase === "begin" ? textLines(e.say) : [`${kind} 부탁해`],
    files: str(e.brief) ? [{ label: "브리프", path: e.brief }] : [],
    meta: "",
    t: str(e.t),
  };
}

/** The agent's answer: its TLDR line, else the later summary (tagged), plus the answer file. It replies to the ask
 * (shown above it, a line of it). */
function answer(e, gist, asked) {
  const s = e.summary && typeof e.summary === "object" ? e.summary : {};
  const actor = who(e.actor);
  let text = textLines(e.say);
  let tag = "";
  if (e.status === "skipped") text = [`건너뜀${s.reason ? `: ${s.reason}` : ""}`];
  else if (e.status === "error") text = [`실패${s.error ? `: ${String(s.error).slice(0, 160)}` : ""}`];
  else if (!text.length && gist && textLines(gist.say).length) {
    text = textLines(gist.say);
    tag = BY[gist.by] || "요약";
  } else if (text.length && BY[e.by]) tag = BY[e.by]; // 보고서 말투라 서기가 다듬은 TLDR
  return {
    type: "msg",
    who: actor,
    name: nameOf(actor),
    reply: asked ? { who: asked.who, name: asked.name, text: asked.text.join(" ") } : undefined,
    text,
    tag,
    files: str(e.answer) ? [{ label: "답", path: e.answer }] : [],
    meta: [KIND[e.kind] || str(e.kind), fmtTokens(e.tokens), fmtSec(e.sec)].filter(Boolean).join(" · "),
    t: str(e.t),
  };
}

/** Jev talking: how deep this task goes (start), then what comes next, with the counts it went by. Its reasons and
 * Claude's totals go in the small line under it (sub). */
function jevSay(e) {
  const s = e.summary && typeof e.summary === "object" ? e.summary : {};
  const base = { type: "msg", who: "jev", name: "Jev", note: true, tag: "", files: [], t: str(e.t) };
  if (e.kind === "start") {
    const a = s.answers || {};
    const coder = a.coder === "sonnet" ? `코딩 Sonnet${a.coder_effort ? ` ${a.coder_effort}` : ""}` : a.code_depth && `코딩 ${a.coder === "opus" ? "Opus " : ""}${a.code_depth}`;
    const depth = [a.need_plan === false ? "계획 생략" : a.plan_depth && `계획 ${a.plan_depth}`, coder, a.review && `검수 ${a.review}`].filter(Boolean);
    return { ...base, text: [depth.length ? `이번 판은 ${depth.join(" · ")}` : "깊이부터 정하자"], meta: s.source === "rules" ? "규칙으로 정함" : "", sub: s.source === "rules" ? str(s.why) : "" };
  }
  const counts = [
    s.tests && s.tests !== "none" ? `테스트 ${s.tests === "pass" ? "통과" : "실패"}` : "",
    typeof s.confirmed === "number" ? `지적 ${s.confirmed}개${s.confirmed_high ? ` (high ${s.confirmed_high})` : ""}` : "",
    typeof s.round === "number" ? `고친 횟수 ${s.round}` : "",
  ].filter(Boolean);
  const line =
    s.decision === "fix" ? (s.round > 0 ? "또 고쳐 와, 이번엔 끝내자" : "한 번만 더 고쳐 와")
    : s.decision === "ask" ? "이건 물어보고 가자"
    : s.decision === "done" ? (s.tests === "pass" && s.confirmed === 0 ? "끝! 깔끔하네" : "끝! 수고했어")
    : `다음은 ${str(s.decision) || "?"}`;
  return { ...base, text: [line, counts.join(" · ")].filter(Boolean), meta: "", sub: [str(s.why), claudeUse(s.claude)].filter(Boolean).join(" · ") };
}

const NAME = { opus: "Opus", sonnet: "Sonnet", haiku: "Haiku" };

/** What Claude spent on the task (tokens.py via jev next): per model, calls and cache read (the cost driver: every
 * call re-reads the context), output. Models are not added up: their tokens cost differently. */
export function claudeUse(c) {
  const by = c && typeof c === "object" && c.by_model && typeof c.by_model === "object" ? c.by_model : null;
  if (!by) return "";
  const parts = Object.entries(by)
    .filter(([, d]) => d && d.calls > 0)
    .map(([k, d]) => `${NAME[k] || k} ${d.calls}번 · 캐시 ${fmtTokens(d.cr) || "0 토큰"} · 출력 ${fmtTokens(d.out) || "0 토큰"}`);
  return parts.length ? `Claude ${parts.join(" / ")}` : "";
}

/**
 * A task as a group chat, in log order: { type: "msg", who, name, to?, reply?: {who, name, text}, text: [..], tag?,
 * files: [{label, path}], meta, sub?, t }. Everyone talks on the left, Jev included.
 */
export function messages(task) {
  const steps = new Map();
  for (const e of task.events) {
    if (!str(e.step_id)) continue;
    const s = steps.get(e.step_id) || {};
    if (e.kind === "gist") s.gist = e;
    else if (e.phase === "begin") s.begin = e;
    else if (STEP.has(e.kind)) s.end = e;
    steps.set(e.step_id, s);
  }
  const out = [];
  for (const e of task.events) {
    if (e.kind === "gist") continue;
    if (e.kind === "start") {
      if (textLines(e.say).length) out.push({ type: "msg", who: "claude", name: "Claude", text: textLines(e.say), files: [], meta: "", t: str(e.t) });
      out.push(jevSay(e));
    } else if (e.kind === "next") out.push(jevSay(e));
    else if (e.kind === "say" && e.actor === "user") {
      const text = ownLines(e.say);
      while (text.length && !text[text.length - 1]) text.pop();
      const images = imageNames(e.images);
      if (text.length || images.length) out.push({ type: "msg", who: "user", name: "나", self: true, text, images, files: [], meta: "", t: str(e.t) });
    } else if (e.kind === "say") {
      const a = who(e.actor);
      const text = textLines(e.say);
      if (text.length) out.push({ type: "msg", who: a, name: nameOf(a), to: e.to ? who(e.to) : undefined, text, tag: BY[e.by] || "", files: [], meta: "", t: str(e.t) });
    } else if (e.phase === "begin") out.push(ask(e));
    else {
      const s = str(e.step_id) ? steps.get(e.step_id) : undefined;
      const asked = ask(s?.begin || e);
      if (!s?.begin) out.push(asked);
      out.push(answer(e, s?.gist, asked));
    }
  }
  return out;
}

/**
 * Who is working right now: steps begun without an end, newest last: [{ who, name, since (ms) }]. A begin goes stale
 * after STALE_MS, or once Jev speaks after it (the pipeline moved on without its end line).
 */
export function typing(task, now = Date.now()) {
  const open = new Map();
  for (const e of task.events) {
    if (e.kind === "start" || e.kind === "next") open.clear();
    else if (e.phase === "begin" && str(e.step_id)) open.set(e.step_id, e);
    else if (str(e.step_id) && STEP.has(e.kind)) open.delete(e.step_id);
  }
  return [...open.values()]
    .map((e) => ({ who: who(e.actor), name: nameOf(e.actor), since: parseT(e.t) }))
    .filter((x) => Number.isFinite(x.since) && now - x.since < STALE_MS);
}

/** The list row: whose picture (who is typing, else who spoke last) and its last line. */
export function lastLine(task, now = Date.now()) {
  const busy = typing(task, now);
  if (busy.length) return { who: busy[busy.length - 1].who, text: `${busy.map((b) => b.name).join(", ")} 입력 중…` };
  const all = messages(task);
  for (let i = all.length - 1; i >= 0; i--) {
    const m = all[i];
    if (m.text.some(Boolean)) return { who: m.who, text: `${m.name}: ${m.text.filter(Boolean).join(" ")}` };
    if (m.images?.length) return { who: m.who, text: `${m.name}: 사진` };
    if (m.files.length && m.who !== "claude") return { who: m.who, text: `${m.name}: ${m.files[0].label}` };
  }
  return { who: "jev", text: "" };
}

export const preview = (task, now = Date.now()) => lastLine(task, now).text;

/** A line tucks under the one above it (no picture or name again): same speaker, within TUCK_MS, not a reply. */
export function tucks(prev, m) {
  if (!prev || prev.who !== m.who || m.reply) return false;
  const a = parseT(prev.t);
  const b = parseT(m.t);
  return Number.isFinite(a) && Number.isFinite(b) && b >= a && b - a < TUCK_MS;
}

/** "YYYY-MM-DD" of a real calendar day, else "" (no day divider for it). */
export function dayKey(t) {
  const m = /^(\d{4})-(\d{2})-(\d{2})(?!\d)/.exec(str(t));
  if (!m) return "";
  const d = new Date(+m[1], +m[2] - 1, +m[3]);
  return d.getFullYear() === +m[1] && d.getMonth() === +m[2] - 1 && d.getDate() === +m[3] ? m[0] : "";
}

/** "12월 11일" for a day divider; "" when the day is not a real one. */
export function fmtDay(t) {
  const k = dayKey(t);
  return k ? `${Number(k.slice(5, 7))}월 ${Number(k.slice(8, 10))}일` : "";
}

/** "3분" / "1시간 5분" since `since` (ms). */
export function fmtWait(since, now = Date.now()) {
  const m = Math.max(0, Math.floor((now - since) / 60000));
  return m >= 60 ? `${Math.floor(m / 60)}시간 ${m % 60}분` : `${m}분`;
}

/** A time line between messages: the first one, a new day, or a gap this long. */
const STAMP_MS = 10 * 60 * 1000;

const ymd = (d) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;

/**
 * The room laid out as Instagram DMs: each message gets `stamp` (a centred time line above it, or "") and `pos`, its
 * place in a run of bubbles from one speaker — "single", "first", "mid", "last" (the picture goes by the last). A time
 * line, a note (Jev), a reply or another speaker starts a new run.
 */
export function annotate(msgs, today = new Date()) {
  const out = msgs.map((m) => ({ ...m, stamp: "", pos: "single" }));
  let prevT = NaN;
  let prevDay = "";
  for (const m of out) {
    const t = parseT(m.t);
    const day = dayKey(m.t);
    if (Number.isFinite(t) && (!Number.isFinite(prevT) || (day && day !== prevDay) || t - prevT >= STAMP_MS)) {
      const hm = str(m.t).slice(11, 16);
      m.stamp = day === ymd(today) ? hm : `${fmtDay(m.t)} ${hm}`;
    }
    if (Number.isFinite(t)) prevT = t;
    if (day) prevDay = day;
  }
  const joins = (a, b) => !!a && !!b && !a.note && !b.note && a.who === b.who && !b.stamp && !b.reply;
  for (let i = 0; i < out.length; i++) {
    const before = joins(out[i - 1], out[i]);
    const after = joins(out[i], out[i + 1]);
    out[i].pos = before ? (after ? "mid" : "last") : after ? "first" : "single";
  }
  return out;
}
