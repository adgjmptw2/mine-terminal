// Claude Code's headless mode for the side chat: `claude -p --input-format stream-json --output-format stream-json
// --verbose --include-partial-messages --permission-prompt-tool stdio`. One JSON object per line both ways. After
// Aynx's side_chat/claude.rs (MIT): `initialize` makes it ready, `system/init` opens a turn, `stream_event` text
// deltas stream the answer, `control_request can_use_tool` asks permission (allow sends the input back as
// `updatedInput`; AskUserQuestion is answered through `updatedInput.answers`), `interrupt` stops, `result` ends a turn.
// No DOM here (node tests replay Aynx's recordings).

/** A short line for what a tool is about to do. */
export function toolTitle(name, input) {
  const i = input && typeof input === "object" ? input : {};
  const pick = i.command || i.file_path || i.path || i.url || i.pattern || i.query || i.description || "";
  const s = String(pick).replace(/\s+/g, " ").trim();
  return s.length > 160 ? s.slice(0, 159) + "…" : s;
}

/** Claude's AskUserQuestion input as the card's questions (keyed by the question text, as the answer must be). */
function questionsOf(input) {
  const qs = Array.isArray(input && input.questions) ? input.questions : [];
  return qs
    .filter((q) => q && typeof q.question === "string")
    .map((q) => ({
      key: q.question,
      header: typeof q.header === "string" ? q.header : "",
      question: q.question,
      multi: !!q.multiSelect,
      options: (Array.isArray(q.options) ? q.options : []).filter((o) => o && typeof o.label === "string").map((o) => ({ label: o.label, description: typeof o.description === "string" ? o.description : "" })),
    }));
}

export class ClaudeChat {
  constructor() {
    this.cli = "claude";
    this.seq = 0;
    this.ready = false;
    this.inTurn = false;
    /** Messages whose text came as deltas (their full copy in `assistant` is not shown again). */
    this.streamed = new Set();
    this.message = null;
    /** request id → the tool input (sent back when allowed). */
    this.pending = new Map();
  }

  control(request) {
    return JSON.stringify({ type: "control_request", request_id: `n${++this.seq}`, request });
  }

  /** Lines to write first. */
  start() {
    this.initId = `n${this.seq + 1}`;
    return [this.control({ subtype: "initialize" })];
  }

  /** One line from the program: `{ events, out }` (events for the page, lines to write back). */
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
    // A sub-agent's own conversation is not shown (its tool calls are, through the main one).
    if (typeof v.parent_tool_use_id === "string") return { events, out };
    switch (v.type) {
      case "control_response": {
        const r = v.response || {};
        if (r.request_id === this.initId && !this.ready) {
          if (r.subtype === "success") {
            this.ready = true;
            events.push({ type: "ready" });
          } else events.push({ type: "note", text: `준비 실패: ${r.error || "?"}` });
        }
        break;
      }
      case "control_request": {
        const req = v.request || {};
        const id = v.request_id;
        if (req.subtype === "can_use_tool" && typeof id === "string") {
          this.pending.set(id, req.input || {});
          if (req.tool_name === "AskUserQuestion") {
            events.push({ type: "ask", id, kind: "question", title: "질문", questions: questionsOf(req.input) });
          } else {
            const name = req.display_name || req.tool_name || "도구";
            events.push({ type: "ask", id, kind: "permission", title: name, detail: toolTitle(req.tool_name, req.input) });
          }
        } else if (typeof id === "string") {
          // Something this chat cannot answer: say so at once rather than leave the program waiting.
          out.push(JSON.stringify({ type: "control_response", response: { subtype: "error", request_id: id, error: "not supported here" } }));
        }
        break;
      }
      case "control_cancel_request":
        if (this.pending.delete(v.request_id)) events.push({ type: "ask-gone", id: v.request_id });
        break;
      case "system":
        // The id that continues this conversation in a new program (`--resume`).
        if (v.subtype === "init" && typeof v.session_id === "string") this.session = v.session_id;
        if (v.subtype === "init" && !this.inTurn) {
          this.inTurn = true;
          events.push({ type: "turn" });
        }
        break;
      case "stream_event": {
        const e = v.event || {};
        if (e.type === "message_start") this.message = (e.message && e.message.id) || null;
        else if (e.type === "content_block_delta" && e.delta && e.delta.type === "text_delta" && e.delta.text) {
          if (this.message) this.streamed.add(this.message);
          events.push({ type: "delta", text: e.delta.text });
        }
        break;
      }
      case "assistant": {
        const m = v.message || {};
        for (const b of Array.isArray(m.content) ? m.content : []) {
          if (b.type === "text" && b.text && !this.streamed.has(m.id)) events.push({ type: "say", text: b.text });
          else if (b.type === "tool_use") events.push({ type: "tool", id: b.id, name: b.name, title: toolTitle(b.name, b.input) });
        }
        break;
      }
      case "user": {
        const c = v.message && v.message.content;
        for (const b of Array.isArray(c) ? c : []) if (b.type === "tool_result") events.push({ type: "tool-end", id: b.tool_use_id, error: !!b.is_error });
        break;
      }
      case "result": {
        this.inTurn = false;
        this.streamed.clear();
        for (const id of this.pending.keys()) events.push({ type: "ask-gone", id });
        this.pending.clear();
        const reason = v.terminal_reason || "";
        if (/^aborted/.test(reason)) events.push({ type: "end", status: "stopped" });
        else if (v.is_error) events.push({ type: "end", status: "error", error: typeof v.result === "string" ? v.result : reason || "오류" });
        else events.push({ type: "end", status: "done" });
        break;
      }
    }
    return { events, out };
  }

  user(text) {
    return [JSON.stringify({ type: "user", message: { role: "user", content: text }, parent_tool_use_id: null })];
  }

  /** Allow once or deny a permission card. */
  decide(id, allow) {
    if (!this.pending.has(id)) return [];
    const input = this.pending.get(id);
    this.pending.delete(id);
    const response = allow ? { behavior: "allow", updatedInput: input } : { behavior: "deny", message: "The user declined." };
    return [JSON.stringify({ type: "control_response", response: { subtype: "success", request_id: id, response } })];
  }

  /** A question card's answers: { "<question>": "<answer>" }. */
  answer(id, answers) {
    if (!this.pending.has(id)) return [];
    const input = this.pending.get(id);
    this.pending.delete(id);
    const response = { behavior: "allow", updatedInput: { ...input, answers } };
    return [JSON.stringify({ type: "control_response", response: { subtype: "success", request_id: id, response } })];
  }

  stop() {
    return this.inTurn ? [this.control({ subtype: "interrupt" })] : [];
  }
}
