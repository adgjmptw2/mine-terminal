// Shortcut strings ("Ctrl+Shift+T", "Alt+Shift+=") ↔ keyboard events. No DOM here (node tests).
// Matching uses `event.code` (the physical key), so it works the same with the Korean IME on.

export const ACTIONS = [
  ["new-tab", "새 탭"],
  ["close-pane", "칸 닫기"],
  ["next-tab", "다음 탭"],
  ["prev-tab", "이전 탭"],
  ["tab-1", "1번 탭"], ["tab-2", "2번 탭"], ["tab-3", "3번 탭"], ["tab-4", "4번 탭"], ["tab-5", "5번 탭"],
  ["tab-6", "6번 탭"], ["tab-7", "7번 탭"], ["tab-8", "8번 탭"], ["tab-9", "마지막 탭"],
  ["split-right", "오른쪽으로 분할"],
  ["split-down", "아래로 분할"],
  ["focus-left", "왼쪽 칸"], ["focus-right", "오른쪽 칸"], ["focus-up", "위 칸"], ["focus-down", "아래 칸"],
  ["resize-left", "칸 왼쪽으로"], ["resize-right", "칸 오른쪽으로"], ["resize-up", "칸 위로"], ["resize-down", "칸 아래로"],
  ["copy", "복사"],
  ["paste", "붙여넣기"],
  ["find", "찾기"],
  ["scroll-page-up", "한 화면 위로"],
  ["scroll-page-down", "한 화면 아래로"],
  ["scroll-top", "맨 위로"],
  ["scroll-bottom", "맨 아래로"],
  ["font-bigger", "글자 크게"],
  ["font-smaller", "글자 작게"],
  ["font-reset", "글자 크기 처음대로"],
  ["reset-terminal", "터미널 초기화"],
  ["shortcuts", "단축키 보기"],
  ["settings", "설정"],
  ["toggle-sidebar", "사이드바 펼치기·접기"],
  ["theme", "테마"],
  ["palette", "명령 팔레트"],
  ["search", "모두 찾기"],
  ["new-claude", "Claude 새 탭"],
  ["new-codex", "Codex 새 탭"],
  ["new-agy", "agy 새 탭"],
  ["new-opencode", "OpenCode 새 탭"],
  ["toggle-chat", "사이드 채팅"],
  ["toggle-pipeline", "파이프라인"],
  ["home", "홈"],
];

export const LABELS = new Map(ACTIONS);

const NAMED = {
  "=": "Equal", "+": "Equal", "-": "Minus", "[": "BracketLeft", "]": "BracketRight", "/": "Slash", "?": "Slash",
  "\\": "Backslash", ",": "Comma", ".": "Period", ";": "Semicolon", "'": "Quote", "`": "Backquote",
  left: "ArrowLeft", right: "ArrowRight", up: "ArrowUp", down: "ArrowDown",
  tab: "Tab", enter: "Enter", space: "Space", esc: "Escape", escape: "Escape", backspace: "Backspace",
  insert: "Insert", delete: "Delete", home: "Home", end: "End", pageup: "PageUp", pagedown: "PageDown",
};

/** "Ctrl+Shift+T" → { ctrl, shift, alt, code: "KeyT" }, or null if it is not a key nook understands. */
export function parseCombo(s) {
  if (typeof s !== "string" || !s.trim()) return null;
  const parts = s.split("+").map((p) => p.trim());
  // "Ctrl++" means Ctrl and the plus key.
  if (s.trim().endsWith("++")) parts.splice(parts.length - 2, 2, "+");
  const combo = { ctrl: false, shift: false, alt: false, code: null };
  for (let i = 0; i < parts.length; i++) {
    const p = parts[i];
    const lower = p.toLowerCase();
    const last = i === parts.length - 1;
    if (!last && (lower === "ctrl" || lower === "control")) combo.ctrl = true;
    else if (!last && lower === "shift") combo.shift = true;
    else if (!last && lower === "alt") combo.alt = true;
    else if (last) combo.code = keyCode(p);
    else return null;
  }
  return combo.code ? combo : null;
}

function keyCode(p) {
  if (/^[a-z]$/i.test(p)) return "Key" + p.toUpperCase();
  if (/^[0-9]$/.test(p)) return "Digit" + p;
  if (/^f([1-9]|1[0-9]|2[0-4])$/i.test(p)) return p.toUpperCase();
  return NAMED[p.toLowerCase()] || NAMED[p] || null;
}

export function matches(combo, ev) {
  return (
    !!combo &&
    ev.code === combo.code &&
    !!ev.ctrlKey === combo.ctrl &&
    !!ev.shiftKey === combo.shift &&
    !!ev.altKey === combo.alt &&
    !ev.metaKey
  );
}

/**
 * Build the lookup from the effective `keys` table ({ action: "Ctrl+X" | ["Ctrl+X", ...] | "" }).
 * Returns { find(ev) → action | null, shown(action) → ["Ctrl+X", ...], problems: [text] }.
 */
export function compile(keys) {
  const list = [];
  const shown = new Map();
  const problems = [];
  for (const [action, spec] of Object.entries(keys || {})) {
    if (!LABELS.has(action)) {
      problems.push(`모르는 동작: ${action}`);
      continue;
    }
    const combos = (Array.isArray(spec) ? spec : [spec]).filter((s) => s !== "");
    shown.set(action, []);
    for (const s of combos) {
      const c = parseCombo(s);
      if (!c) {
        problems.push(`읽을 수 없는 키: ${action} = ${s}`);
        continue;
      }
      list.push([c, action]);
      shown.get(action).push(s);
    }
  }
  return {
    find(ev) {
      for (const [c, action] of list) if (matches(c, ev)) return action;
      return null;
    },
    shown: (action) => shown.get(action) || [],
    problems,
  };
}
