// Codex's app server for the side chat (`codex app-server`, JSON-RPC, one object per line). After Aynx's
// side_chat/codex.rs (MIT): `initialize` → `initialized` → `thread/start` (the workspace folder, a read-only sandbox,
// asking on request: every write and command outside the sandbox comes as a card) makes it ready; `turn/start` sends a
// message, `item/agentMessage/delta` streams the answer, `item/*/requestApproval` asks (accept / decline),
// `item/tool/requestUserInput` asks questions (secret ones are refused without showing them), `turn/interrupt`
// stops, `turn/completed` ends a turn. No DOM here (node tests replay Aynx's recordings).

const UNSUPPORTED = -32601;

const clip = (s, n = 160) => {
  const t = String(s || "").replace(/\s+/g, " ").trim();
  return t.length > n ? t.slice(0, n - 1) + "…" : t;
};

const commandOf = (p) => (Array.isArray(p.command) ? p.command.join(" ") : p.command || "");

export class CodexChat {
  /** `resume`: a thread to continue (from an earlier program of this chat). */
  constructor(cwd, resume) {
    this.cli = "codex";
    this.cwd = cwd || null;
    this.resume = resume || null;
    this.id = 0;
    this.ready = false;
    this.thread = null;
    this.turn = null;
    /** request ids we sent → what for */
    this.calls = new Map();
    /** server request key → { raw id, questions? } */
    this.pending = new Map();
    /** items whose text came as deltas */
    this.streamed = new Set();
    /** fileChange item id → its paths (the approval request itself does not name them) */
    this.files = new Map();
  }

  request(method, params, what) {
    const id = ++this.id;
    this.calls.set(id, what || method);
    return JSON.stringify({ id, method, params });
  }

  start() {
    return [this.request("initialize", { clientInfo: { name: "mine", title: "mine", version: "1" }, capabilities: { experimentalApi: false } }, "init")];
  }

  line(text) {
    const events = [];
    const out = [];
    let v;
    try {
      v = JSON.parse(text);
    } catch {
      return { events, out };
    }
    if (!v || typeof v !== "object") return { events, out };
    const hasId = v.id !== undefined && v.id !== null;
    if (typeof v.method === "string" && hasId) this.serverRequest(v, events, out);
    else if (typeof v.method === "string") this.notification(v.method, v.params || {}, events);
    else if (hasId) this.response(v, events, out);
    return { events, out };
  }

  response(v, events, out) {
    const what = this.calls.get(v.id);
    this.calls.delete(v.id);
    if (v.error) {
      events.push({ type: "note", text: `${what || "요청"} 실패: ${clip(v.error.message || JSON.stringify(v.error))}` });
      if (what === "turn") events.push({ type: "end", status: "error", error: clip(v.error.message || "") });
      return;
    }
    const r = v.result || {};
    if (what === "init") {
      out.push(JSON.stringify({ method: "initialized" }));
      const params = { cwd: this.cwd, approvalPolicy: "on-request", sandbox: "read-only" };
      out.push(this.resume ? this.request("thread/resume", { ...params, threadId: this.resume }, "thread") : this.request("thread/start", params, "thread"));
    } else if (what === "thread") {
      this.thread = (r.thread && r.thread.id) || null;
      if (this.thread && !this.ready) {
        this.ready = true;
        events.push({ type: "ready" });
      }
    } else if (what === "turn" && r.turn && r.turn.id) this.turn = r.turn.id;
  }

  notification(method, p, events) {
    switch (method) {
      case "turn/started":
        this.turn = (p.turn && p.turn.id) || this.turn;
        events.push({ type: "turn" });
        break;
      case "item/agentMessage/delta":
        if (p.delta) {
          this.streamed.add(p.itemId);
          events.push({ type: "delta", text: p.delta });
        }
        break;
      case "item/started": {
        const it = p.item || {};
        if (it.type === "commandExecution") events.push({ type: "tool", id: it.id, name: "명령", title: clip(commandOf(it)) });
        else if (it.type === "fileChange") {
          const paths = (Array.isArray(it.changes) ? it.changes : []).map((c) => c && c.path).filter(Boolean);
          this.files.set(it.id, paths);
          events.push({ type: "tool", id: it.id, name: "파일", title: clip(paths.join(", ")) });
        } else if (it.type === "mcpToolCall" || it.type === "webSearch") events.push({ type: "tool", id: it.id, name: it.type === "webSearch" ? "검색" : it.tool || "도구", title: clip(it.query || it.server || "") });
        break;
      }
      case "item/completed": {
        const it = p.item || {};
        if (it.type === "agentMessage" && it.text && !this.streamed.has(it.id)) events.push({ type: "say", text: it.text });
        else if (it.type === "commandExecution" || it.type === "fileChange" || it.type === "mcpToolCall" || it.type === "webSearch") {
          events.push({ type: "tool-end", id: it.id, error: it.status === "failed" || it.status === "declined" || (typeof it.exitCode === "number" && it.exitCode !== 0) });
        }
        break;
      }
      case "serverRequest/resolved":
        for (const [k, q] of this.pending) {
          if (JSON.stringify(q.raw) === JSON.stringify(p.requestId)) {
            this.pending.delete(k);
            events.push({ type: "ask-gone", id: k });
          }
        }
        break;
      case "turn/completed": {
        const t = p.turn || {};
        this.turn = null;
        this.streamed.clear();
        for (const k of this.pending.keys()) events.push({ type: "ask-gone", id: k });
        this.pending.clear();
        if (t.status === "interrupted") events.push({ type: "end", status: "stopped" });
        else if (t.status === "failed") events.push({ type: "end", status: "error", error: clip((t.error && t.error.message) || "실패") });
        else events.push({ type: "end", status: "done" });
        break;
      }
      case "error":
        if (p.error && p.error.message) events.push({ type: "note", text: clip(p.error.message, 300) });
        break;
    }
  }

  serverRequest(v, events, out) {
    const p = v.params || {};
    const key = `c${JSON.stringify(v.id)}`;
    const refuse = (why) => out.push(JSON.stringify({ id: v.id, error: { code: UNSUPPORTED, message: why } }));
    switch (v.method) {
      case "item/commandExecution/requestApproval":
        this.pending.set(key, { raw: v.id });
        events.push({ type: "ask", id: key, kind: "permission", title: "명령 실행", detail: clip(commandOf(p), 400), reason: clip(p.reason || "", 300) });
        break;
      case "item/fileChange/requestApproval":
        this.pending.set(key, { raw: v.id });
        events.push({ type: "ask", id: key, kind: "permission", title: "파일 바꾸기", detail: clip((this.files.get(p.itemId) || []).join(", "), 400), reason: clip(p.reason || "", 300) });
        break;
      case "item/tool/requestUserInput": {
        const qs = Array.isArray(p.questions) ? p.questions : [];
        // A secret question (a password …) is never shown or answered here.
        if (!qs.length || qs.some((q) => q.isSecret || typeof q.id !== "string" || typeof q.question !== "string")) {
          refuse("answer in the terminal");
          events.push({ type: "note", text: "이 질문은 터미널에서 답해야 합니다" });
          break;
        }
        const questions = qs.map((q) => ({
          key: q.id,
          header: typeof q.header === "string" ? q.header : "",
          question: q.question,
          multi: false,
          options: (Array.isArray(q.options) ? q.options : []).filter((o) => o && typeof o.label === "string").map((o) => ({ label: o.label, description: o.description || "" })),
        }));
        this.pending.set(key, { raw: v.id, questions });
        events.push({ type: "ask", id: key, kind: "question", title: "질문", questions });
        break;
      }
      default:
        refuse("not supported here");
    }
  }

  user(text) {
    if (!this.thread) return [];
    return [this.request("turn/start", { threadId: this.thread, input: [{ type: "text", text, text_elements: [] }] }, "turn")];
  }

  /** What continues this conversation in a new program (`thread/resume`). */
  get session() {
    return this.thread;
  }

  /** Allow once or deny a permission card; a question turned down gets no answers (as Aynx does). */
  decide(id, allow) {
    const q = this.pending.get(id);
    if (!q || (q.questions && allow)) return [];
    this.pending.delete(id);
    if (q.questions) return [JSON.stringify({ id: q.raw, result: { answers: {} } })];
    return [JSON.stringify({ id: q.raw, result: { decision: allow ? "accept" : "decline" } })];
  }

  /** answers: { "<question id>": "<answer>" } */
  answer(id, answers) {
    const q = this.pending.get(id);
    if (!q || !q.questions) return [];
    this.pending.delete(id);
    const result = {};
    for (const qq of q.questions) if (typeof answers[qq.key] === "string") result[qq.key] = { answers: [answers[qq.key]] };
    return [JSON.stringify({ id: q.raw, result: { answers: result } })];
  }

  stop() {
    return this.thread && this.turn ? [this.request("turn/interrupt", { threadId: this.thread, turnId: this.turn }, "stop")] : [];
  }
}
