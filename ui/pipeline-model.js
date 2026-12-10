// The pipeline panel's data: the dev pipeline's events (lines of events.jsonl, written by jev.py, astra.py and
// agy-review.ps1) grouped into tasks, and what each step says. Pure (node tests); ui/pipeline.js draws it.

/** Who speaks: the name shown and whose picture (ui/icons.js `logo`). */
export const ACTOR = {
  jev: { name: "Jev", logo: "opencode" },
  neon: { name: "Neon", logo: "agy" },
  carbon: { name: "Carbon", logo: "agy" },
  astra: { name: "Astra", logo: "codex" },
  sol: { name: "Sol", logo: "codex" },
  claude: { name: "Claude", logo: "claude" },
};
const KIND = { start: "시작", plan: "계획", review: "검수", recheck: "재확인", next: "다음 단계" };
const DECISION = { fix: "고치기", ask: "사용자에게 묻기", done: "끝" };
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
  for (const e of events) {
    const repo = str(e.repo);
    let id = str(e.task_id);
    if (e.kind === "start" && id) {
      const had = tasks.get(id);
      if (!had) tasks.set(id, { id, repo, title: str(e.title), t: str(e.t), last: str(e.t), events: [] });
      else {
        // Its steps came first (their start was read later): the start's title and repo win.
        had.title ||= str(e.title);
        had.repo ||= repo;
      }
      latest.set(repo, id);
    }
    if (!id) id = latest.get(repo) || `other:${repo}`;
    let task = tasks.get(id);
    if (!task) {
      task = { id, repo, title: "", t: str(e.t), last: str(e.t), events: [] };
      tasks.set(id, task);
    }
    task.events.push(e);
    task.last = str(e.t) || task.last;
  }
  return [...tasks.values()].map((t) => ({ ...t, state: stateOf(t.events) })).sort((a, b) => b.last.localeCompare(a.last));
}

/** Where a task stands: the last decision, or an error, or still going. */
export function stateOf(events) {
  const last = events[events.length - 1];
  if (!last) return "run";
  if (last.kind === "next") return ["fix", "ask", "done"].includes(last.summary?.decision) ? last.summary.decision : "run";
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

/** "17:26" today, "12/09 17:26" another day. */
export function fmtTime(t, today = new Date()) {
  const m = /^(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2})/.exec(str(t));
  if (!m) return "";
  const same = Number(m[1]) === today.getFullYear() && Number(m[2]) === today.getMonth() + 1 && Number(m[3]) === today.getDate();
  return same ? `${m[4]}:${m[5]}` : `${m[2]}/${m[3]} ${m[4]}:${m[5]}`;
}

/**
 * What one event says, as bubbles: [{ who: actor key, side: "left"|"right", head, lines: [..], file?: { label,
 * path } }]. A plan or review step is two bubbles: Claude's brief going out, then the agent's answer.
 */
export function bubbles(e) {
  const s = e.summary && typeof e.summary === "object" ? e.summary : {};
  const actor = ACTOR[e.actor] ? e.actor : "claude";
  const name = ACTOR[actor].name;
  if (e.kind === "start") {
    const a = s.answers || {};
    const depth = [a.need_plan === false ? "계획 생략" : a.plan_depth && `계획 ${a.plan_depth}`, a.code_depth && `코딩 ${a.code_depth}`, a.review && `검수 ${a.review}`]
      .filter(Boolean)
      .join(" · ");
    return [{ who: "jev", side: "left", head: `${name} · 깊이 정하기`, lines: [depth, s.source === "rules" ? "규칙으로 정함" : ""].filter(Boolean) }];
  }
  if (e.kind === "next") {
    const counts = [
      s.tests && s.tests !== "none" ? `테스트 ${s.tests === "pass" ? "통과" : "실패"}` : "",
      typeof s.confirmed === "number" ? `확인된 지적 ${s.confirmed}${s.confirmed_high ? ` (high ${s.confirmed_high})` : ""}` : "",
      typeof s.round === "number" ? `고친 횟수 ${s.round}` : "",
    ].filter(Boolean);
    return [{ who: "jev", side: "left", head: `${name} · 다음: ${DECISION[s.decision] || s.decision || "?"}`, lines: [counts.join(" · "), str(s.why)].filter(Boolean) }];
  }
  const kind = KIND[e.kind] || str(e.kind);
  const out = [];
  if (str(e.brief)) out.push({ who: "claude", side: "right", head: `Claude → ${name} · ${kind} 부탁`, lines: [], file: { label: "브리프", path: e.brief } });
  const meta = [fmtTokens(e.tokens), fmtSec(e.sec)].filter(Boolean).join(" · ");
  const lines =
    e.status === "skipped"
      ? [`건너뜀${s.reason ? `: ${s.reason}` : ""}`]
      : e.status === "error"
        ? [`실패${s.error ? `: ${String(s.error).slice(0, 160)}` : ""}`]
        : [];
  out.push({
    who: actor,
    side: "left",
    head: `${name} · ${kind}${meta ? ` · ${meta}` : ""}`,
    lines,
    ...(str(e.answer) ? { file: { label: "답", path: e.answer } } : {}),
  });
  return out;
}
