// Small inline icons (stroke, take the text colour) and the agent logos.
import { S } from "./state.js";
import { NOOK } from "./ipc.js";

const s = (body, size = 16, extra = "") =>
  `<svg width="${size}" height="${size}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"${extra}>${body}</svg>`;

export const ICON = {
  terminal: (n = 14) => s('<path d="M3 4.5l3.5 3.5L3 11.5M8.5 12h4.5"></path>', n),
  splitRight: (n = 14) => s('<rect x="1.5" y="2.5" width="13" height="11" rx="2.5"></rect><path d="M8 2.5v11"></path>', n),
  splitDown: (n = 14) => s('<rect x="1.5" y="2.5" width="13" height="11" rx="2.5"></rect><path d="M1.5 8h13"></path>', n),
  close: (n = 10) =>
    `<svg width="${n}" height="${n}" viewBox="0 0 10 10" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7"></path></svg>`,
  plus: (n = 14) => s('<path d="M8 3v10M3 8h10"></path>', n),
  back: (n = 14) => s('<path d="M10 3L5 8l5 5"></path>', n),
  gauge: (n = 11) => s('<path d="M2.5 11a5.5 5.5 0 1 1 11 0"></path><path d="M8 11l2.5-3.5"></path>', n, ' stroke-width="1.6"'),
  folder: (n = 11) =>
    s('<path d="M1.5 4.5a1.5 1.5 0 0 1 1.5-1.5h3l1.5 1.5h5.5a1.5 1.5 0 0 1 1.5 1.5v5.5a1.5 1.5 0 0 1-1.5 1.5H3a1.5 1.5 0 0 1-1.5-1.5z"></path>', n),
  branch: (n = 11) =>
    s('<circle cx="4.5" cy="3.5" r="1.5"></circle><circle cx="4.5" cy="12.5" r="1.5"></circle><circle cx="11.5" cy="5.5" r="1.5"></circle><path d="M4.5 5v6M11.5 7c0 2.5-3 2.5-7 4"></path>', n),
  person: (n = 11) => s('<circle cx="8" cy="5.5" r="2.8"></circle><path d="M2.5 14c.7-2.6 2.9-4 5.5-4s4.8 1.4 5.5 4"></path>', n),
  sidebarOpen: (n = 16) => s('<rect x="1.5" y="2.5" width="13" height="11" rx="2.5"></rect><path d="M6 2.5v11M8.8 6.2L10.6 8l-1.8 1.8"></path>', n),
  sidebarClose: (n = 16) => s('<rect x="1.5" y="2.5" width="13" height="11" rx="2.5"></rect><path d="M6 2.5v11M10.6 6.2L8.8 8l1.8 1.8"></path>', n),
  home: (n = 16) => s('<path d="M2.5 7.2L8 2.5l5.5 4.7V13a.5.5 0 0 1-.5.5H9.6V10H6.4v3.5H3a.5.5 0 0 1-.5-.5z"></path>', n),
  search: (n = 16) => s('<circle cx="7" cy="7" r="4.5"></circle><path d="M10.5 10.5L14 14"></path>', n, ' stroke-width="1.5"'),
  gear: (n = 16) =>
    s('<circle cx="8" cy="8" r="2.3"></circle><path d="M8 1.8v1.8M8 12.4v1.8M1.8 8h1.8M12.4 8h1.8M3.6 3.6l1.3 1.3M11.1 11.1l1.3 1.3M3.6 12.4l1.3-1.3M11.1 4.9l1.3-1.3"></path>', n),
};

/** Status glyphs (Aynx's three): working (turning arc), waiting for the user (dots), finished (check). */
export const GLYPH = {
  running:
    '<svg class="spin" width="12" height="12" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9" fill="none" stroke="var(--accent-soft)" stroke-width="3"></circle><path d="M12 3a9 9 0 0 1 9 9" fill="none" stroke="var(--accent)" stroke-width="3" stroke-linecap="round"></path></svg>',
  waiting:
    '<svg width="12" height="12" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="10" fill="var(--accent)"></circle><circle cx="7.5" cy="12" r="1.7" fill="var(--on-accent)"></circle><circle cx="12" cy="12" r="1.7" fill="var(--on-accent)"></circle><circle cx="16.5" cy="12" r="1.7" fill="var(--on-accent)"></circle></svg>',
  finished:
    '<svg width="12" height="12" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="10" fill="var(--ok)"></circle><path d="M7.5 12.4l3 3 6-6.2" fill="none" stroke="var(--bg)" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"></path></svg>',
};

/** The logo of an agent (claude, codex, agy), or the terminal icon for a plain shell. */
const AGENT_ICONS = new Set(["claude", "codex", "agy", "opencode"]);

/** Agents drawn as characters (Aynx's GPT, Claude and Gemini; OpenCode only with the user's own picture next to the
 * exe, assets\\avatars\\opencode.png) or as their logos ([theme] icons). */
export const characters = () => ((S.config.theme || {}).icons || "character") !== "logo";

/** True when `kind` is drawn as a character now (OpenCode only with the user's own picture); callers size by it. */
export const hasCharacter = (kind) => AGENT_ICONS.has(kind) && characters() && (kind !== "opencode" || !!NOOK.opencodeAvatar);

/** An agent's picture, or the terminal icon. */
export function logo(kind, n = 14) {
  if (AGENT_ICONS.has(kind)) {
    return hasCharacter(kind)
      ? `<img class="avatar" src="${kind === "opencode" ? "assets/avatars/opencode.png" : `icons/avatars/${kind}.png`}" width="${n}" height="${n}" alt="">`
      : `<img src="icons/${kind}.svg" width="${n}" height="${n}" alt="">`;
  }
  return ICON.terminal(n);
}
