// Commands for the palette: every shortcut action plus a few without keys, with English and Korean words to search
// by, and a fuzzy matcher that also takes Korean initial consonants ("ㅂㅎ" finds "분할"). No DOM here.
import { ACTIONS, LABELS, parseCombo } from "./keymap.js";

/** Extra words (English, other Korean) per action, so "split" or "탭 닫기" both find things. */
const WORDS = {
  "new-tab": "new tab open shell powershell 새 셸",
  "close-pane": "close pane kill exit 닫기 끄기",
  "next-tab": "next tab 다음",
  "prev-tab": "previous tab 이전",
  "split-right": "split right vertical pane 세로 나누기",
  "split-down": "split down horizontal pane 가로 나누기",
  "focus-left": "focus move pane left 이동",
  "focus-right": "focus move pane right 이동",
  "focus-up": "focus move pane up 이동",
  "focus-down": "focus move pane down 이동",
  "resize-left": "resize pane 크기",
  "resize-right": "resize pane 크기",
  "resize-up": "resize pane 크기",
  "resize-down": "resize pane 크기",
  copy: "copy clipboard 클립보드",
  paste: "paste clipboard 클립보드",
  find: "find search 검색",
  "font-bigger": "font zoom in bigger 확대",
  "font-smaller": "font zoom out smaller 축소",
  "font-reset": "font zoom reset 원래",
  "reset-terminal": "reset clear terminal 지우기",
  shortcuts: "shortcuts keys keybindings 키",
  settings: "settings preferences options 옵션",
  "toggle-sidebar": "sidebar rail expand collapse 레일",
  theme: "theme color colour dark light glass 색 어둡게 밝게 유리",
  palette: "command palette 명령",
  search: "search everything 찾기 검색",
  "new-claude": "claude code agent ai 에이전트 클로드",
  "new-codex": "codex openai agent ai 에이전트 코덱스",
  "new-agy": "agy antigravity gemini agent ai 에이전트",
  "new-opencode": "opencode go agent ai 에이전트 오픈코드",
  "toggle-chat": "side chat claude codex ai talk 채팅 대화 사이드",
  "toggle-pipeline": "pipeline agents jev neon astra carbon review plan orchestration 파이프라인 에이전트 검수 계획 대화",
  home: "home start 시작 첫 화면",
};

/** Commands that have no shortcut of their own (run by the palette only). */
export const EXTRA = [
  ["settings-file", "settings.toml 열기", "settings file toml edit 파일"],
  ["add-workspace", "작업 공간 추가", "workspace folder add 폴더"],
  ["toggle-status-bar", "아래 상태줄 보이기·숨기기", "status bar footer bottom 상태줄 하단"],
  ["split-claude", "Claude 오른쪽 분할로", "claude agent split 에이전트 클로드"],
  ["split-codex", "Codex 오른쪽 분할로", "codex agent split 에이전트 코덱스"],
  ["split-agy", "agy 오른쪽 분할로", "agy agent split 에이전트"],
  ["split-opencode", "OpenCode 오른쪽 분할로", "opencode agent split 에이전트 오픈코드"],
];

/** Every command as { id, label, words } in the order the key list shows them. */
export function commandList() {
  return [
    ...ACTIONS.filter(([id]) => !/^tab-[1-8]$/.test(id)).map(([id, label]) => ({ id, label, words: WORDS[id] || "" })),
    ...EXTRA.map(([id, label, words]) => ({ id, label, words })),
  ];
}

// ---- Korean initial consonants ---------------------------------------------------------------------------------

const CHO = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";

/** The initial consonant of a Hangul syllable, or the character itself. */
export function cho(ch) {
  const c = ch.charCodeAt(0);
  return c >= 0xac00 && c <= 0xd7a3 ? CHO[Math.floor((c - 0xac00) / 588)] : ch;
}

const isCho = (ch) => CHO.includes(ch);

/** Does query character `q` match text character `t`? Case-insensitive; a lone consonant matches its syllables. */
function same(q, t) {
  if (q === t) return true;
  if (q.toLowerCase() === t.toLowerCase()) return true;
  return isCho(q) && cho(t) === q;
}

const boundary = (text, i) => i === 0 || /[\s\-_/·—(.]/.test(text[i - 1]);

/**
 * Fuzzy match: every query character in order. Returns { score, hits } (hit indices in `text`) or null.
 * Earlier, consecutive and word-start matches score higher; a plain substring scores highest.
 */
export function fuzzy(query, text) {
  const q = [...query.replace(/\s+/g, "")];
  if (!q.length) return { score: 0, hits: [] };
  const t = [...text];
  const lower = text.toLowerCase();
  const sub = lower.indexOf(query.trim().toLowerCase());
  if (sub >= 0 && query.trim()) {
    const hits = [];
    for (let i = 0; i < [...query.trim()].length; i++) hits.push(sub + i);
    return { score: 100 + (boundary(t, sub) ? 20 : 0) - sub, hits };
  }
  const hits = [];
  let score = 0;
  let ti = 0;
  for (const qc of q) {
    // Prefer a word-start match ahead, else the next match.
    let found = -1;
    for (let i = ti; i < t.length; i++) {
      if (!same(qc, t[i])) continue;
      if (found < 0) found = i;
      if (boundary(t, i)) {
        found = i;
        break;
      }
    }
    if (found < 0) return null;
    score += 10 + (boundary(t, found) ? 8 : 0) + (hits.length && hits[hits.length - 1] === found - 1 ? 6 : 0) - Math.min(5, found - ti);
    hits.push(found);
    ti = found + 1;
  }
  return { score, hits };
}

/**
 * Items [{ label, words?, ... }] that match `query`, best first, each with `hits` for highlighting the label.
 * A match only in `words` ranks below label matches and highlights nothing.
 */
export function search(query, items) {
  if (!query.trim()) return items.map((it) => ({ ...it, hits: [], score: 0 }));
  const out = [];
  for (const it of items) {
    const m = fuzzy(query, it.label);
    if (m) {
      out.push({ ...it, hits: m.hits, score: m.score + 50 });
      continue;
    }
    const w = it.words ? fuzzy(query, it.words) : null;
    if (w) out.push({ ...it, hits: [], score: w.score });
  }
  return out.sort((a, b) => b.score - a.score);
}

// ---- shortcuts ------------------------------------------------------------------------------------------------

const CODE_NAMES = {
  Equal: "=", Minus: "-", BracketLeft: "[", BracketRight: "]", Slash: "/", Backslash: "\\", Comma: ",", Period: ".",
  Semicolon: ";", Quote: "'", Backquote: "`", ArrowLeft: "Left", ArrowRight: "Right", ArrowUp: "Up", ArrowDown: "Down",
  Tab: "Tab", Enter: "Enter", Space: "Space", Escape: "Esc", Backspace: "Backspace", Insert: "Insert", Delete: "Delete",
  Home: "Home", End: "End", PageUp: "PageUp", PageDown: "PageDown",
};

/** A key press as a shortcut string ("Ctrl+Shift+K"), or null for a bare modifier / a key nook does not name. */
export function eventToCombo(ev) {
  const code = ev.code || "";
  let key = null;
  if (/^Key[A-Z]$/.test(code)) key = code.slice(3);
  else if (/^Digit[0-9]$/.test(code)) key = code.slice(5);
  else if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) key = code;
  else key = CODE_NAMES[code] || null;
  if (!key) return null;
  const parts = [];
  if (ev.ctrlKey) parts.push("Ctrl");
  if (ev.shiftKey) parts.push("Shift");
  if (ev.altKey) parts.push("Alt");
  // A shortcut needs Ctrl or Alt (or is a function key), or it would steal typing.
  if (!ev.ctrlKey && !ev.altKey && !/^F\d+$/.test(key) && !/^(Insert|PageUp|PageDown|Home|End)$/.test(key)) return null;
  return [...parts, key].join("+");
}

/** The other action already using `combo` in the effective keys table, or null. */
export function conflict(keys, action, combo) {
  const want = parseCombo(combo);
  if (!want) return null;
  const same = (c) => c && c.code === want.code && c.ctrl === want.ctrl && c.shift === want.shift && c.alt === want.alt;
  for (const [a, spec] of Object.entries(keys || {})) {
    if (a === action || !LABELS.has(a)) continue;
    // Compared as keys: "Shift+Alt+=" and "alt+shift+=" are the same shortcut.
    for (const s of Array.isArray(spec) ? spec : [spec]) if (s && same(parseCombo(s))) return a;
  }
  return null;
}
