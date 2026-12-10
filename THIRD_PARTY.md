# Third-party code

## Bundled in the program (ui/vendor/)

| Package | Version | License |
|---|---|---|
| @xterm/xterm | 6.0.0 | MIT |
| @xterm/addon-fit | 0.11.0 | MIT |
| @xterm/addon-webgl | 0.19.0 | MIT |
| @xterm/addon-unicode11 | 0.9.0 | MIT |
| @xterm/addon-web-links | 0.12.0 | MIT |
| @xterm/addon-search | 0.16.0 | MIT |

Full notice: [ui/vendor/LICENSE-xterm.txt](ui/vendor/LICENSE-xterm.txt) (the addons are in the same repository under
the same license). Exact versions: ui/vendor/VERSIONS.txt.

| Item | Source | License |
|---|---|---|
| Claude, OpenAI (Codex) and Gemini (agy) marks in ui/icons/ | @lobehub/icons (flat single-colour paths) | MIT, [ui/vendor/LICENSE-lobe-icons.txt](ui/vendor/LICENSE-lobe-icons.txt) |

The marks are the companies' trademarks; mine only uses them to label which tool a pane runs.

| Picture | Source | License |
|---|---|---|
| ui/icons/avatars/claude.png, codex.png (GPT), agy.png (Gemini) | Aynx `src/lib/assets/app-icons/` (lzyxion/aynx, 3dfa443), copied unchanged | MIT, [ui/vendor/LICENSE-aynx.txt](ui/vendor/LICENSE-aynx.txt) |
| (none) assets\avatars\opencode.png next to mine.exe | not in this repository: character mode shows OpenCode's logo unless you put your own picture there | yours |
| ui/icons/opencode.svg | drawn for mine | — |

| Code | Source | License |
|---|---|---|
| ui/color-themes.js (generated table; ids and family names are mine's) | Aynx `src/lib/app-color-themes.ts`, `dynamic-color.ts`, `theme.ts` (3dfa443), run unchanged through esbuild by scripts/gen-aynx-themes.mjs; mine's readability floors applied on top (scripts/aynx-map.mjs) | MIT, [ui/vendor/LICENSE-aynx.txt](ui/vendor/LICENSE-aynx.txt) |
| ui/chat-claude.js, ui/chat-codex.js | written for mine after Aynx `src-tauri/src/side_chat/claude.rs` and `codex.rs` (the line shapes and replies) | MIT notice above (Aynx) |
| ui/tests/fixtures/chat/*.jsonl | Aynx `src-tauri/src/side_chat/fixtures/` (recorded tool output), copied unchanged | MIT, [ui/vendor/LICENSE-aynx.txt](ui/vendor/LICENSE-aynx.txt) |
| ui/vendor/material-color.mjs | @material/material-color-utilities 0.4.0, unmodified, bundled and minified with esbuild (only loaded when taking a colour from the background picture) | Apache-2.0, [ui/vendor/LICENSE-material-color-utilities.txt](ui/vendor/LICENSE-material-color-utilities.txt) |

## Next to mine.exe, not in this repository

`scripts/get-conpty.ps1` downloads Microsoft's `Microsoft.Windows.Console.ConPTY` 1.25.261109001 (MIT, from
https://github.com/microsoft/terminal) from nuget.org, checks the package against nuget.org's SHA-512 and both files
against Microsoft's Authenticode signature, and copies `conpty.dll` and `OpenConsole.exe` next to mine.exe. Anyone
passing those two files on must include the MIT notice of microsoft/terminal.

`scripts/get-assets.ps1` downloads the Pretendard variable font 1.3.9 (SIL Open Font License 1.1,
https://github.com/orioncactus/pretendard), checks its pinned SHA-256 and copies it with its license into
`assets\` next to mine.exe. The license is also in [ui/vendor/LICENSE-Pretendard.txt](ui/vendor/LICENSE-Pretendard.txt).

Rust crates are listed in Cargo.lock with their own licenses (wry, tao, webview2-com, windows, windows-sys, serde,
toml, toml_edit, base64, embed-manifest — MIT and/or Apache-2.0).

## Ideas, not code

Orca (MIT) and Paseo (its own code Apache-2.0) were looked at for features and the account-switching flow; no code
from them is included. What came from Aynx (MIT) is listed in the tables above. If anything else is copied later, its
license text and notice go here, and for Apache-2.0 code a note of what was changed.
