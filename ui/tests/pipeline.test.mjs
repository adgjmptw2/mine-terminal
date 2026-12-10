import test from "node:test";
import assert from "node:assert/strict";
import { parseLines, group, bubbles, fmtTokens, fmtSec, fmtTime, repoName, stateOf } from "../pipeline-model.js";

const L = (o) => JSON.stringify(o);
const lines = [
  L({ t: "2026-12-10 16:03:08", task_id: "a", repo: "d:/nook", actor: "jev", kind: "start", title: "배경 그림", summary: { source: "jev", answers: { need_plan: true, plan_depth: "high", code_depth: "high", review: "astra" } } }),
  L({ t: "2026-12-10 16:05:00", task_id: "b", repo: "d:/bid-helper", actor: "jev", kind: "start", title: "국방 공고" }),
  "{not json",
  L({ t: "2026-12-10 16:07:46", task_id: "a", repo: "d:/nook", actor: "neon", kind: "plan", brief: "D:\\nook\\plan\\brief.md", answer: "D:\\out\\n.md", status: "ok", tokens: 198145, sec: 146 }),
  // An older script without ids: the latest task started in its repo.
  L({ t: "2026-12-10 16:31:03", repo: "d:/nook", actor: "carbon", kind: "review", brief: "D:\\nook\\plan\\r.md", status: "ok", tokens: 416737, sec: 846 }),
  L({ t: "2026-12-10 16:40:00", task_id: "a", repo: "d:/nook", actor: "astra", kind: "recheck", status: "skipped", summary: { reason: "GPT 사용량 높음" } }),
  L({ t: "2026-12-10 17:04:28", task_id: "a", repo: "d:/nook", actor: "jev", kind: "next", summary: { decision: "fix", why: "확인된 high", round: 0, tests: "pass", confirmed: 9, confirmed_high: 2 } }),
  L({ t: "2026-12-10 17:10:00", repo: "d:/elsewhere", actor: "neon", kind: "review", status: "error", summary: { error: "quota" } }),
];

test("events become tasks, newest first, each with its steps", () => {
  const ev = parseLines(lines);
  assert.equal(ev.length, 7, "the broken line is skipped");
  const tasks = group(ev);
  assert.deepEqual(tasks.map((t) => [t.id, t.state]), [["other:d:/elsewhere", "error"], ["a", "fix"], ["b", "run"]]);
  const a = tasks.find((t) => t.id === "a");
  assert.equal(a.title, "배경 그림");
  assert.deepEqual(a.events.map((e) => e.actor), ["jev", "neon", "carbon", "astra", "jev"], "the id-less Carbon line joins the nook task");
  assert.equal(repoName(a.repo), "nook");
  assert.equal(repoName(""), "기타");
});

test("a step whose start was not read stays its own task", () => {
  const tasks = group(
    parseLines([
      L({ t: "2026-12-10 18:00:00", task_id: "b", repo: "d:/nook", actor: "jev", kind: "start", title: "B" }),
      L({ t: "2026-12-10 18:01:00", task_id: "a", repo: "d:/nook", actor: "jev", kind: "next", summary: { decision: "done" } }),
    ]),
  );
  assert.deepEqual(tasks.map((t) => [t.id, t.state, t.events.length]), [["a", "done", 1], ["b", "run", 1]]);
  // A step before its start, without a repo: the start fills title and repo.
  const [c] = group(
    parseLines([
      L({ t: "2026-12-10 18:02:00", task_id: "c", actor: "jev", kind: "next", summary: { decision: "fix" } }),
      L({ t: "2026-12-10 18:03:00", task_id: "c", repo: "d:/nook", actor: "jev", kind: "start", title: "Build" }),
    ]),
  );
  assert.deepEqual([c.title, repoName(c.repo)], ["Build", "nook"]);
});

test("each step reads as short bubbles", () => {
  const [start, plan, review, recheck, next] = group(parseLines(lines)).find((t) => t.id === "a").events.map(bubbles);
  assert.deepEqual(start[0].lines, ["계획 high · 코딩 high · 검수 astra"]);
  assert.equal(plan.length, 2);
  assert.deepEqual([plan[0].who, plan[0].side, plan[0].file.label], ["claude", "right", "브리프"]);
  assert.equal(plan[1].head, "Neon · 계획 · 19.8만 토큰 · 2분 26초");
  assert.equal(plan[1].file.path, "D:\\out\\n.md");
  assert.equal(review[1].who, "carbon");
  assert.deepEqual(recheck[recheck.length - 1].lines, ["건너뜀: GPT 사용량 높음"]);
  assert.equal(next[0].head, "Jev · 다음: 고치기");
  assert.deepEqual(next[0].lines, ["테스트 통과 · 확인된 지적 9 (high 2) · 고친 횟수 0", "확인된 high"]);
});

test("formats", () => {
  assert.equal(fmtTokens(9999), "9999 토큰");
  assert.equal(fmtTokens(20000), "2만 토큰");
  assert.equal(fmtTokens(undefined), "");
  assert.equal(fmtSec(59), "59초");
  assert.equal(fmtSec(846), "14분 6초");
  const today = new Date(2026, 11, 10);
  assert.equal(fmtTime("2026-12-10 17:04:28", today), "17:04");
  assert.equal(fmtTime("2026-12-09 23:59:00", today), "12/09 23:59");
  assert.equal(stateOf([]), "run");
});
