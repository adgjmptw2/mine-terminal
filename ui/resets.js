// GPT usage-limit resets (Rust reads them from Codex's own app server) and the fresh 5-hour/weekly numbers that
// come with each read. No DOM here (node tests).

const iso = (sec) => new Date(sec * 1000).toISOString();

/**
 * Headroom's usage list, with each Codex window taken from the app server's read when that read is newer than
 * Headroom's (Headroom only sees Codex numbers when Codex runs; a reset shows at once this way).
 */
export function mergeUsage(headroom, resets, nowMs = Date.now()) {
  const out = (headroom || []).map((u) => ({ ...u, windows: { ...(u.windows || {}) } }));
  for (const r of resets || []) {
    if (r.vendor !== "codex" || r.error || !r.windows || !r.measured_at) continue;
    let u = out.find((x) => x.vendor === "codex" && x.name === r.name);
    if (!u) {
      u = { vendor: "codex", name: r.name, windows: {} };
      out.push(u);
    }
    for (const [key, w] of Object.entries(r.windows)) {
      const had = u.windows[key];
      const hadAt = had && Date.parse(had.measured_at || "");
      if (hadAt && hadAt >= r.measured_at * 1000) continue;
      const resetMs = w.resets_at ? w.resets_at * 1000 : null;
      const passed = resetMs !== null && resetMs <= nowMs;
      u.windows[key] = {
        pct: passed ? 0 : w.pct,
        resets_at: resetMs && !passed ? iso(w.resets_at) : null,
        stale: false,
        measured_at: iso(r.measured_at),
      };
    }
  }
  return out;
}

/** Keeps one read per account: the newest replaces the old one. */
export function putReads(list, reads) {
  const out = [...(list || [])];
  for (const r of reads || []) {
    const i = out.findIndex((x) => x.vendor === r.vendor && x.name === r.name);
    if (i >= 0) out[i] = r;
    else out.push(r);
  }
  return out;
}

/** "12/26" for a Unix time. */
function day(sec) {
  const d = new Date(sec * 1000);
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

/** "초기화권 1개 · 12/26까지", "초기화권 없음", or "" when not known. */
export function creditText(r) {
  if (!r || r.error || r.count === null || r.count === undefined) return "";
  if (r.count <= 0) return "초기화권 없음";
  return `초기화권 ${r.count}개${r.expires_at ? ` · ${day(r.expires_at)}까지` : ""}`;
}

/** What using one came to. */
export function outcomeText(m) {
  if (m.error) return `초기화권을 쓰지 못했습니다: ${m.error}`;
  switch (m.outcome) {
    case "reset":
      return "GPT 한도를 초기화했습니다";
    case "nothingToReset":
      return "지금은 초기화할 한도가 없습니다";
    case "noCredit":
      return "초기화권이 없습니다";
    case "alreadyRedeemed":
      return "이미 초기화했습니다";
    default:
      return `초기화 결과: ${m.outcome}`;
  }
}
