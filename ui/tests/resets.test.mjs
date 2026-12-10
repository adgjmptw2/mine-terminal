import test from "node:test";
import assert from "node:assert/strict";
import { mergeUsage, putReads, creditText, outcomeText } from "../resets.js";

const NOW = Date.parse("2026-12-09T08:00:00Z");
const S = (iso) => Date.parse(iso) / 1000;

test("a newer Codex read replaces Headroom's window; an older one does not", () => {
  const headroom = [
    { vendor: "claude", name: "default", windows: { five_hour: { pct: 10, measured_at: "2026-12-09T07:00:00Z" } } },
    {
      vendor: "codex",
      name: "default",
      windows: {
        five_hour: { pct: 57, resets_at: "2026-12-09T11:04:33Z", stale: true, measured_at: "2026-12-09T07:17:07Z" },
        weekly: { pct: 90, resets_at: "2026-12-10T07:42:15Z", stale: true, measured_at: "2026-12-09T07:59:00Z" },
      },
    },
  ];
  const reads = [
    {
      vendor: "codex",
      name: "default",
      count: 1,
      measured_at: S("2026-12-09T07:50:00Z"),
      windows: { five_hour: { pct: 3, resets_at: S("2026-12-09T12:50:00Z") }, weekly: { pct: 0, resets_at: S("2026-12-16T07:50:00Z") } },
    },
  ];
  const out = mergeUsage(headroom, reads, NOW);
  const codex = out.find((u) => u.vendor === "codex");
  assert.equal(codex.windows.five_hour.pct, 3, "the read is newer than Headroom's 5-hour value");
  assert.equal(codex.windows.five_hour.stale, false);
  assert.equal(codex.windows.five_hour.resets_at, "2026-12-09T12:50:00.000Z");
  assert.equal(codex.windows.weekly.pct, 90, "Headroom saw the weekly window after the read: it stays");
  assert.equal(out[0].windows.five_hour.pct, 10, "Claude is untouched");
  assert.equal(headroom[1].windows.five_hour.pct, 57, "the input is not changed");
});

test("an account Headroom has not seen comes from the read; a passed reset reads 0; errors add nothing", () => {
  const reads = [
    { vendor: "codex", name: "w", measured_at: S("2026-12-09T07:00:00Z"), windows: { five_hour: { pct: 70, resets_at: S("2026-12-09T07:30:00Z") } } },
    { vendor: "codex", name: "broken", error: "Codex가 응답하지 않습니다", measured_at: S("2026-12-09T07:00:00Z") },
  ];
  const out = mergeUsage([], reads, NOW);
  assert.equal(out.length, 1);
  assert.deepEqual(out[0].windows.five_hour, { pct: 0, resets_at: null, stale: false, measured_at: "2026-12-09T07:00:00.000Z" });
});

test("reads are kept one per account", () => {
  let list = putReads([], [{ vendor: "codex", name: "a", count: 2 }, { vendor: "codex", name: "b", count: 1 }]);
  list = putReads(list, [{ vendor: "codex", name: "a", count: 1 }]);
  assert.deepEqual(
    list.map((r) => `${r.name}:${r.count}`),
    ["a:1", "b:1"],
  );
});

test("texts", () => {
  assert.equal(creditText({ count: 1, expires_at: S("2026-12-26T05:28:18Z") }), "초기화권 1개 · 12/26까지");
  assert.equal(creditText({ count: 0 }), "초기화권 없음");
  assert.equal(creditText({ count: null }), "", "not known: nothing shown");
  assert.equal(creditText({ error: "x" }), "");
  assert.equal(creditText(undefined), "");
  assert.equal(outcomeText({ outcome: "reset" }), "GPT 한도를 초기화했습니다");
  assert.equal(outcomeText({ outcome: "noCredit" }), "초기화권이 없습니다");
  assert.equal(outcomeText({ error: "끊김" }), "초기화권을 쓰지 못했습니다: 끊김");
});
