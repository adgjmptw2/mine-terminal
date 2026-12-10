// Offline stand-in for `codex app-server` in smoke tests: answers initialize, account/rateLimits/read and
// account/rateLimitResetCredit/consume like Codex does (JSON lines), no network, no account.
//   FAKE_RESETS_STATE  JSON file with { count, five, week } (made with 2 resets, 88 % / 95 % when missing)
//   FAKE_RESETS_LOG    every request is appended here as { method, params, codex_home }
import readline from "node:readline";
import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";

const stateFile = process.env.FAKE_RESETS_STATE;
const logFile = process.env.FAKE_RESETS_LOG;
const load = () => (stateFile && existsSync(stateFile) ? JSON.parse(readFileSync(stateFile, "utf8")) : { count: 2, five: 88, week: 95 });
const save = (s) => stateFile && writeFileSync(stateFile, JSON.stringify(s));
const out = (m) => process.stdout.write(JSON.stringify(m) + "\n");
const now = () => Math.floor(Date.now() / 1000);

function limits(s) {
  const credits = [];
  for (let i = 0; i < s.count; i++) {
    credits.push({ id: `c${i}`, status: "available", resetType: "codexRateLimits", grantedAt: now() - 86400, expiresAt: now() + (10 + i) * 86400, title: "Full reset (Weekly + 5 hr)" });
  }
  return {
    rateLimits: {
      limitId: "codex",
      planType: "plus",
      primary: { usedPercent: s.five, windowDurationMins: 300, resetsAt: now() + 3600 },
      secondary: { usedPercent: s.week, windowDurationMins: 10080, resetsAt: now() + 3 * 86400 },
    },
    rateLimitResetCredits: { availableCount: s.count, credits },
  };
}

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  let m;
  try {
    m = JSON.parse(line);
  } catch {
    return;
  }
  if (logFile) appendFileSync(logFile, JSON.stringify({ method: m.method, params: m.params ?? null, codex_home: process.env.CODEX_HOME ?? null }) + "\n");
  if (m.id === undefined) return; // a notification ("initialized")
  if (m.method === "initialize") return out({ id: m.id, result: { userAgent: "fake-codex" } });
  if (m.method === "account/rateLimits/read") return out({ id: m.id, result: limits(load()) });
  if (m.method === "account/rateLimitResetCredit/consume") {
    const s = load();
    if (!m.params || !m.params.idempotencyKey) return out({ id: m.id, error: { code: -32602, message: "idempotencyKey missing" } });
    if (s.count <= 0) return out({ id: m.id, result: { outcome: "noCredit" } });
    save({ count: s.count - 1, five: 0, week: 0 });
    return out({ id: m.id, result: { outcome: "reset" } });
  }
  out({ id: m.id, error: { code: -32601, message: `unknown method ${m.method}` } });
});
