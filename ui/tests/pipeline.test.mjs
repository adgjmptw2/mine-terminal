import test from "node:test";
import assert from "node:assert/strict";
import { parseLines, group, messages, typing, preview, lastLine, tucks, dayKey, fmtDay, unlaugh, fmtWait, parseT, STALE_MS, claudeUse, fmtTokens, fmtSec, fmtTime, repoName, stateOf } from "../pipeline-model.js";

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

test("older lines (no step id) read as Claude's ask then the answer", () => {
  const m = messages(group(parseLines(lines)).find((t) => t.id === "a"));
  const brief = (x) => `${x.who}>${x.text.join("/")}`;
  assert.deepEqual(m.map(brief), [
    "jev>이번 판은 계획 high · 코딩 high · 검수 astra",
    "claude>계획 부탁해",
    "neon>",
    "claude>검수 부탁해",
    "carbon>",
    "claude>재확인 부탁해",
    "astra>건너뜀: GPT 사용량 높음",
    "jev>한 번만 더 고쳐 와/테스트 통과 · 지적 9개 (high 2) · 고친 횟수 0",
  ]);
  assert.ok(m.every((x) => x.type === "msg" && !("side" in x)), "everyone talks on the left, Jev too");
  assert.deepEqual([m[1].to, m[1].files[0].label], ["neon", "브리프"]);
  assert.deepEqual(m[2].reply, { who: "claude", name: "Claude", text: "계획 부탁해" }, "an answer replies to the ask");
  assert.equal(m[2].meta, "계획 · 19.8만 토큰 · 2분 26초");
  assert.equal(m[2].files[0].path, "D:\\out\\n.md");
  assert.equal(m[7].sub, "확인된 high");
});

// A run with the 12/11 lines: begin/end pairs, a TLDR, a late summary, Claude talking.
const chat = [
  L({ t: "2026-12-11 10:00:00", task_id: "g", repo: "d:/nook", actor: "jev", kind: "start", title: "Room", say: "단톡방 만들기", summary: { source: "rules", answers: { need_plan: true, plan_depth: "high", code_depth: "high", review: "astra+neon" } } }),
  L({ t: "2026-12-11 10:00:05", task_id: "g", repo: "d:/nook", actor: "neon", kind: "plan", phase: "begin", step_id: "s1", brief: "D:\\b.md", say: "이 계획 봐줘", to: "neon" }),
  L({ t: "2026-12-11 10:00:06", task_id: "g", repo: "d:/nook", actor: "carbon", kind: "plan", phase: "begin", step_id: "s2", brief: "D:\\b.md", to: "carbon" }),
  L({ t: "2026-12-11 10:07:00", task_id: "g", repo: "d:/nook", actor: "neon", kind: "plan", step_id: "s1", brief: "D:\\b.md", answer: "D:\\n.md", status: "ok", say: "3단계, 완료 기준 4개요", tokens: 350000, sec: 415 }),
  L({ t: "2026-12-11 10:20:00", task_id: "g", repo: "d:/nook", actor: "claude", kind: "say", say: "pipeline.js 고치는 중, 테스트 84개 통과", by: "deepseek" }),
  L({ t: "2026-12-11 10:21:00", task_id: "g", repo: "d:/nook", actor: "claude", kind: "say", say: "커밋 abc1234", by: "auto" }),
  L({ t: "2026-12-11 10:22:00", task_id: "g", repo: "d:/nook", actor: "astra", kind: "review", phase: "begin", step_id: "s3", brief: "D:\\r.md", to: "astra" }),
  L({ t: "2026-12-11 10:30:00", task_id: "g", repo: "d:/nook", actor: "astra", kind: "review", step_id: "s3", brief: "D:\\r.md", answer: "D:\\a.md", status: "ok", sec: 480 }),
  L({ t: "2026-12-11 10:31:00", task_id: "g", repo: "d:/nook", actor: "jev", kind: "next", summary: { decision: "done", why: "테스트 통과, 남은 지적 없음", round: 0, tests: "pass", confirmed: 0 } }),
  // The summary of Astra's answer lands after Jev ended the task.
  L({ t: "2026-12-11 10:31:30", task_id: "g", repo: "d:/nook", actor: "astra", kind: "gist", step_id: "s3", say: "지적 0개예요", by: "deepseek" }),
];

test("a room: one ask per step, answers with their TLDR or late summary, Claude's lines, Jev's notes", () => {
  const [g] = group(parseLines(chat));
  assert.equal(g.title, "단톡방 만들기", "Claude's opening line names the room");
  assert.equal(g.state, "done", "a summary after the end does not reopen the task");
  assert.equal(g.last, "2026-12-11 10:31:00", "nor move it up the list");
  const m = messages(g);
  const brief = (x) => `${x.who}${x.to ? "@" + x.to : ""}:${x.text.join("/")}${x.tag ? `[${x.tag}]` : ""}`;
  assert.deepEqual(m.map(brief), [
    "claude:단톡방 만들기",
    "jev:이번 판은 계획 high · 코딩 high · 검수 astra+neon",
    "claude@neon:이 계획 봐줘",
    "claude@carbon:계획 부탁해",
    "neon:3단계, 완료 기준 4개요",
    "claude:pipeline.js 고치는 중, 테스트 84개 통과[요약]",
    "claude:커밋 abc1234[자동]",
    "claude@astra:검수 부탁해",
    "astra:지적 0개예요[요약]",
    "jev:끝! 깔끔하네/테스트 통과 · 지적 0개 · 고친 횟수 0",
  ]);
  assert.equal(m[1].meta, "규칙으로 정함");
  assert.equal(m[4].reply.text, "이 계획 봐줘", "Neon's answer replies to the ask it got");
  assert.equal(m[4].meta, "계획 · 35만 토큰 · 6분 55초");
  assert.deepEqual(m[4].files, [{ label: "답", path: "D:\\n.md" }]);
});

test("a TLDR that DeepSeek reworded carries the summary tag; a failure does not", () => {
  const [t] = group(parseLines([
    L({ t: "2026-12-11 13:00:00", task_id: "h", actor: "astra", kind: "review", phase: "begin", step_id: "x", to: "astra" }),
    L({ t: "2026-12-11 13:05:00", task_id: "h", actor: "astra", kind: "review", step_id: "x", status: "ok", say: "버그 8개 나왔어요\n파이프 모드에서 0으로 끝나요", by: "deepseek" }),
    L({ t: "2026-12-11 13:06:00", task_id: "h", actor: "astra", kind: "recheck", step_id: "y", status: "error", say: "x", by: "deepseek" }),
  ]));
  const m = messages(t).filter((x) => x.who === "astra");
  assert.deepEqual(m.map((x) => [x.text.join("/"), x.tag]), [["버그 8개 나왔어요/파이프 모드에서 0으로 끝나요", "요약"], ["실패", ""]]);
});

test("typing: begun steps without an end, until stale or Jev moves on", () => {
  const ev = parseLines(chat.slice(0, 4));
  const [g] = group(ev);
  const at = parseT("2026-12-11 10:08:00");
  assert.deepEqual(typing(g, at).map((x) => x.name), ["Carbon"], "Neon answered, Carbon still working");
  assert.equal(preview(g, at), "Carbon 입력 중…");
  assert.equal(stateOf(g.events), "run");
  assert.deepEqual(typing(g, parseT("2026-12-11 10:00:06") + STALE_MS + 1000), [], "a begin with no end goes stale");
  const [moved] = group(parseLines([...chat.slice(0, 4), chat[8]]));
  assert.deepEqual(typing(moved, at), [], "Jev spoke after it: no longer typing");
  assert.equal(preview(group(parseLines(chat))[0], at), "Jev: 끝! 깔끔하네 테스트 통과 · 지적 0개 · 고친 횟수 0");
  assert.deepEqual(lastLine(g, at), { who: "carbon", text: "Carbon 입력 중…" }, "the list row shows who is typing");
  assert.equal(lastLine(group(parseLines(chat))[0], at).who, "jev");
  assert.equal(fmtWait(at - 3 * 60000 - 5000, at), "3분");
  assert.equal(fmtWait(at - 65 * 60000, at), "1시간 5분");
});

test("a step's lines stay in one room even without task ids", () => {
  const tasks = group(
    parseLines([
      L({ t: "2026-12-11 11:00:00", task_id: "A", repo: "d:/r", actor: "jev", kind: "start", title: "A" }),
      L({ t: "2026-12-11 11:00:01", repo: "d:/r", actor: "astra", kind: "review", phase: "begin", step_id: "S" }),
      L({ t: "2026-12-11 11:01:00", task_id: "B", repo: "d:/r", actor: "jev", kind: "start", title: "B" }),
      L({ t: "2026-12-11 11:05:00", repo: "d:/r", actor: "astra", kind: "review", step_id: "S", status: "ok", say: "지적 0개요" }),
      L({ t: "2026-12-11 11:05:20", repo: "d:/r", actor: "astra", kind: "gist", step_id: "S", say: "요약" }),
    ]),
  );
  const a = tasks.find((t) => t.id === "A");
  const b = tasks.find((t) => t.id === "B");
  assert.equal(a.events.length, 4, "begin, end and gist joined A");
  assert.equal(b.events.length, 1);
  assert.deepEqual(typing(a, parseT("2026-12-11 11:06:00")), []);
  assert.equal(messages(a).filter((m) => m.type === "msg" && m.who === "claude").length, 1, "one ask");
});

test("a scout's lookup: DeepSeek answers, types while it reads, and does not move the task", () => {
  const ev = [
    L({ t: "2026-12-11 12:00:00", task_id: "s", repo: "d:/nook", actor: "jev", kind: "start", title: "S", summary: { answers: { need_plan: false, code_depth: "high", coder: "sonnet", coder_effort: "medium", review: "carbon" } } }),
    L({ t: "2026-12-11 12:00:10", task_id: "s", repo: "d:/nook", actor: "deepseek", kind: "scout", phase: "begin", step_id: "k", brief: "D:\\q.md", say: "LIFECYCLE 어디 쓰는지 봐줘", to: "deepseek" }),
  ];
  const [s1] = group(parseLines(ev));
  assert.deepEqual(typing(s1, parseT("2026-12-11 12:00:30")).map((x) => x.name), ["DeepSeek"]);
  const [s2] = group(parseLines([...ev, L({ t: "2026-12-11 12:00:50", task_id: "s", repo: "d:/nook", actor: "deepseek", kind: "scout", step_id: "k", answer: "D:\\a.md", status: "ok", say: "4곳 찾았어요", tokens: 162455, sec: 39 })]));
  assert.deepEqual(typing(s2, parseT("2026-12-11 12:01:00")), []);
  assert.equal(s2.state, "run", "a lookup is not a step of the pipeline");
  const m = messages(s2);
  assert.deepEqual(m[0].text, ["이번 판은 계획 생략 · 코딩 Sonnet medium · 검수 carbon"]);
  assert.deepEqual([m[1].to, m[1].text[0], m[2].name, m[2].text[0], m[2].meta], ["deepseek", "LIFECYCLE 어디 쓰는지 봐줘", "DeepSeek", "4곳 찾았어요", "정찰 · 16.2만 토큰 · 39초"]);
});

test("Claude's totals per model under Jev's last note", () => {
  const c = { by_model: { opus: { calls: 137, cr: 31971291, out: 179341 }, sonnet: { calls: 8, cr: 400000, out: 12000 } } };
  assert.equal(claudeUse(c), "Claude Opus 137번 · 캐시 3197.1만 토큰 · 출력 17.9만 토큰 / Sonnet 8번 · 캐시 40만 토큰 · 출력 1.2만 토큰");
  assert.equal(claudeUse({ by_model: {} }), "");
  assert.equal(claudeUse(undefined), "");
  const [t] = group(parseLines([L({ t: "2026-12-11 13:00:00", task_id: "x", actor: "jev", kind: "next", summary: { decision: "done", why: "남은 지적 없음", claude: c } })]));
  assert.ok(messages(t)[0].sub.startsWith("남은 지적 없음 · Claude Opus 137번"));
});

test("a speaker's lines tuck under while close together; replies and gaps start over", () => {
  const at = (t, who = "claude", extra = {}) => ({ type: "msg", who, t: `2026-12-11 ${t}`, text: ["x"], ...extra });
  assert.equal(tucks(null, at("10:00:00")), false);
  assert.equal(tucks(at("10:00:00"), at("10:06:59")), true);
  assert.equal(tucks(at("10:00:00"), at("10:07:00")), false, "7 minutes apart: a new message");
  assert.equal(tucks(at("10:00:00"), at("10:01:00", "astra")), false, "someone else");
  assert.equal(tucks(at("10:00:00", "astra"), at("10:01:00", "astra", { reply: { name: "Claude", text: "검수 부탁해" } })), false, "a reply shows its own head");
  const jevs = messages(group(parseLines([
    L({ t: "2026-12-11 10:00:00", task_id: "j", actor: "jev", kind: "start", title: "J" }),
    L({ t: "2026-12-11 10:02:00", task_id: "j", actor: "jev", kind: "next", summary: { decision: "fix", round: 1 } }),
  ]))[0]);
  assert.deepEqual(jevs.map((x) => x.text[0]), ["깊이부터 정하자", "또 고쳐 와, 이번엔 끝내자"]);
  assert.equal(tucks(jevs[0], jevs[1]), true);
  assert.equal(fmtDay("2026-12-01 09:00:00"), "12월 1일");
  assert.equal(fmtDay(""), "");
  // Astra 12/11: out of order or a missing time does not tuck; an impossible day has no divider
  assert.equal(tucks(at("12:00:00"), at("10:00:00")), false, "logged out of order");
  assert.equal(tucks(at("10:00:00"), { ...at("10:00:00"), t: "unknown" }), false, "missing time");
  assert.equal(fmtDay("2026-13-40 10:00:00"), "");
  assert.equal(dayKey("unknown"), "");
  assert.equal(dayKey("2026-02-28 10:00:00"), "2026-02-28");
  // recheck: an impossible date does not tuck; a three-digit day has no divider
  assert.equal(tucks(at("10:00:00"), { ...at("10:01:00"), t: "2026-04-31 10:01:00" }), false);
  assert.ok(Number.isNaN(parseT("2026-04-31 10:01:00")));
  assert.equal(dayKey("2026-12-110 10:00:00"), "");
  assert.equal(unlaugh("버그ㅠ목록.py 봐줘"), "버그ㅠ목록.py 봐줘");
  assert.equal(unlaugh("OKㅋㅋ 나옴 ㅎㅎ"), "OK 나옴");
});

test("review findings: answer files in the list, Jev's fallback reason, laughing letters", () => {
  const [t] = group(parseLines([
    L({ t: "2026-12-11 10:00:00", task_id: "r", actor: "jev", kind: "start", title: "R", summary: { source: "rules", answers: { review: "astra" }, why: "HTTP 503" } }),
    L({ t: "2026-12-11 10:01:00", task_id: "r", actor: "neon", kind: "review", phase: "begin", step_id: "z", say: "검수 부탁ㅋㅋ", to: "neon" }),
    L({ t: "2026-12-11 10:05:00", task_id: "r", actor: "neon", kind: "review", step_id: "z", status: "ok", answer: "D:\\a.md" }),
  ]));
  const m = messages(t);
  assert.equal(m[0].sub, "HTTP 503", "why Jev fell back to rules");
  assert.deepEqual(m[1].text, ["검수 부탁"], "no laughing letters, even from an ask typed by hand");
  assert.equal(m[2].reply.text, "검수 부탁");
  assert.deepEqual(lastLine(t, parseT("2026-12-11 10:06:00")), { who: "neon", text: "Neon: 답" }, "an answer with only its file still leads the list");
  const [f] = group(parseLines([L({ t: "2026-12-11 10:00:00", task_id: "f", actor: "claude", kind: "say", say: "한글_ㅠ.py 고침 ㅎㅎ" })]));
  assert.deepEqual(messages(f)[0].text, ["한글_ㅠ.py 고침"]);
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

test("the user's own messages: on the right, as written, with their pictures; the room knows its tab", async () => {
  const { group: g, messages: msgs, lastLine: last, imageNames } = await import("../pipeline-model.js");
  const ev = [
    { t: "2026-12-13 10:00:00", task_id: "u", repo: "d:/nook", actor: "jev", kind: "start", say: "시작", pane: "7", mine_run: "123-456" },
    { t: "2026-12-13 10:01:00", task_id: "u", actor: "user", kind: "say", say: "ㅋㅋ 이거 봐줘\n둘째 줄\n", images: ["D:\\nook\\data\\pipeline-images\\1765000000000-00ab12cd.png", "C:\\Windows\\evil.png"] },
    { t: "2026-12-13 10:02:00", task_id: "u", actor: "user", kind: "say", say: "", images: ["D:\\x\\1765000000001-00ab12ce.jpg"] },
  ];
  const [task] = g(ev);
  assert.equal(task.pane, "7");
  assert.equal(task.mineRun, "123-456");
  const m = msgs(task).filter((x) => x.who === "user");
  assert.equal(m.length, 2);
  assert.deepEqual(m[0].text, ["ㅋㅋ 이거 봐줘", "둘째 줄"], "the user's words stay as written");
  assert.deepEqual(m[0].images, ["1765000000000-00ab12cd.png"], "only pictures the panel kept");
  assert.ok(m[0].self && m[0].name === "나");
  assert.equal(last(task).text, "나: 사진", "a picture alone");
  assert.deepEqual(imageNames(["a/../1765000000000-00ab12cd.png.exe", 5, null]), []);
});

test("a room as Instagram DMs: runs, time lines, notes and replies break them", async () => {
  const { annotate } = await import("../pipeline-model.js");
  const at = (hm, who, extra = {}) => ({ who, t: `2026-12-13 ${hm}:00`, text: ["x"], ...extra });
  const out = annotate(
    [at("10:00", "claude"), at("10:01", "claude"), at("10:02", "claude"), at("10:03", "jev", { note: true }), at("10:04", "neon", { reply: { name: "Claude", text: "q" } }), at("10:05", "neon"), at("10:30", "neon"), at("10:31", "user")],
    new Date(2026, 11, 13),
  );
  assert.deepEqual(out.map((m) => m.pos), ["first", "mid", "last", "single", "first", "last", "single", "single"]);
  assert.deepEqual(out.map((m) => m.stamp), ["10:00", "", "", "", "", "", "10:30", ""], "a time line first and after a 10-minute gap");
  const other = annotate([at("10:00", "claude")], new Date(2026, 11, 14));
  assert.equal(other[0].stamp, "12월 13일 10:00", "another day shows the day");
});
