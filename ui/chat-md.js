// The small markdown the side chat shows: paragraphs, headings, fenced code, bullet and numbered lists, `code`,
// **bold**, *italic* and http(s) links. `parse` gives plain data (node tests check it); `render` builds DOM nodes
// with textContent only, so nothing in a model's answer is ever read as HTML.

/** Inline pieces of one line or paragraph: [{ t: "text"|"code"|"b"|"i"|"a", s, href? }]. */
export function inline(src) {
  const out = [];
  const re = /`([^`\n]+)`|\*\*([^*\n]+)\*\*|\*([^*\n]+)\*|\[([^\]\n]+)\]\((https?:\/\/[^\s)]+)\)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/g;
  let last = 0;
  let m;
  while ((m = re.exec(src))) {
    if (m.index > last) out.push({ t: "text", s: src.slice(last, m.index) });
    if (m[1] !== undefined) out.push({ t: "code", s: m[1] });
    else if (m[2] !== undefined) out.push({ t: "b", s: m[2] });
    else if (m[3] !== undefined) out.push({ t: "i", s: m[3] });
    else if (m[4] !== undefined) out.push({ t: "a", s: m[4], href: m[5] });
    else out.push({ t: "a", s: m[6], href: m[6] });
    last = re.lastIndex;
  }
  if (last < src.length) out.push({ t: "text", s: src.slice(last) });
  return out;
}

/** Blocks: [{ t: "p"|"h", inl } | { t: "code", lang, s } | { t: "ul"|"ol", items: [inl] }]. An unclosed fence
 *  (an answer still streaming) is code to the end. */
export function parse(text) {
  const lines = String(text || "").replace(/\r\n?/g, "\n").split("\n");
  const blocks = [];
  let para = [];
  const flush = () => {
    if (para.length) blocks.push({ t: "p", inl: inline(para.join("\n")) });
    para = [];
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const fence = /^\s*(```|~~~)\s*([\w+-]*)\s*$/.exec(line);
    if (fence) {
      flush();
      const code = [];
      for (i++; i < lines.length && !new RegExp(`^\\s*${fence[1]}\\s*$`).test(lines[i]); i++) code.push(lines[i]);
      blocks.push({ t: "code", lang: fence[2] || "", s: code.join("\n") });
      continue;
    }
    const h = /^\s{0,3}#{1,6}\s+(.*)$/.exec(line);
    if (h) {
      flush();
      blocks.push({ t: "h", inl: inline(h[1]) });
      continue;
    }
    const li = /^\s*([-*+]|\d{1,3}[.)])\s+(.*)$/.exec(line);
    if (li) {
      flush();
      const kind = /\d/.test(li[1]) ? "ol" : "ul";
      const prev = blocks[blocks.length - 1];
      if (prev && prev.t === kind && prev.open) prev.items.push(inline(li[2]));
      else blocks.push({ t: kind, items: [inline(li[2])], open: true });
      continue;
    }
    if (!line.trim()) {
      flush();
      const prev = blocks[blocks.length - 1];
      if (prev) prev.open = false;
      continue;
    }
    para.push(line);
  }
  flush();
  for (const b of blocks) delete b.open;
  return blocks;
}

function inlineNodes(doc, parts, into) {
  for (const p of parts) {
    if (p.t === "text") into.appendChild(doc.createTextNode(p.s));
    else {
      const el = doc.createElement(p.t === "b" ? "strong" : p.t === "i" ? "em" : p.t === "a" ? "a" : "code");
      el.textContent = p.s;
      if (p.t === "a") {
        el.dataset.href = p.href;
        el.title = p.href;
      }
      into.appendChild(el);
    }
  }
}

/** DOM for `text` (a fragment). Links carry data-href; the panel opens them in the default browser. */
export function render(text, doc = document) {
  const frag = doc.createDocumentFragment();
  for (const b of parse(text)) {
    if (b.t === "code") {
      const pre = doc.createElement("pre");
      const code = doc.createElement("code");
      code.textContent = b.s;
      pre.appendChild(code);
      frag.appendChild(pre);
    } else if (b.t === "ul" || b.t === "ol") {
      const list = doc.createElement(b.t);
      for (const item of b.items) {
        const li = doc.createElement("li");
        inlineNodes(doc, item, li);
        list.appendChild(li);
      }
      frag.appendChild(list);
    } else {
      const el = doc.createElement(b.t === "h" ? "h4" : "p");
      inlineNodes(doc, b.inl, el);
      frag.appendChild(el);
    }
  }
  return frag;
}
