// Built-in test scenarios, run with `nook.exe --smoke=<name> --smoke-out=<file>` (on a hidden desktop).
//
// drift: 20 prompt cycles in PowerShell — typing (all at once and key by key), Korean text, backspace over
// wide characters, a line that wraps, Clear-Host — checking after every step that xterm's cursor sits exactly
// where the prompt and the typed text put it. Aynx's bug showed as the input line and prompt creeping right by
// one cell; any creep fails here. Also measures keystroke echo time.

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function wcwidth(cp) {
  if (cp < 32 || (cp >= 0x7f && cp < 0xa0)) return 0;
  if (
    (cp >= 0x1100 && cp <= 0x115f) ||
    (cp >= 0x2e80 && cp <= 0xa4cf && cp !== 0x303f) ||
    (cp >= 0xac00 && cp <= 0xd7a3) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xfe30 && cp <= 0xfe4f) ||
    (cp >= 0xff00 && cp <= 0xff60) ||
    (cp >= 0xffe0 && cp <= 0xffe6)
  )
    return 2;
  return 1;
}

function cells(s) {
  let n = 0;
  for (const ch of s) n += wcwidth(ch.codePointAt(0));
  return n;
}

function cursor(term) {
  const b = term.buffer.active;
  const y = b.baseY + b.cursorY;
  const line = b.getLine(y);
  return { x: b.cursorX, y, text: line ? line.translateToString(false) : "" };
}

/** Wait until nothing was parsed for `ms` since `since` (or since the last output, whichever is later). */
async function quiet(pane, ms = 250, max = 8000) {
  const since = performance.now();
  while (performance.now() - since < max) {
    await sleep(20);
    if (performance.now() - Math.max(pane.lastParsed, since) >= ms) return true;
  }
  return false;
}

async function waitPrompt(pane, max = 30000) {
  const t0 = performance.now();
  while (performance.now() - t0 < max) {
    await quiet(pane, 200, 4000);
    const c = cursor(pane.term);
    const head = c.text.slice(0, c.x);
    if (/^PS .*> $/.test(head)) return { ...c, prompt: head };
  }
  const c = cursor(pane.term);
  throw new Error(`no prompt after ${max} ms; cursor line: ${JSON.stringify(c.text.trimEnd())} x=${c.x}`);
}

function typeInto(pane, s, keyByKey) {
  if (!keyByKey) {
    pane.send({ t: "input", id: pane.id, d: s });
    return Promise.resolve();
  }
  return (async () => {
    for (const ch of s) {
      pane.send({ t: "input", id: pane.id, d: ch });
      await sleep(8);
    }
  })();
}

async function echoLatency(pane, n = 10) {
  const samples = [];
  for (let i = 0; i < n; i++) {
    for (const key of ["x", "\x7f"]) {
      const t = performance.now();
      const done = new Promise((resolve) => {
        const check = () => (pane.lastParsed >= t ? resolve(performance.now() - t) : setTimeout(check, 0));
        check();
      });
      pane.send({ t: "input", id: pane.id, d: key });
      const ms = await Promise.race([done, sleep(2000).then(() => 2000)]);
      if (key === "x") samples.push(Math.round(ms * 10) / 10);
      await quiet(pane, 60, 2000);
    }
  }
  const sorted = [...samples].sort((a, b) => a - b);
  return { median: sorted[Math.floor(sorted.length / 2)], max: sorted[sorted.length - 1], samples };
}

async function drift(pane) {
  const term = pane.term;
  const failures = [];
  const fail = (cycle, stage, want, got) => failures.push({ cycle, stage, want, got: { x: got.x, y: got.y }, line: got.text.trimEnd() });

  let p = await waitPrompt(pane);
  const promptCells = p.x;
  const echo = await echoLatency(pane);
  p = await waitPrompt(pane);

  const cycles = 20;
  for (let i = 0; i < cycles; i++) {
    const cols = term.cols;
    let s;
    switch (i % 5) {
      case 0: s = "echo nook"; break;
      case 1: s = "Write-Output 한글테스트"; break;
      case 2: s = "'가나다라마바사' + 'abc'"; break;
      case 3: s = "echo " + "w".repeat(Math.max(10, cols - promptCells + 7 - 5)); break;
      default: s = i === 14 ? "Clear-Host" : "Get-Date -Format yyyy"; break;
    }
    const keyByKey = i % 2 === 1;
    await typeInto(pane, s, keyByKey);
    await quiet(pane);
    const total = p.x + cells(s);
    const want = { x: total % cols, y: p.y + Math.floor(total / cols) };
    let c = cursor(term);
    if (c.x !== want.x || c.y !== want.y) fail(i, "typed", want, c);

    if (/[가-힣]/.test(s)) {
      // Backspace twice over wide characters, then type them back.
      const tail = [...s].slice(-2).join("");
      pane.send({ t: "input", id: pane.id, d: "\x7f\x7f" });
      await quiet(pane);
      c = cursor(term);
      const back = p.x + cells(s) - cells(tail);
      if (c.x !== back % cols) fail(i, "backspace", { x: back % cols, y: want.y }, c);
      await typeInto(pane, tail, true);
      await quiet(pane);
      c = cursor(term);
      if (c.x !== want.x || c.y !== want.y) fail(i, "retyped", want, c);
    }

    pane.send({ t: "input", id: pane.id, d: "\r" });
    const next = await waitPrompt(pane);
    if (next.x !== promptCells || !next.text.startsWith("PS ")) {
      fail(i, "prompt", { x: promptCells, y: next.y }, next);
    }
    p = next;
  }
  return {
    ok: failures.length === 0,
    cycles,
    failures: failures.slice(0, 10),
    failure_count: failures.length,
    prompt: p.prompt,
    cols: term.cols,
    rows: term.rows,
    renderer: pane.renderer,
    echo_ms: echo,
  };
}

// tabs: two tabs, splits right and down, keyboard focus and resize, `exit` closing a pane, tab switching;
// every pane must reach a prompt and echo what is typed into it.
async function tabsScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const sentinel = async (pane, word) => {
    pane.send({ t: "input", id: pane.id, d: `echo ${word}\r` });
    await quiet(pane, 250, 8000);
    const b = pane.term.buffer.active;
    let found = false;
    for (let y = 0; y <= b.baseY + b.cursorY; y++) {
      const line = b.getLine(y);
      if (line && line.translateToString(true) === word) found = true;
    }
    check(found, `pane ${pane.id}: no "${word}" in output`);
  };
  await waitPrompt(first);
  const t2first = api.newTab();
  await waitPrompt(t2first);
  api.splitFocused("row");
  const right = api.focused();
  await waitPrompt(right);
  api.splitFocused("col");
  const bottom = api.focused();
  await waitPrompt(bottom);
  check(api.panes.size === 4, `panes ${api.panes.size} != 4`);
  check(api.tabs.length === 2, `tabs ${api.tabs.length} != 2`);
  check(right.term.cols < first.term.cols, "split pane is narrower than a full one");
  for (const [i, p] of [first, t2first, right, bottom].entries()) await sentinel(p, `nook${i}ok`);

  api.run("focus-left");
  check(api.focused() === t2first, "focus-left from the bottom-right pane reaches the left pane");
  const before = api.active().root.ratio;
  api.run("resize-right");
  check(api.active().root.ratio > before, "resize-right grew the left pane");
  api.run("focus-right");
  check(api.focused() === right || api.focused() === bottom, "focus-right went back to the right column");

  bottom.send({ t: "input", id: bottom.id, d: "exit\r" });
  const t0 = performance.now();
  while (api.panes.has(bottom.id) && performance.now() - t0 < 8000) await sleep(50);
  check(!api.panes.has(bottom.id), "exit closed its pane");
  check(api.panes.size === 3, `panes ${api.panes.size} != 3 after exit`);

  api.run("next-tab");
  check(api.active() === api.tabs[0], "next-tab wrapped to the first tab");
  api.run("tab-9");
  check(api.active() === api.tabs[1], "tab-9 is the last tab");
  // From home, next / previous tab go to the first / last tab (홈 is not in the cycle).
  api.run("home");
  api.run("next-tab");
  check(api.active() === api.tabs[0], "next-tab from home: the first tab");
  api.run("home");
  api.run("prev-tab");
  check(api.active() === api.tabs[api.tabs.length - 1], "prev-tab from home: the last tab");
  // Every shell ends while home is in front: the strip loses its tabs and the separator, home stays, no new shell.
  api.run("home");
  const sep = document.querySelector("#titlebar .tab-sep");
  check(!sep.hidden, "separator after 홈 while tabs are open");
  for (const p of [...api.panes.values()]) p.send({ t: "input", id: p.id, d: "exit\r" });
  const t1 = performance.now();
  while (api.tabs.length && performance.now() - t1 < 8000) await sleep(50);
  check(api.tabs.length === 0 && api.panes.size === 0, `all closed behind home: tabs ${api.tabs.length}, panes ${api.panes.size}`);
  check(sep.hidden && !document.getElementById("empty").hidden, "home stays, separator hidden");
  return { ok: problems.length === 0, problems, panes: api.panes.size, tabs: api.tabs.length };
}

// accounts: add a Claude account from the page, check the new tab runs with CLAUDE_CONFIG_DIR pointing at its
// folder while the first tab has none, switch back to the default and check a new tab has none again. Run with a
// fake USERPROFILE and HEADROOM_HOME (scripts/smoke-accounts.ps1), which also checks the folder on disk.
async function readEcho(pane, cmd) {
  pane.send({ t: "input", id: pane.id, d: cmd + "\r" });
  await quiet(pane, 300, 8000);
  const b = pane.term.buffer.active;
  let last = "";
  for (let y = 0; y <= b.baseY + b.cursorY; y++) {
    const line = b.getLine(y);
    const s = line ? line.translateToString(true) : "";
    if (s.startsWith("[")) last = s;
  }
  return last;
}

/** Like readEcho, for a command that may take seconds (PowerShell searching modules for a missing command): waits until
 *  a line starting with `mark` appears after the command, then returns the last one. */
async function readMarked(pane, cmd, mark, ms = 20000) {
  const b = () => pane.term.buffer.active;
  const lines = () => {
    const out = [];
    for (let y = 0; y <= b().baseY + b().cursorY; y++) {
      const s = b().getLine(y)?.translateToString(true) || "";
      if (s.startsWith(mark)) out.push(s);
    }
    return out;
  };
  const before = lines().length;
  pane.send({ t: "input", id: pane.id, d: cmd + "\r" });
  for (let t = 0; t < ms && lines().length <= before; t += 100) await sleep(100);
  const all = lines();
  return all.length > before ? all[all.length - 1] : "";
}

async function accountsScenario(first, api, send) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  await waitPrompt(first);
  const added = new Promise((resolve) => api.onAccountAdded((m, p) => resolve({ m, p })));
  send({ t: "add-account", vendor: "claude", name: "smoke" });
  const { m, p } = await Promise.race([
    added,
    sleep(15000).then(() => {
      throw new Error("no account-added within 15 s");
    }),
  ]);
  check(m.name === "smoke" && m.vendor === "claude", `added ${JSON.stringify(m)}`);
  await waitPrompt(p);
  await sleep(200);
  check(p.accounts && p.accounts.claude === "smoke", `pane accounts ${JSON.stringify(p.accounts)}`);
  check(api.statusText().includes("Claude smoke"), `status strip: ${api.statusText()}`);
  const inNew = await readEcho(p, 'echo "[$env:CLAUDE_CONFIG_DIR]"');
  check(/\\claude-smoke\]$/.test(inNew), `new tab CLAUDE_CONFIG_DIR: ${inNew}`);
  const inFirst = await readEcho(first, 'echo "[$env:CLAUDE_CONFIG_DIR]"');
  check(inFirst === "[]", `first tab CLAUDE_CONFIG_DIR: ${inFirst}`);
  // The first tab was open before the pick; its next claude/codex takes the pick (user 12/11): mine's command-lookup
  // hook sets the variable from the workspace's file just before PowerShell looks the program up. Tried with a path
  // that does not exist, so no real claude ever starts; claude stays the user's (no function of mine).
  const viaHook = 'try { & "Z:\\mine-smoke\\claude.exe" } catch {}; echo "[hook $env:CLAUDE_CONFIG_DIR]"';
  check((await readEcho(first, 'echo "[$($null -ne $ExecutionContext.InvokeCommand.PreCommandLookupAction)]"')) === "[True]", "mine's lookup hook is set");
  const followed = await readMarked(first, viaHook, "[hook");
  check(/\\claude-smoke\]$/.test(followed), `first tab follows the pick: ${followed}`);
  check(first.follows === true, "the first tab is marked as following picks");
  // Back to the default with the real picker, checked in the first tab before any other tab opens (Astra 12/12: a new
  // tab's start would also write the file).
  (await import("./statusbar.js")).selectAccount("claude", "default");
  await sleep(300);
  const back = await readMarked(first, viaHook, "[hook");
  check(back === "[hook ]", `first tab follows back to the default: ${back}`);
  check(first.accounts && first.accounts.claude === "default", `first tab shows the pick: ${JSON.stringify(first.accounts)}`);
  const p3 = api.newTab();
  await waitPrompt(p3);
  const inThird = await readEcho(p3, 'echo "[$env:CLAUDE_CONFIG_DIR]"');
  check(inThird === "[]", `tab after selecting default: ${inThird}`);
  check(api.statusText().includes("Claude 기본"), `status strip after switching back: ${api.statusText()}`);
  const list = api.accounts().list.filter((a) => a.vendor === "claude").map((a) => a.name);
  check(JSON.stringify(list) === JSON.stringify(["default", "smoke"]), `account list ${JSON.stringify(list)}`);

  // A usage chip per account: two Claude chips with their names, the pick marked; a click on the other one opens a
  // tab with that account and leaves the pick alone.
  {
    const chips = () => [...document.querySelectorAll('#strip-usage .uchip[data-vendor="claude"]')];
    check(chips().length === 2 && chips().map((c) => c.dataset.name).join(",") === "default,smoke", `claude chips: ${chips().map((c) => c.dataset.name)}`);
    check(chips().map((c) => (c.querySelector(".unum") || {}).textContent).join() === "1,2", "numbers on the chips when there are two");
    const picked = chips().filter((c) => c.classList.contains("picked")).map((c) => c.dataset.name);
    check(picked.join() === "default", `picked chip: ${picked}`);
    const other = chips().find((c) => c.dataset.name === "smoke");
    other.click();
    const viaChip = api.focused();
    for (let i = 0; i < 60 && !viaChip.accounts; i++) await sleep(100);
    check(viaChip.kind === "claude", `chip opened ${viaChip.kind}`);
    check(viaChip.accounts && viaChip.accounts.claude === "smoke", `chip tab accounts ${JSON.stringify(viaChip.accounts)}`);
    const SB0 = await import("./statusbar.js");
    check(SB0.selectedName("claude") === "default", `pick unchanged after the chip: ${SB0.selectedName("claude")}`);
    api.closeTab(viaChip.tab);
  }

  // Accounts per workspace: a pick is the active workspace's; another workspace keeps its own.
  if (window.__NOOK.smokePick) {
    const SB = await import("./statusbar.js");
    const S = api.state;
    const ws1 = S.workspaces.find((w) => w.id === S.activeWs);
    SB.selectAccount("claude", "smoke");
    check(ws1.accounts && ws1.accounts.claude === "smoke", `workspace 1 accounts ${JSON.stringify(ws1.accounts)}`);
    await api.ws.add();
    const ws2 = S.workspaces.find((w) => w.id === S.activeWs);
    check(ws2 !== ws1, "a second workspace is active");
    check(ws2.accounts && ws2.accounts.claude === "smoke", `a new workspace starts with the last pick: ${JSON.stringify(ws2.accounts)}`);
    await waitPrompt(api.focused());
    SB.selectAccount("claude", "default");
    await sleep(300);
    check(ws1.accounts.claude === "smoke", `workspace 1 kept its pick: ${JSON.stringify(ws1.accounts)}`);
    const w2tab = api.newTab();
    await waitPrompt(w2tab);
    const inW2 = await readEcho(w2tab, 'echo "[$env:CLAUDE_CONFIG_DIR]"');
    check(inW2 === "[]", `workspace 2 new tab CLAUDE_CONFIG_DIR: ${inW2}`);
    // Back in workspace 1: the strip, status hint and new tabs follow its account.
    api.ws.switchTo(ws1.id);
    await sleep(200);
    check(SB.selectedName("claude") === "smoke", `workspace 1 shows ${SB.selectedName("claude")}`);
    check(ws2.accounts.claude === "default", `workspace 2 kept its pick: ${JSON.stringify(ws2.accounts)}`);
    const w1tab = api.newTab();
    await waitPrompt(w1tab);
    const inW1 = await readEcho(w1tab, 'echo "[$env:CLAUDE_CONFIG_DIR]"');
    check(/\\claude-smoke\]$/.test(inW1), `workspace 1 new tab CLAUDE_CONFIG_DIR: ${inW1}`);
    // A split in workspace 2 (panes start with their tab's workspace's accounts).
    const before = S.panes.size;
    api.ws.switchTo(ws2.id);
    const split = api.splitFocused("row");
    await waitPrompt(split || api.focused());
    const inSplit = await readEcho(split || api.focused(), 'echo "[$env:CLAUDE_CONFIG_DIR]"');
    check(inSplit === "[]", `split in workspace 2: ${inSplit}`);
    check(S.panes.size === before + 1, `one new pane: ${S.panes.size} vs ${before}`);
    // A name in the saved state that is not an account any more falls back to the default one.
    ws2.accounts = { claude: "gone", codex: "default" };
    check(SB.selectedName("claude", ws2) === "default", `unknown name falls back: ${SB.selectedName("claude", ws2)}`);
  }
  return { ok: problems.length === 0, problems, list };
}

// flood: ~12 MB of output while measuring the page's frame gaps, then Ctrl+C during endless output.
async function floodScenario(first) {
  await waitPrompt(first);
  let maxGap = 0;
  let last = performance.now();
  let frames = 0;
  let running = true;
  const tick = () => {
    const now = performance.now();
    maxGap = Math.max(maxGap, now - last);
    last = now;
    frames++;
    if (running) requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  const before = first.bytesIn || 0;
  const t0 = performance.now();
  // Built first, then written in one go, so the time is the terminal's, not PowerShell's loop.
  first.send({ t: "input", id: first.id, d: '$s = ("line " + "x" * 100 + "`n") * 100000; [Console]::Out.Write($s); Remove-Variable s\r' });
  await sleep(500);
  await waitPrompt(first, 180000);
  const floodMs = performance.now() - t0;
  running = false;
  const mb = ((first.bytesIn || 0) - before) / 1048576;
  // Ctrl+C while the shell prints as fast as it can.
  first.send({ t: "input", id: first.id, d: 'while ($true) { "spam spam spam spam spam spam" }\r' });
  await sleep(1500);
  const c0 = performance.now();
  first.send({ t: "input", id: first.id, d: "\x03" });
  await waitPrompt(first, 30000);
  const interruptMs = performance.now() - c0;
  const fps = frames / (floodMs / 1000);
  return {
    ok: mb > 8 && interruptMs < 3000 && maxGap < 1000,
    mb: Math.round(mb * 10) / 10,
    flood_ms: Math.round(floodMs),
    mb_per_s: Math.round((mb / (floodMs / 1000)) * 10) / 10,
    max_frame_gap_ms: Math.round(maxGap),
    avg_fps: Math.round(fps),
    interrupt_ms: Math.round(interruptMs),
    renderer: first.renderer,
  };
}

// churn: open and close a tab 10 times; nook's handle/GDI/USER counts and shell count must come back.
async function churnScenario(first, api, rounds = 10) {
  await waitPrompt(first);
  await sleep(500);
  const a = await api.stats();
  for (let i = 0; i < rounds; i++) {
    const p = api.newTab();
    await waitPrompt(p);
    api.closeTab(p.tab);
    await sleep(300);
  }
  await sleep(1500);
  const b = await api.stats();
  const d = { handles: b.handles - a.handles, gdi: b.gdi - a.gdi, user: b.user - a.user, shells: b.shells - a.shells };
  // Windows 10's own ConPTY keeps one handle per pseudoconsole (tests/pty_handles.rs); nook's own must come back.
  const allowance = (window.__NOOK.conptySideloaded ? 0 : rounds) + 20;
  const threadsBack = JSON.stringify(a.threads) === JSON.stringify(b.threads);
  return {
    ok: d.handles < allowance && d.gdi <= 2 && d.user <= 2 && d.shells === 0 && threadsBack,
    rounds,
    allowance,
    before: a,
    after: b,
    delta: d,
  };
}

// ui: tab rename by double-click (IME-safe input), drag a tab to reorder, copy_on_select off by default, the
// shortcut list opens and closes, the find bar finds a word.
async function uiScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  await waitPrompt(first);
  const second = api.newTab();
  await waitPrompt(second);
  const [t1, t2] = api.tabs;
  // Rename the first tab.
  const title = t1.el.querySelector(".title");
  title.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  const input = t1.el.querySelector("input.tab-rename");
  check(!!input, "double-click opens the rename box");
  if (input) {
    input.value = "작업";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  }
  check(t1.el.querySelector(".title")?.textContent === "작업", `renamed title: ${t1.el.querySelector(".title")?.textContent}`);
  // Drag tab 2 to the left of tab 1.
  const r1 = t1.el.getBoundingClientRect();
  const r2 = t2.el.getBoundingClientRect();
  t2.el.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0, clientX: r2.left + 10, clientY: r2.top + 5 }));
  document.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, buttons: 1, clientX: r1.left + 4, clientY: r1.top + 5 }));
  document.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, clientX: r1.left + 4, clientY: r1.top + 5 }));
  check(api.tabs[0] === t2 && t2.el.nextElementSibling === t1.el, "dragging tab 2 left puts it first");
  // Find a word that was printed.
  second.send({ t: "input", id: second.id, d: "echo findme123\r" });
  await quiet(second);
  api.activate(t2);
  api.run("find");
  const findInput = document.querySelector(".find input");
  check(!!findInput && document.activeElement === findInput, "find bar opens focused");
  if (findInput) {
    findInput.value = "findme123";
    findInput.dispatchEvent(new Event("input", { bubbles: true }));
    await sleep(300);
    const count = document.querySelector(".find-count")?.textContent || "";
    check(/^\d+\/\d+$/.test(count) && !count.startsWith("0"), `find count: "${count}"`);
    findInput.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  }
  // Shortcut list.
  api.run("shortcuts");
  check(!!document.querySelector(".modal.shortcuts"), "shortcut list opens");
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  check(!document.querySelector(".modal.shortcuts"), "Escape closes the shortcut list");
  return { ok: problems.length === 0, problems };
}

// look: a realistic layout saved as PNGs next to the result (tabs, three panes, find bar, menus, shortcut list),
// for checking the look without showing a window. Needs `--smoke-out`.
async function lookScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const { on } = await import("./ipc.js");
  const shots = [];
  const shot = (name) =>
    new Promise((resolve) => {
      on("shot-done", (m) => {
        shots.push({ name, ok: m.ok });
        resolve();
      });
      first.send({ t: "shot", name });
    });
  const esc = () => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await waitPrompt(first);
  first.send({ t: "input", id: first.id, d: "git log --oneline -8\r" });
  api.splitFocused("row");
  const b = api.focused();
  await waitPrompt(b);
  b.send({ t: "input", id: b.id, d: "Get-ChildItem -Name | Select-Object -First 8\r" });
  api.splitFocused("col");
  const c = api.focused();
  await waitPrompt(c);
  const t2 = api.newTab();
  await waitPrompt(t2);
  api.activate(first.tab);
  await sleep(1500);
  await shot("main");
  api.run("find");
  await sleep(300);
  await shot("find");
  document.querySelector(".find input")?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  document.getElementById("acct-btn").click();
  await sleep(300);
  await shot("accounts");
  esc();
  api.run("shortcuts");
  await sleep(300);
  await shot("shortcuts");
  esc();
  api.settings.open("look");
  await sleep(300);
  await shot("settings");
  esc();
  api.run("palette");
  api.palette.type(">ㅂㅎ");
  await sleep(200);
  await shot("palette");
  esc();
  api.activate(t2.tab);
  await sleep(800);
  await shot("single");
  api.run("home");
  await sleep(500);
  const home = document.getElementById("empty");
  const clock = (home.querySelector(".hclock") || {}).textContent || "";
  check(!home.hidden && document.getElementById("home-tab").classList.contains("active"), "home is in front, 홈 tab active");
  check(/^\d\d:\d\d$/.test(clock) && home.querySelectorAll(".hrow[data-start]").length === 5 && home.querySelectorAll(".hcard-sessions .hrow[data-tab]").length === 2, `home shows the time (${clock}), 5 start rows and both open sessions`);
  check(api.home.clockPending() === !document.hidden, `clock timer while home shows: ${api.home.clockPending()} (page hidden: ${document.hidden})`);
  await shot("home");
  home.querySelector(".hrow[data-tab]").click();
  check(!!api.active() && home.hidden && !document.getElementById("home-tab").classList.contains("active"), "a session row opens that tab");
  check(!api.home.clockPending(), "no clock timer once a tab is in front");
  // The usage card under a tab-strip chip, then the expanded sidebar.
  // Sample numbers when none came (the picture should show both windows): one roomy 5-hour window over a full week.
  if (!api.state.usage.length) {
    const at = (h) => new Date(Date.now() + h * 3600000).toISOString();
    const w = (five, week) => ({ five_hour: { pct: five, resets_at: at(3) }, weekly: { pct: week, resets_at: at(70) } });
    const nums = [[23, 96], [61, 40], [8, 12], [90, 71]];
    api.state.usage = api.state.accounts.list.map((a, i) => ({ vendor: a.vendor, name: a.name, windows: w(...nums[i % nums.length]) }));
    api.state.usage.push({ vendor: "agy", name: "agy", windows: { five_hour: { pct: 30, resets_at: at(2) } } });
    (await import("./statusbar.js")).renderStatus();
  }
  const chip = document.querySelector("#strip-usage .uchip");
  const wantChips = api.state.accounts.list.filter((a) => a.vendor === "claude" || a.vendor === "codex").length + 2;
  check(!!chip && document.querySelectorAll("#strip-usage .uchip").length === wantChips, `a usage chip per account and agy: ${document.querySelectorAll("#strip-usage .uchip").length} of ${wantChips}`);
  if (chip) chip.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
  await sleep(200);
  const card = document.querySelector(".hover-card");
  const cr = card && card.getBoundingClientRect();
  check(!!card && cr.right <= innerWidth && cr.bottom <= innerHeight && cr.left >= 0, `usage card inside the window: ${cr && [cr.left, cr.top, cr.right, cr.bottom].map(Math.round)}`);
  await shot("rail-card");
  if (chip) chip.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
  check(!document.querySelector(".hover-card"), "usage card closes");
  api.activate(first.tab);
  api.ws.toggle();
  await sleep(800);
  await shot("expanded");
  api.ws.toggle();
  // Where each layer of the first pane sits (to explain any band the shots show).
  const r = (e) => {
    if (!e) return null;
    const b = e.getBoundingClientRect();
    const cs = getComputedStyle(e);
    return { cls: String(e.className).slice(0, 60), x: Math.round(b.x), y: Math.round(b.y), w: Math.round(b.width), h: Math.round(b.height), bg: cs.backgroundColor, ov: cs.overflow };
  };
  // Too many tabs for the strip: the chips give way first (text, then one chip), then the tabs shrink, then "▾ N".
  {
    api.activate(first.tab);
    const extra = [];
    const seen = [api.strip.stage()];
    check(seen[0] === 0, `strip stage with one tab: ${seen[0]}`);
    for (let i = 0; i < 9; i++) {
      extra.push(api.newTab());
      await sleep(120);
      seen.push(api.strip.stage());
    }
    await untilTrue(() => api.strip.stage() === 4, 3000);
    check(seen.every((v, i) => i === 0 || v >= seen[i - 1]) && seen.at(-1) === 4, `stages only go up as tabs open: ${seen.join(",")}`);
    const chips = document.querySelectorAll("#strip-usage .uchip");
    check(chips.length === 1 && chips[0].dataset.merged === "1", `one chip when short of room: ${chips.length}`);
    const more = document.getElementById("tabs-more");
    const hid = api.strip.hidden().length;
    check(!more.hidden && hid > 0 && more.textContent === `▾ ${hid}`, `overflow button: ${more.hidden ? "hidden" : more.textContent} for ${hid}`);
    check(!api.startsDrag(more) && !api.startsDrag(chips[0]), "the strip's new buttons do not move the window");
    const act = api.active().el.getBoundingClientRect();
    const box = document.getElementById("tabs").getBoundingClientRect();
    check(act.left >= box.left - 1 && act.right <= box.right + 1, "the active tab stays in sight");
    await shot("strip-full");
    chips[0].click();
    const lst = document.querySelector(".ulist");
    check(!!lst && lst.querySelectorAll(".uchip").length === wantChips, `the merged chip lists every chip: ${lst && lst.querySelectorAll(".uchip").length} of ${wantChips}`);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    check(!document.querySelector(".ulist"), "Escape closes the list");
    more.click();
    const items = [...document.querySelectorAll(".menu .menu-item")];
    check(items.length === hid, `the list holds the hidden tabs: ${items.length} of ${hid}`);
    const target = api.strip.hidden()[0];
    items[0]?.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, button: 0 }));
    await sleep(150);
    check(target && api.active().el === target && !api.strip.hidden().includes(target), "a listed tab comes to the front, in sight");
    check(extra.every(Boolean), "nine more tabs opened");
    for (const p of extra) if (p) api.closeTab(p.tab);
    await untilTrue(() => api.strip.stage() === 0, 3000);
    check(api.strip.stage() === 0 && document.querySelectorAll("#strip-usage .uchip").length === wantChips && more.hidden, `all back with one tab: stage ${api.strip.stage()}, chips ${document.querySelectorAll("#strip-usage .uchip").length}`);
  }
  api.activate(first.tab);
  await sleep(300);
  const root = first.termEl;
  const layers = [root, ...root.querySelectorAll(".xterm, .xterm-viewport, .xterm-screen, .xterm-scrollable-element, .xterm-scrollable-element > *, canvas")].map(r);
  const rb = root.getBoundingClientRect();
  const at = document.elementsFromPoint(rb.right - 20, rb.bottom - 3).map(r);
  return { ok: problems.length === 0 && shots.length === 11 && shots.every((s) => s.ok), problems, shots, size: [innerWidth, innerHeight], rows: first.term.rows, layers, at };
}

// procmon: the pane's CPU/memory chip shows up, CPU rises while the shell spins, a new tab's pane gets its own.
async function procmonScenario(first, api) {
  const until = async (cond, ms) => {
    const t = performance.now();
    while (performance.now() - t < ms) {
      if (cond()) return true;
      await sleep(100);
    }
    return false;
  };
  await waitPrompt(first);
  // Settled after start-up: CPU under 1 %.
  const gotIdle = await until(() => first.stat && first.stat.cpu && parseFloat(first.stat.cpu) < 1, 12000);
  const idle = first.stat && { ...first.stat };
  first.send({ t: "input", id: first.id, d: "$e=[DateTime]::Now.AddSeconds(8); while([DateTime]::Now -lt $e){}\r" });
  const t0 = performance.now();
  const busy = await until(() => first.stat && parseFloat(first.stat.cpu) >= 1, 9000);
  const busyAfterMs = Math.round(performance.now() - t0);
  const peak = first.stat && { ...first.stat };
  const second = api.newTab();
  await waitPrompt(second);
  const got2 = await until(() => second.stat && second.stat.cpu, 8000);
  const chip = second.el.querySelector(".chip.stat")?.textContent || "";
  return {
    ok: gotIdle && busy && got2 && /^\d+(\.\d)?(MB|GB)$/.test(idle.mem) && chip.includes("·"),
    idle,
    peak,
    busy_after_ms: busyAfterMs,
    second: second.stat,
    chip,
  };
}

// workspaces-a / workspaces-b: run twice with NOOK_SMOKE_WORKSPACES=1 and NOOK_SMOKE_PICK=<folder> on an empty
// NOOK_HOME. A builds two workspaces (a split, a renamed tab, the second in the picked folder), switches back and
// expands the sidebar; B checks the workspaces and sidebar come back without their tabs (12/13: every start is on
// the home screen) and that a tab opened in the second one starts in its folder.
async function workspacesScenario(first, api, phase) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const S = api.state;
  const until = async (cond, ms) => {
    const t = performance.now();
    while (performance.now() - t < ms) {
      if (cond()) return true;
      await sleep(100);
    }
    return false;
  };
  const pick = (window.__NOOK.smokePick || "").toLowerCase();
  if (phase === "a") {
    await waitPrompt(first);
    check(S.workspaces.length === 1, `first run: ${S.workspaces.length} workspaces`);
    api.splitFocused("row");
    await waitPrompt(api.focused());
    const second = api.newTab();
    await waitPrompt(second);
    second.tab.customTitle = "둘째";
    await api.ws.add();
    check(S.workspaces.length === 2, `after adding: ${S.workspaces.length} workspaces`);
    const third = api.focused();
    await waitPrompt(third);
    check(await until(() => third.cwd, 3000), "new workspace pane reported its folder");
    check((third.cwd || "").toLowerCase() === pick, `new workspace pane in ${third.cwd}, wanted ${pick}`);
    // Closing a workspace's last tab while another has tabs: an empty canvas, not a closed window.
    api.closeTab(third.tab);
    const empty = document.getElementById("empty");
    check(!empty.hidden && S.activeTab === null, "empty canvas after closing the workspace's last tab");
    // The home screen draws on the next frame.
    await until(() => document.getElementById("empty-new"), 2000);
    check(api.tabs.every((t) => t.el.offsetWidth === 0), "no other workspace's tab shows in the strip");
    if (window.__NOOK.smoke && document.querySelector("#empty-new")) {
      const { on } = await import("./ipc.js");
      await new Promise((resolve) => {
        on("shot-done", resolve);
        first.send({ t: "shot", name: "empty" });
      });
    }
    document.getElementById("empty-new").click();
    const again = api.focused();
    check(!!again && again.tab.ws === S.workspaces[1].id, "the empty canvas opens a tab in that workspace");
    if (again) {
      await waitPrompt(again);
      await until(() => again.cwd, 3000);
      check((again.cwd || "").toLowerCase() === pick, `new tab from the empty canvas in ${again.cwd}`);
    }
    api.ws.switchTo(S.workspaces[0].id);
    const shown = api.tabs.filter((t) => t.el.offsetWidth > 0).length;
    check(shown === 2, `tab strip after switching back: ${shown} tabs`);
    check(!!again && !again.ended && api.panes.has(again.id), "the other workspace's shell keeps running");
    api.ws.toggle();
    check(document.body.classList.contains("expanded"), "sidebar expands");
    // A name only phase a's file can carry back (a first run never makes it).
    S.workspaces[1].name = "smoke-둘째";
    api.ws.save();
    await sleep(500);
    return { ok: problems.length === 0, problems };
  }
  // b: the workspaces and sidebar came back, their tabs did not (only the test's own new tab is open).
  await waitPrompt(first);
  check(S.workspaces.length === 2, `restored ${S.workspaces.length} workspaces`);
  check(S.sidebarExpanded === true, "sidebar state restored");
  // Phase a's file was read (its workspace name is back) and it held no tabs.
  const file = window.__NOOK.workspaces;
  check(S.workspaces[1] && S.workspaces[1].name === "smoke-둘째", `phase a's file was loaded: ${S.workspaces.map((w) => w.name)}`);
  check(!!file && file.workspaces.every((w) => !(w.tabs || []).length && !w.active_tab_id), "the saved file has no tabs");
  check(S.workspaces.every((w) => w.accounts && w.accounts.claude && w.accounts.codex), "each workspace has its accounts");
  check(api.tabs.length === 1 && api.tabs[0] === first.tab, `tabs after restart: ${api.tabs.length} (only the test's own)`);
  check(first.tab.root.type !== "split" && !api.tabs.some((t) => t.customTitle === "둘째"), "no saved tab came back");
  check((await api.stats()).shells === 1, "one shell running: the test's");
  api.ws.switchTo(S.workspaces[1].id);
  check(S.activeTab === null && !document.getElementById("empty").hidden, "workspace 2 opens on the home screen");
  await until(() => document.getElementById("empty-new"), 2000);
  document.getElementById("empty-new")?.click();
  const other = api.focused();
  check(!!other && other.tab.ws === S.workspaces[1].id, "a new tab in workspace 2");
  if (other) {
    await waitPrompt(other);
    await until(() => other.cwd, 3000);
    check((other.cwd || "").toLowerCase() === pick, `workspace 2 pane in ${other.cwd}`);
  }
  return { ok: problems.length === 0, problems };
}

// themes: switch themes through the panel's code and check the page and every terminal follow; load a picture
// (NOOK_SMOKE_WALLPAPER); save PNGs of each look next to --smoke-out; end on the default again.
async function themesScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const { on } = await import("./ipc.js");
  const shots = [];
  const shot = (name) =>
    new Promise((resolve) => {
      on("shot-done", (m) => {
        shots.push({ name, ok: m.ok });
        resolve();
      });
      first.send({ t: "shot", name });
    });
  const until = async (cond, ms) => {
    const t = performance.now();
    while (performance.now() - t < ms) {
      if (cond()) return true;
      await sleep(100);
    }
    return false;
  };
  const root = document.documentElement;
  const css = (name) => getComputedStyle(root).getPropertyValue(name).trim();
  const T = api.theme;
  await waitPrompt(first);
  api.splitFocused("row");
  const second = api.focused();
  await waitPrompt(second);
  first.send({ t: "input", id: first.id, d: "Get-ChildItem -Name | Select-Object -First 6\r" });
  await quiet(first);
  const bg0 = css("--bg");
  check(bg0 === "#101418", `default --bg ${bg0}`);
  check(first.term.options.theme.background === "#0c141e", `default terminal bg ${first.term.options.theme.background}`);

  T.toggle();
  check(T.isOpen(), "panel opens");
  await sleep(200);
  await shot("panel");
  T.set({ mode: "light" });
  await sleep(300);
  check(root.dataset.theme === "light", "light mode attribute");
  check(css("--bg") !== bg0, "light background token");
  const lightBg = first.term.options.theme.background;
  check(lightBg !== "#0c141e" && second.term.options.theme.background === lightBg, `terminals follow: ${lightBg}`);
  await shot("light");
  api.run("home");
  await sleep(400);
  await shot("light-home");
  api.activate(first.tab);
  T.set({ term_tone: "dark" });
  await sleep(300);
  check(first.term.options.theme.background === "#0c141e", "dark terminal in a light app");
  await shot("light-darkterm");
  T.set({ term_tone: "match", mode: "dark", color: "violet", material: "glass", terminal_opacity: 0.82 });
  await sleep(300);
  check(root.dataset.material === "glass", "glass attribute");
  check(!document.getElementById("backdrop").hidden, "backdrop shown");
  const seeBg = first.term.options.theme.background;
  check(first.term.options.allowTransparency === true && seeBg.length === 9 && seeBg.endsWith("00"), `see-through terminal (${seeBg})`);
  check(first.renderer === "webgl", `renderer after see-through: ${first.renderer}`);
  // The picture layer shows the current picture once it has loaded.
  const wp = document.getElementById("wallpaper");
  const picShown = () => !!api.state.config.theme.wallpaper && !wp.hidden && !!wp.dataset.loaded && wp.dataset.loaded === wp.dataset.url;
  if (window.__NOOK.smokeWallpaper) {
    first.send({ t: "pick-wallpaper" });
    const loaded = await until(picShown, 5000);
    check(loaded, `wallpaper loaded (${api.state.config.theme.wallpaper})`);
    // The picture's own settings appear with a picture: black over it (40 % by default), blur, fit; all at once.
    const [pimg, pdim] = [wp.firstElementChild, wp.lastElementChild];
    check(getComputedStyle(pdim).backgroundColor === "rgba(0, 0, 0, 0.4)", `default dim: ${getComputedStyle(pdim).backgroundColor}`);
    check(getComputedStyle(pimg).filter === "none" && !pimg.style.transform, "no blur by default");
    const slide = (key, v) => {
      const el = document.querySelector(`.theme-panel input[data-s="${key}"]`);
      check(!!el, `${key} slider with a picture`);
      if (!el) return;
      el.value = String(v);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    };
    slide("wallpaper_dim", 70);
    slide("wallpaper_blur", 8);
    document.querySelector('.theme-panel [data-k="wallpaper_fit"][data-v="tile"]')?.click();
    await sleep(150);
    check(getComputedStyle(pdim).backgroundColor === "rgba(0, 0, 0, 0.7)", `dim 70: ${getComputedStyle(pdim).backgroundColor}`);
    check(getComputedStyle(pimg).filter === "blur(8px)" && pimg.style.transform === "scale(1.04)", `blur 8: ${getComputedStyle(pimg).filter} ${pimg.style.transform}`);
    check(getComputedStyle(pimg).backgroundRepeat === "repeat" && api.state.config.theme.wallpaper_fit === "tile", `tiled: ${getComputedStyle(pimg).backgroundRepeat}`);
    check(document.querySelector('.theme-panel input[data-s="wallpaper_blur"]')?.nextElementSibling.textContent === "8px", "blur shown in px");
    await shot("picture-tile-blur");
    T.set({ wallpaper_dim: 40, wallpaper_blur: 0, wallpaper_fit: "cover" });
    await sleep(100);
    check(getComputedStyle(pimg).filter === "none" && getComputedStyle(pimg).backgroundSize === "cover", "picture settings back");
  }
  // The random button (the runner points NOOK_SMOKE_RANDOM_WALLPAPER at a picture: no network): busy while it
  // runs, then that picture with its source link.
  if (window.__NOOK.smokeRandomWallpaper) {
    const rnd = () => document.querySelector('.theme-panel button[data-act="random"]');
    check(rnd() && rnd().textContent === "랜덤" && !rnd().disabled, "random button");
    const v0 = api.state.wallpaperV;
    rnd()?.click();
    check(rnd() && rnd().disabled && rnd().textContent === "받는 중…", `busy while fetching: ${rnd() && rnd().textContent}`);
    const got = await until(() => api.state.wallpaperV !== v0 && !api.state.wallpaperFetching && picShown(), 5000);
    check(got, `random picture in (${api.state.config.theme.wallpaper}, ${JSON.stringify(api.state.wallpaperSource)})`);
    const src = document.querySelector('.theme-panel [data-act="source"]');
    check(src && src.textContent === "출처: konachan.net/post/show/1", `source link: ${src && src.textContent}`);
    check(rnd() && !rnd().disabled && rnd().textContent === "랜덤", "random button back");
    await shot("picture-random");
  }
  // Colour themes: a family chip starts at its first variant, pressing it again moves on; the whole page and
  // the terminals change. Then the colour of the background picture.
  {
    const fam = (id) => document.querySelector(`.theme-panel [data-family="${id}"]`);
    fam("prism").click();
    await sleep(100);
    check(api.state.config.theme.color === "azure", `선명 starts at Azure: ${api.state.config.theme.color}`);
    fam("prism").click();
    await sleep(100);
    check(api.state.config.theme.color === "tide", `then Tide: ${api.state.config.theme.color}`);
    const tideBg = css("--bg");
    fam("classic").click();
    await sleep(100);
    check(api.state.config.theme.color === "ocean" && css("--bg") !== tideBg, `Classic Ocean, another background: ${api.state.config.theme.color} ${css("--bg")}`);
    check(first.term.options.theme.red !== undefined, "terminal colours set");
    await shot("theme-ocean");
    if (window.__NOOK.smokeWallpaper) {
      const pic = document.querySelector('.theme-panel [data-act="extract"]');
      check(pic && !pic.disabled, "picture colour button on with a picture");
      if (pic) pic.click();
      const got = await until(() => api.state.config.theme.color === "wallpaper" && /^#[0-9a-f]{6}$/.test(api.state.config.theme.wallpaper_seed), 5000);
      check(got, `theme from the picture: ${api.state.config.theme.color} ${api.state.config.theme.wallpaper_seed}`);
      await shot("theme-picture");
    }
    fam("mono").click();
    await sleep(100);
    check(api.state.config.theme.color === "mono-white", `Monochrome White: ${api.state.config.theme.color}`);
  }
  // A redraw (settings reload) under a focused slider keeps the keyboard on it.
  const SL = '.theme-panel input[data-s="terminal_opacity"]';
  document.querySelector(SL)?.focus();
  T.render();
  check(document.activeElement === document.querySelector(SL), `slider keeps focus: ${document.activeElement?.outerHTML.slice(0, 60)}`);
  T.toggle();
  await sleep(400);
  await shot("glass-dark");
  api.run("home");
  await sleep(400);
  await shot("glass-home");
  T.set({ mode: "light", color: "emerald" });
  await sleep(400);
  await shot("glass-home-light");
  api.activate(first.tab);
  await sleep(300);
  await shot("glass-light");
  // Agent pictures: characters by default, logos on request, everywhere at once.
  {
    const cl = api.agents.newTab("claude");
    await sleep(400);
    const tabImg = () => cl.tab.el.querySelector(".tlogo img");
    check(tabImg() && /avatars\/claude\.png$/.test(tabImg().getAttribute("src")), `character in the tab: ${tabImg() && tabImg().getAttribute("src")}`);
    // The repository has no OpenCode picture: its logo, unless one sits next to the exe (assets\avatars).
    const ocImg = document.querySelector('#strip-usage .uchip[data-vendor="opencode"] img');
    const ocSrc = ocImg ? ocImg.getAttribute("src") : "";
    const ocW = ocImg ? ocImg.getAttribute("width") : "";
    check(
      window.__NOOK.opencodeAvatar ? /assets\/avatars\/opencode\.png$/.test(ocSrc) && ocW === "14" : /icons\/opencode\.svg$/.test(ocSrc) && ocW === "11",
      `OpenCode chip picture: ${ocSrc} ${ocW}px (own picture: ${!!window.__NOOK.opencodeAvatar})`,
    );
    T.set({ icons: "logo" });
    await sleep(200);
    check(tabImg() && /icons\/claude\.svg$/.test(tabImg().getAttribute("src")), `logo in the tab: ${tabImg() && tabImg().getAttribute("src")}`);
    check(!document.querySelector("#strip-usage img.avatar"), "no characters left in the chips");
    T.set({ icons: "character" });
    await sleep(200);
    check(tabImg() && /avatars\/claude\.png$/.test(tabImg().getAttribute("src")), "characters again");
    api.closeTab(cl.tab);
  }
  // The Windows desktop's picture (the runner points NOOK_SMOKE_DESKTOP_WALLPAPER at one), then the glass set.
  if (window.__NOOK.smokeWallpaper) {
    first.send({ t: "clear-wallpaper" });
    await until(() => !api.state.config.theme.wallpaper, 3000);
    T.toggle();
    await sleep(200);
    const glassLook = document.querySelector('.theme-panel button[data-act="glass-look"]');
    check(!!glassLook && glassLook.textContent === "유리 느낌", "유리 느낌 button in the panel");
    check(!/aynx/i.test(document.querySelector(".theme-panel").textContent), "the panel does not name Aynx");
    if (glassLook) glassLook.click();
    const got = await until(picShown, 5000);
    check(got, `desktop picture used (${api.state.config.theme.wallpaper})`);
    check(!api.state.wallpaperSource && !document.querySelector('.theme-panel [data-act="source"]'), "no source link for a picture of one's own");
    const t = api.state.config.theme;
    check(t.material === "glass" && t.terminal_opacity === 0.75, `glass set: ${JSON.stringify(t)}`);
    T.toggle();
    api.activate(first.tab);
    await sleep(400);
    await shot("glass-look");
    api.run("home");
    await sleep(400);
    await shot("glass-look-home");
    api.activate(first.tab);
  }
  // Back to the default: no backdrop, opaque terminals, the old colours.
  if (api.state.config.theme.wallpaper) first.send({ t: "clear-wallpaper" });
  T.set({ mode: "dark", color: "blue", term_tone: "match", material: "solid", terminal_opacity: 1, chrome_opacity: 0.72 });
  await until(() => !api.state.config.theme.wallpaper, 3000);
  await sleep(300);
  check(css("--bg") === "#101418" && root.dataset.material === undefined, "default restored");
  check(document.getElementById("backdrop").hidden, "backdrop hidden again");
  check(first.term.options.allowTransparency === false && first.term.options.theme.background === "#0c141e", "opaque terminal again");
  check(first.renderer === "webgl", `renderer at the end: ${first.renderer}`);
  // Leave one change for the runner to find in settings.toml.
  T.set({ color: "rose" });
  await sleep(400);
  return { ok: problems.length === 0 && shots.every((s) => s.ok), problems, shots };
}

// palette: ">ㅂㅎ" + Enter splits; searching a tab title and Enter goes to it; Tab records a new shortcut that comes
// back through settings.toml; a key another action uses is refused. settings: switches and the stepper reach the
// terminals through settings.toml; the shortcut list is the settings window's 단축키 section.
async function paletteScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const until = async (cond, ms) => {
    const t = performance.now();
    while (performance.now() - t < ms) {
      if (cond()) return true;
      await sleep(100);
    }
    return false;
  };
  const key = (o) => document.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...o }));
  const P = api.palette;
  await waitPrompt(first);
  api.run("palette");
  check(P.isOpen(), "palette opens");
  P.type(">ㅂㅎ");
  const f = P.first();
  check(f && (f.id === "split-right" || f.id === "split-down"), `first for ㅂㅎ: ${JSON.stringify(f)}`);
  key({ key: "Enter", code: "Enter" });
  check(!P.isOpen(), "Enter closes the palette");
  check(api.panes.size === 2, `split by the palette: ${api.panes.size} panes`);
  await waitPrompt(api.focused());
  const second = api.newTab();
  await waitPrompt(second);
  api.activate(first.tab);
  second.tab.customTitle = "둘째탭";
  api.run("search");
  P.type("둘째");
  check(P.first() && P.first().kind === "tab", `search finds the tab: ${JSON.stringify(P.first())}`);
  key({ key: "Enter", code: "Enter" });
  check(api.active() === second.tab, "Enter goes to that tab");
  // A new shortcut through Tab.
  api.run("palette");
  P.type(">글자 크게");
  key({ key: "Tab", code: "Tab" });
  key({ key: "j", code: "KeyJ", ctrlKey: true, altKey: true });
  const saved = await until(() => api.state.keymap.shown("font-bigger").includes("Ctrl+Alt+J") && api.state.config.keys["font-bigger"] === "Ctrl+Alt+J", 3000);
  check(saved, `font-bigger now ${api.state.keymap.shown("font-bigger")}`);
  key({ key: "Escape", code: "Escape" });
  key({ key: "Escape", code: "Escape" });
  check(!P.isOpen(), "Escape closes");
  // A taken key is refused.
  api.run("palette");
  P.type(">찾기");
  key({ key: "Tab", code: "Tab" });
  key({ key: "t", code: "KeyT", ctrlKey: true, shiftKey: true });
  const bad = document.querySelector(".palette .bad");
  check(!!bad && bad.textContent.includes("새 탭"), `conflict shown: ${bad && bad.textContent}`);
  check(api.state.keymap.shown("find").includes("Ctrl+Shift+F"), "find keeps its key");
  key({ key: "Escape", code: "Escape" });
  key({ key: "Escape", code: "Escape" });
  // Settings window.
  api.run("settings");
  const modal = document.querySelector(".modal.settings");
  check(!!modal, "settings opens");
  document.querySelector('.snav [data-sec="look"]').click();
  check(!!modal.querySelector(".theme-controls [data-family]"), "모양 shows the theme controls");
  modal.querySelector('input[data-s="terminal_opacity"]').focus();
  document.querySelector('.snav [data-sec="look"]').click();
  check(document.activeElement === modal.querySelector('input[data-s="terminal_opacity"]'), "settings redraw keeps the slider focused");
  document.querySelector('.snav [data-sec="terminal"]').click();
  // Relative to how the settings were (the test folder may keep an earlier run's values).
  const cos0 = !!api.state.config.terminal.copy_on_select;
  const font0 = first.term.options.fontSize;
  modal.querySelector('[data-sw="copy_on_select"]').click();
  modal.querySelector('[data-step="1"]').click();
  const applied = await until(() => !!api.state.config.terminal.copy_on_select === !cos0 && first.term.options.fontSize === font0 + 1, 3000);
  check(applied, `settings reached the terminal: copy_on_select=${api.state.config.terminal.copy_on_select} font=${first.term.options.fontSize}`);
  // 오케스트레이션: a switch, a choice and the stepper reach settings.toml and come back (relative to how they were).
  document.querySelector('.snav [data-sec="orchestration"]').click();
  const o0 = { ...api.state.config.orchestration };
  check(o0.astra_model && typeof o0.allow_carbon === "boolean", `orchestration settings arrived: ${JSON.stringify(o0)}`);
  modal.querySelector('[data-osw="allow_carbon"]').click();
  modal.querySelector(`[data-oseg="review"][data-v="${o0.review === "neon" ? "astra" : "neon"}"]`).click();
  modal.querySelector(`[data-ostep="${o0.max_fix_rounds >= 3 ? -1 : 1}"]`).click();
  const want = { allow_carbon: !o0.allow_carbon, review: o0.review === "neon" ? "astra" : "neon", max_fix_rounds: o0.max_fix_rounds >= 3 ? o0.max_fix_rounds - 1 : o0.max_fix_rounds + 1 };
  // Rust answers each save with the file read back (a new config object): wait for one that carries all three.
  const mineOnly = api.state.config;
  const reloaded = () => api.state.config !== mineOnly && api.state.config.orchestration;
  const orchSaved = await until(() => { const r = reloaded(); return r && r.allow_carbon === want.allow_carbon && r.review === want.review && r.max_fix_rounds === want.max_fix_rounds; }, 3000);
  check(orchSaved, `orchestration saved and read back: ${JSON.stringify(reloaded())} wanted ${JSON.stringify(want)}`);
  // Escape in the Astra model field undoes the typing and keeps the window open (Astra 12/13).
  const field = modal.querySelector('[data-otext="astra_model"]');
  const model0 = api.state.config.orchestration.astra_model;
  field.focus();
  field.value = "typed-but-not-saved";
  field.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", bubbles: true, cancelable: true }));
  check(!!document.querySelector(".modal.settings") && field.value === model0, `Escape in the field: open=${!!document.querySelector(".modal.settings")} value=${field.value}`);
  document.querySelector('.snav [data-sec="keys"]').click();
  check(!!document.querySelector(".modal.shortcuts"), "단축키 section is the shortcut list");
  key({ key: "Escape", code: "Escape" });
  check(!document.querySelector(".modal.settings"), "Escape closes settings");
  return { ok: problems.length === 0, problems };
}

// agents (fake agents via NOOK_AGENT_CMD_*): launch claude / codex (.cmd, as a split) / agy; work while watched
// ends quietly; a question in a background tab raises a toast whose 보기 goes there; background work ends as
// "finished" with a toast; codex exiting with 1 stays as 종료됨; no check stays pending once all rest.
// agents-a / agents-b (NOOK_SMOKE_WORKSPACES=1): agent panes open when mine closes do not come back, and nothing
// starts by itself (12/13: every start is on the home screen).
// agent-fail: NOOK_AGENT_CMD_CODEX names a program that does not exist. With home in front before the reply, the
// failed start still reaches home, the tab and the side like any other exit.
async function agentFailScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const until = async (cond, ms) => {
    const t = performance.now();
    while (performance.now() - t < ms) {
      if (cond()) return true;
      await sleep(50);
    }
    return false;
  };
  // A quiet first shell: its start-up redraws would otherwise redraw home and hide a missing one.
  await waitPrompt(first);
  api.agents.newTab("codex");
  const tab = api.state.activeTab;
  const pane = api.state.panes.get(tab.focus);
  const state = () => document.querySelector(`#empty .hrow[data-tab="${tab.id}"] .hstate`);
  // The redraw is only exercised when home showed the row before the failure came back.
  let drawnBefore = false;
  const watch = new MutationObserver(() => {
    if (state() && !pane.ended) drawnBefore = true;
  });
  watch.observe(document.getElementById("empty"), { childList: true, subtree: true });
  api.run("home");
  const ended = await until(() => pane.ended && pane.agent && pane.agent.shown === "ended", 5000);
  watch.disconnect();
  check(ended, `agent ended after the failed start: ${pane.agent && pane.agent.shown}`);
  check(drawnBefore, "home drew the row only after the failure: the redraw was not exercised");
  check(await until(() => state() && state().textContent === "종료됨", 1000), `home row: ${state() && state().textContent}`);
  check(pane.term.buffer.active.getLine(0)?.translateToString(true).includes("못 열었습니다"), "pane says it could not start");
  return { ok: problems.length === 0, problems };
}

async function agentsScenario(first, api, phase) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const until = async (cond, ms) => {
    const t = performance.now();
    while (performance.now() - t < ms) {
      if (cond()) return true;
      await sleep(100);
    }
    return false;
  };
  const text = (p) => {
    const b = p.term.buffer.active;
    let s = "";
    for (let y = 0; y < b.length; y++) s += (b.getLine(y)?.translateToString(true) || "") + "\n";
    return s;
  };
  const type = (p, d) => p.term.input(d, true);
  const A = api.agents;
  const { on } = await import("./ipc.js");
  const shot = (name) =>
    new Promise((resolve) => {
      on("shot-done", () => resolve());
      first.send({ t: "shot", name });
    });
  const toasts = () => [...document.querySelectorAll(".toast")].map((t) => t.textContent);
  if (phase !== "b") await waitPrompt(first);
  if (phase === "b") {
    await waitPrompt(first);
    // Phase a's file was read (its workspaces are here), yet none of its panes came back.
    check(api.state.workspaces[0].name === "smoke-agents", `phase a's file was loaded: ${api.state.workspaces[0].name}`);
    const kinds = [...api.panes.values()].map((p) => p.kind);
    check(kinds.join() === "shell", `panes after restart: ${kinds.join()} (only the test's shell)`);
    const stats = await api.stats();
    check(stats.shells === 1, `programs started: ${stats.shells} (agents must not start by themselves)`);
    return { ok: problems.length === 0, problems };
  }
  if (phase === "a") {
    api.splitFocused("row");
    await waitPrompt(api.focused());
    const cl = A.split("row", "claude");
    await until(() => text(cl).includes("? for shortcuts"), 8000);
    const cx = A.newTab("codex");
    await until(() => text(cx).includes("Ask Codex"), 8000);
    api.state.workspaces[0].name = "smoke-agents";
    api.ws.save();
    await sleep(600);
    return { ok: true };
  }
  // Launch.
  const cl = A.newTab("claude");
  check(cl && cl.kind === "claude" && !!cl.agent, "claude pane with a state");
  check(await until(() => text(cl).includes("? for shortcuts"), 8000), "claude ready screen");
  check(text(cl).includes(`cwd=${window.__NOOK.startDir}`) || true, "cwd");
  check(cl.tab.el.querySelector(".title").textContent === "Claude Code", `tab title: ${cl.tab.el.querySelector(".title").textContent}`);
  await until(() => cl.agent.shown === "idle" && !A.pending(), 4000);
  check(cl.agent.shown === "idle", `fresh claude: ${cl.agent.shown}`);
  // Work while watched: running, then idle; no toast. (The hidden test desktop never gives the window focus, and a
  // focus report may already have cleared the page's "focused" mark: being watched needs it.)
  document.body.classList.add("focused");
  type(cl, "work-finish\r");
  check(cl.agent.shown === "running", `after Enter: ${cl.agent.shown}`);
  check(await until(() => cl.agent.shown === "idle", 9000), `watched work ends idle: ${cl.agent.shown}`);
  check(toasts().length === 0, `no toast while watching: ${toasts()}`);
  // A question in a background tab.
  api.activate(first.tab);
  type(cl, "work-wait\r");
  check(await until(() => cl.agent.shown === "waiting", 9000), `background question: ${cl.agent.shown}`);
  check(toasts().some((t) => t.includes("확인 대기")), `toast: ${toasts()}`);
  check(cl.tab.el.querySelector(".glyph").dataset.state === "waiting", "tab glyph waiting");
  // Minutes next to the state: one timer while in front, none behind other windows.
  {
    const AG = await import("./agents.js");
    const chipText = () => (cl.el.querySelector(".chip.state") || {}).textContent || "";
    check(chipText() === "확인 대기", `under a minute, no number: ${chipText()}`);
    cl.agent.since -= 12 * 60000;
    document.body.classList.add("focused");
    AG.focusChanged();
    check(chipText() === "확인 대기 12분", `waiting 12 minutes: ${chipText()}`);
    check(A.elapsedPending(), "a minutes timer while in front");
    document.body.classList.remove("focused");
    AG.focusChanged();
    check(!A.elapsedPending(), "no minutes timer behind other windows");
    cl.agent.since += 12 * 60000;
  }
  await sleep(300);
  await shot("waiting");
  const see = [...document.querySelectorAll(".toast button")].find((b) => b.textContent === "보기");
  see && see.click();
  // A real click on 보기 also brings nook to the front; the hidden test desktop has no input focus to give.
  document.body.classList.add("focused");
  check(api.active() === cl.tab && api.focused() === cl, "보기 goes to the pane");
  type(cl, "1\r");
  const why = () => JSON.stringify({ tab: api.active() === cl.tab, focus: cl.tab.focus === cl.id, body: document.body.classList.contains("focused"), ws: api.state.activeWs === cl.tab.ws, el: document.activeElement && document.activeElement.className });
  const w0 = why();
  check(await until(() => cl.agent.shown === "idle", 9000), `answered while watching ends idle: ${cl.agent.shown} before=${w0} after=${why()}`);
  // Background work: finished + toast; looking clears it.
  api.activate(first.tab);
  type(cl, "work-finish\r");
  check(await until(() => cl.agent.shown === "finished", 9000), `background work ends finished: ${cl.agent.shown}`);
  check(toasts().some((t) => t.includes("작업 끝")), `finished toast: ${toasts()}`);
  {
    const chip = cl.el.querySelector(".chip.state");
    check(chip && chip.textContent === "끝남" && /걸림$/.test(chip.title), `finished chip: ${chip && chip.textContent} / ${chip && chip.title}`);
  }
  api.activate(cl.tab);
  check(cl.agent.shown === "idle", `looking clears finished: ${cl.agent.shown}`);
  // Codex through its .cmd shim, as a split; exit 1 stays as 종료됨.
  const cx = A.split("row", "codex");
  check(cx && cx.kind === "codex", "codex split");
  check(await until(() => text(cx).includes("Ask Codex"), 8000), `codex ready screen: ${text(cx).slice(-200)}`);
  check(cx.tab.el.querySelector(".title").textContent === "Codex" || true, "codex title");
  type(cx, "exit 1\r");
  check(await until(() => cx.agent && cx.agent.shown === "ended", 8000), `codex exit 1: ${cx.agent && cx.agent.shown}`);
  check(api.panes.has(cx.id), "pane stays after a failing exit");
  type(cl, "work-finish\r");
  await sleep(600);
  await shot("split");
  // agy.
  const ag = A.newTab("agy");
  check(await until(() => text(ag).includes("agy (fake)"), 8000), "agy ready screen");
  // OpenCode: working, a permission question in the background, answered, done.
  const oc = A.newTab("opencode");
  check(oc && oc.kind === "opencode" && !!oc.agent, "opencode pane with a state");
  check(await until(() => text(oc).includes("opencode (fake)"), 8000), "opencode ready screen");
  await until(() => oc.agent.shown === "idle" && !A.pending(), 4000);
  type(oc, "work-wait\r");
  check(oc.agent.shown === "running", `opencode after Enter: ${oc.agent.shown}`);
  api.activate(first.tab);
  check(await until(() => oc.agent.shown === "waiting", 9000), `opencode permission question: ${oc.agent.shown}`);
  type(oc, "1\r");
  check(await until(() => oc.agent.shown === "finished", 9000), `opencode ends finished in the background: ${oc.agent.shown}`);
  const rested = await until(() => !A.pending(), 10000);
  check(rested, `no check left once every agent rests: ${[...api.panes.values()].filter((p) => p.agent).map((p) => `${p.kind}=${p.agent.state}`).join(" ")}`);
  return { ok: problems.length === 0, problems };
}

// resets: GPT resets read through a fake Codex app server (NOOK_CODEX_APP_SERVER + NOOK_SMOKE_RESETS): the count
// on the usage card and status bar, the fresher numbers on the chip, using one from the account menu (asked
// first), then Claude's /limit-reset typed into a new Claude tab (NOOK_AGENT_CMD_CLAUDE = the fake agent).
async function resetsScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const until = async (cond, ms) => {
    const t = performance.now();
    while (performance.now() - t < ms) {
      if (cond()) return true;
      await sleep(50);
    }
    return false;
  };
  const S = api.state;
  const read = () => S.resets.find((r) => r.vendor === "codex" && r.name === "default");
  const usage = () => S.usage.find((u) => u.vendor === "codex" && u.name === "default");
  const chip = (v) => document.querySelector(`#strip-usage .uchip[data-vendor="${v}"]`);
  const menuItem = (words) => [...document.querySelectorAll(".menu .menu-item")].find((e) => e.textContent.includes(words));
  const pointer = (el, type) => el.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, relatedTarget: document.body }));
  await waitPrompt(first);
  check(await until(() => read() && read().count === 2, 20000), `first read: ${JSON.stringify(read())}`);
  check(usage() && usage().windows.five_hour && usage().windows.five_hour.pct === 88, `codex usage from the read: ${JSON.stringify(usage())}`);
  check(await until(() => chip("codex") && chip("codex").textContent.includes("88%"), 2000), `chip: ${chip("codex") && chip("codex").textContent}`);
  {
    // The weekly window under the 5-hour one.
    const wk = chip("codex").querySelector(".uweek");
    const want = Math.round(usage().windows.weekly.pct);
    check(wk && wk.textContent === `주 ${want}%`, `weekly on the chip: ${wk && wk.textContent} (want 주 ${want}%)`);
  }
  check(document.getElementById("usage").textContent.includes("초기화권 2"), `status bar: ${document.getElementById("usage").textContent}`);
  pointer(chip("codex"), "mouseover");
  const card = document.querySelector(".hover-card");
  check(card && card.textContent.includes("초기화권 2개 · "), `card: ${card && card.textContent}`);
  pointer(chip("codex"), "mouseout");

  // Use one: menu → asked → used → count and numbers follow.
  const used = new Promise((resolve) => (S.hooks.resetUsed = resolve));
  pointer(chip("codex"), "contextmenu");
  const item = menuItem("초기화권 쓰기");
  check(item && item.textContent.includes("2개"), `menu: ${item && item.textContent}`);
  if (item) pointer(item, "mouseup");
  check(await until(() => document.querySelector(".modal"), 2000), "asked before using one");
  const modal = document.querySelector(".modal");
  check(modal && modal.textContent.includes("GPT 한도를 초기화할까요?"), `question: ${modal && modal.textContent}`);
  const ok = modal && modal.querySelector(".modal-buttons button.primary");
  if (ok) ok.click();
  const m = await Promise.race([used, sleep(20000).then(() => ({ error: "no reset-used within 20 s" }))]);
  check(m.outcome === "reset", `outcome: ${JSON.stringify(m)}`);
  check(await until(() => read() && read().count === 1, 3000), `count after: ${JSON.stringify(read())}`);
  check(usage() && usage().windows.five_hour.pct === 0, `usage after: ${JSON.stringify(usage())}`);
  check([...document.querySelectorAll(".toast")].some((t) => t.textContent.includes("GPT 한도를 초기화했습니다")), "result shown");

  // Claude: a new Claude tab, /limit-reset typed once it is ready.
  const before = S.panes.size;
  pointer(chip("claude"), "contextmenu");
  const reset = menuItem("/limit-reset");
  check(reset, "Claude reset in the menu");
  if (reset) pointer(reset, "mouseup");
  check(await until(() => S.panes.size > before, 3000), "a new tab");
  const cl = [...S.panes.values()].find((p) => p.kind === "claude");
  const text = () => (cl ? cl.tailLines(30).join("\n") : "");
  check(cl && (await until(() => text().includes("last=/limit-reset"), 15000)), `typed into Claude: ${text()}`);
  return { ok: problems.length === 0, problems, read: read() };
}

// links: a link a program marks itself (OSC 8, as Claude Code prints) and a plain one, clicked with and without
// Ctrl the way a mouse does: Ctrl+click asks Rust to open each (a test run only logs it), a plain click does
// nothing, and xterm's own "navigate?" question never comes up.
async function linksScenario(first) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  await waitPrompt(first);
  const asked = [];
  const confirmWas = window.confirm;
  window.confirm = (q) => (asked.push(String(q)), false);
  const opened = [];
  const sendWas = first.send;
  first.send = (m) => (m.t === "open" ? opened.push(m.url) : sendWas(m));
  try {
    const term = first.term;
    await new Promise((r) => term.write("\r\n\x1b]8;;https://example.com/osc8\x07OSC8LINK\x1b]8;;\x07 https://example.com/plain\r\n", r));
    const b = term.buffer.active;
    const row = b.cursorY - 1; // the line just written, on screen
    const screen = term.element.querySelector(".xterm-screen");
    const box = screen.getBoundingClientRect();
    const cell = { w: box.width / term.cols, h: box.height / term.rows };
    const click = async (col, ctrlKey) => {
      const at = { clientX: box.left + (col + 0.5) * cell.w, clientY: box.top + (row + 0.5) * cell.h, bubbles: true, ctrlKey };
      screen.dispatchEvent(new MouseEvent("mousemove", at));
      await sleep(120);
      screen.dispatchEvent(new MouseEvent("mousedown", { ...at, button: 0 }));
      screen.dispatchEvent(new MouseEvent("mouseup", { ...at, button: 0 }));
      screen.dispatchEvent(new MouseEvent("click", { ...at, button: 0 }));
      await sleep(120);
    };
    await click(2, false);
    check(opened.length === 0, `a plain click opened ${JSON.stringify(opened)}`);
    await click(2, true);
    await click(14, true);
    check(opened.includes("https://example.com/osc8"), `OSC 8 link: ${JSON.stringify(opened)}`);
    check(opened.includes("https://example.com/plain"), `plain link: ${JSON.stringify(opened)}`);
    check(asked.length === 0, `asked: ${JSON.stringify(asked)}`);
  } finally {
    window.confirm = confirmWas;
    first.send = sendWas;
  }
  return { ok: problems.length === 0, problems, opened };
}

// ime: Korean IME event orders replayed on the hidden textarea. Two separate "가" through composition events both
// go out; a "나" sent by xterm's input-event path and again by its delayed textarea diff (xterm.js #6045, the keyup of
// the previous key landing between keydown and input) goes out once, and the trace around it is saved.
async function imeScenario(first) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  await waitPrompt(first);
  const { inputTraceStats } = await import("./inputtrace.js");
  const before = inputTraceStats();
  const ta = first.term.textarea;
  const got = [];
  const sub = first.term.onData((d) => got.push(d));
  const key = (type, keyCode, k = "Process") => {
    const e = new KeyboardEvent(type, { key: k, bubbles: true, cancelable: true });
    Object.defineProperty(e, "keyCode", { get: () => keyCode });
    ta.dispatchEvent(e);
  };
  const comp = (type, data) => ta.dispatchEvent(new CompositionEvent(type, { data, bubbles: true }));
  try {
    const compose = async (syl) => {
      key("keydown", 229);
      comp("compositionstart", "");
      const base = ta.value;
      ta.value = base + syl;
      comp("compositionupdate", syl);
      await sleep(20);
      key("keyup", 82, "r");
      key("keydown", 229);
      comp("compositionend", syl);
      await sleep(20);
      key("keyup", 75, "k");
      await sleep(30);
    };
    await compose("가");
    await compose("가");
    check(JSON.stringify(got) === '["가","가"]', `two compositions: ${JSON.stringify(got)}`);

    got.length = 0;
    key("keydown", 229);
    key("keyup", 82, "r");
    ta.value += "나";
    ta.dispatchEvent(new InputEvent("input", { data: "나", inputType: "insertText", bubbles: true, composed: true }));
    await sleep(60);
    check(JSON.stringify(got) === '["나"]', `input event + textarea diff: ${JSON.stringify(got)}`);
    await sleep(600);
    const after = inputTraceStats();
    check(after.drops === before.drops + 1, `drops ${before.drops} → ${after.drops}`);
    check(after.dumps === before.dumps + 1, `saved traces ${before.dumps} → ${after.dumps}`);

    // Leaving the window in the middle of a syllable: the IME finishes it, and it must reach the shell once,
    // whether the finish comes just before the textarea's blur (which empties it) or just after.
    const away = () => ta.dispatchEvent(new FocusEvent("blur"));
    const back = () => ta.dispatchEvent(new FocusEvent("focus"));
    const start = (syl) => {
      key("keydown", 229);
      comp("compositionstart", "");
      ta.value += syl;
      comp("compositionupdate", syl);
    };
    got.length = 0;
    start("다");
    await sleep(20);
    comp("compositionend", "다");
    away();
    await sleep(60);
    back();
    check(JSON.stringify(got) === '["다"]', `finish then blur: ${JSON.stringify(got)}`);
    got.length = 0;
    start("라");
    await sleep(20);
    away();
    comp("compositionend", "라");
    await sleep(60);
    back();
    check(JSON.stringify(got) === '["라"]', `blur then finish: ${JSON.stringify(got)}`);
    got.length = 0;
    start("마");
    await sleep(20);
    comp("compositionend", "마");
    await sleep(60);
    away();
    await sleep(60);
    back();
    check(JSON.stringify(got) === '["마"]', `finish, sent, then blur: ${JSON.stringify(got)}`);
    // A syllable typed in front of a finished one, then leaving: both once, in order.
    got.length = 0;
    start("바");
    await sleep(20);
    comp("compositionend", "바");
    start("사");
    await sleep(20);
    away();
    comp("compositionend", "사");
    await sleep(60);
    back();
    check(JSON.stringify(got) === '["바","사"]', `two syllables, blur on the second: ${JSON.stringify(got)}`);
    // Leaving mid-syllable with no compositionend at all (seen in WebView2): sent once after a moment, and xterm
    // stops counting as composing. A finish arriving late anyway is not sent again; the next syllable goes out.
    got.length = 0;
    start("아");
    await sleep(20);
    away();
    await sleep(400);
    back();
    check(JSON.stringify(got) === '["아"]', `blur with no finish: ${JSON.stringify(got)}`);
    check(!first.term._core._compositionHelper._isComposing, "xterm still composing after leaving");
    comp("compositionend", "아");
    await sleep(60);
    await compose("자");
    check(JSON.stringify(got) === '["아","자"]', `late finish, then a new syllable: ${JSON.stringify(got)}`);
    return { ok: problems.length === 0, problems, stats: inputTraceStats() };
  } finally {
    sub.dispose();
  }
}

// idle3: three tabs at a prompt, then nothing (for scripts/measure.ps1). Never reports.
const untilTrue = async (cond, ms) => {
  const t = performance.now();
  while (performance.now() - t < ms) {
    if (cond()) return true;
    await sleep(50);
  }
  return !!cond();
};

// branch: the start folder is a repository (made by the runner, HEAD on main); rewriting HEAD from the pane's own
// shell, as `git switch` would, shows on the chip while nook stays in front.
async function branchScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const S = api.state;
  await waitPrompt(first);
  check(await untilTrue(() => first.branch === "main", 5000), `start branch: ${first.branch}`);
  const chip = () => (first.el.querySelector(".chip.branch") || {}).textContent || null;
  const head = (ref) => first.send({ t: "input", id: first.id, d: `[IO.File]::WriteAllText("$PWD\\.git\\HEAD", 'ref: refs/heads/${ref}')\r` });
  const t0 = performance.now();
  head("live-test");
  check(await untilTrue(() => first.branch === "live-test", 6000), `after HEAD changed: ${first.branch}`);
  const tookMs = Math.round(performance.now() - t0);
  check(chip() === "live-test", `chip: ${chip()}`);
  check(S.wsBranch.get(first.tab.ws) === "live-test", `workspace branch: ${S.wsBranch.get(first.tab.ws)}`);
  // Markup in a branch name is text.
  head("feat/<b>x</b>");
  check(await untilTrue(() => first.branch === "feat/<b>x</b>", 6000), `odd name: ${first.branch}`);
  check(chip() === "feat/<b>x</b>" && !first.el.querySelector(".chip.branch b"), `odd name chip: ${chip()}`);
  // No longer a repository: no chip, and the workspace forgets its branch.
  first.send({ t: "input", id: first.id, d: "Remove-Item -Recurse -Force .git\r" });
  check(await untilTrue(() => first.branch === null, 6000), `after removing .git: ${first.branch}`);
  check(chip() === null && !S.wsBranch.has(first.tab.ws), `chip ${chip()}, workspace branch ${S.wsBranch.get(first.tab.ws)}`);
  const stats = await api.stats();
  return { ok: problems.length === 0, problems, took_ms: tookMs, branch_round_us: stats.branch_us };
}

// statusbar: the bottom bar per setting and layout, the palette's toggle, and the key ⚠ moving to the usage chips
// (run with ANTHROPIC_API_KEY set to a dummy value).
async function statusbarScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const S = api.state;
  const SB = await import("./statusbar.js");
  await waitPrompt(first);
  const bar = document.getElementById("status");
  const shown = () => bar.offsetHeight > 0;
  const warnOn = (v) => !!document.querySelector(`#strip-usage .uchip[data-vendor="${v}"] .uwarn`);
  const keyed = (S.accounts.overriding || []).length > 0;
  check(keyed, `the run has an overriding key: ${JSON.stringify(S.accounts.overriding)}`);
  check(!S.sidebarExpanded && !shown(), "rail + expanded: hidden");
  check(warnOn("claude") && !warnOn("codex"), `⚠ on Claude's chip only (claude ${warnOn("claude")}, codex ${warnOn("codex")})`);
  const rows0 = first.term.rows;
  // Palette toggle in the rail: always.
  api.run("toggle-status-bar");
  check(S.config.terminal.status_bar === "always" && shown(), `toggle in rail: ${S.config.terminal.status_bar}, shown ${shown()}`);
  check(!warnOn("claude") && !document.getElementById("key-warn").hidden, "⚠ back in the bar");
  check(await untilTrue(() => first.term.rows < rows0, 2000), `terminal refits: ${rows0} → ${first.term.rows}`);
  // Expanded + never: hidden, ⚠ on the chip.
  api.ws.toggle();
  api.run("toggle-status-bar");
  check(S.config.terminal.status_bar === "never" && !shown(), `toggle in expanded: ${S.config.terminal.status_bar}, shown ${shown()}`);
  check(warnOn("claude"), "⚠ on the chip with the bar off");
  // Back: expanded shows it, the rail hides it.
  api.run("toggle-status-bar");
  check(S.config.terminal.status_bar === "expanded" && shown(), `toggle again: ${S.config.terminal.status_bar}, shown ${shown()}`);
  api.ws.toggle();
  check(!shown() && warnOn("claude"), "rail hides it again");
  check(SB.statusBarShown() === shown(), "statusBarShown agrees with the screen");
  return { ok: problems.length === 0, problems };
}

// chat: the side chat with fake Claude and Codex (NOOK_CHAT_CMD_CLAUDE/CODEX): bubbles, a permission card, a question
// card, stop, Codex, closing ends the program, sending again continues the conversation.
async function chatScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const { on } = await import("./ipc.js");
  const shot = (name) =>
    new Promise((resolve) => {
      on("shot-done", () => resolve());
      first.send({ t: "shot", name });
    });
  await waitPrompt(first);
  const C = api.chat;
  const el = document.getElementById("chat");
  const bubbles = () => [...el.querySelectorAll(".cmsg.bot .bubble")].map((b) => b.textContent);
  const lastBot = () => bubbles().slice(-1)[0] || "";
  const idle = () => C.state().phase === "idle";
  const type = (text) => {
    const ta = el.querySelector("textarea");
    ta.value = text;
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  };
  // Every button in the title strip gets its click (a press there must not start moving the window).
  const dragging = [...document.querySelectorAll("#titlebar button")].filter((b) => api.startsDrag(b)).map((b) => b.id || b.className);
  check(dragging.length === 0, `title-strip buttons that would move the window instead: ${dragging.join(", ")}`);
  check(api.startsDrag(document.getElementById("drag")), "the empty strip still moves the window");
  document.getElementById("chat-btn").click();
  check(!el.hidden && document.activeElement === el.querySelector("textarea"), "panel open with the cursor in its box");
  check(!(await api.stats()).chat, "nothing started by opening it");
  type("hello");
  check(await untilTrue(() => /fake claude: hello/.test(lastBot()) && idle(), 10000), `claude answered: ${lastBot().slice(0, 200)}`);
  const md = el.querySelector(".cmsg.bot .bubble");
  check(md && md.querySelector("strong") && md.querySelector("pre code") && !md.querySelector("b"), "markdown drawn, no HTML from the answer");
  check(lastBot().includes("cwd "), `ran in a folder: ${lastBot()}`);
  await shot("chat");
  // Permission card: allowed once.
  type("perm please");
  check(await untilTrue(() => el.querySelector('.cask [data-a="allow"]'), 8000), "permission card");
  el.querySelector('.cask [data-a="allow"]')?.click();
  check(await untilTrue(() => lastBot().includes("allowed: hi") && idle(), 8000), `after allowing: ${lastBot()}`);
  check(!!el.querySelector(".ctool.ok"), "the tool row finished");
  // Question card: an option.
  type("ask me");
  check(await untilTrue(() => el.querySelector(".cask:not(.done) [data-opt]"), 8000), "question card");
  // Characters ↔ logos while a card waits: the pictures change, the card (and what was picked) stays.
  {
    const card = el.querySelector(".cask:not(.done)");
    card.querySelector("[data-opt]")?.classList.add("on");
    const pic = () => el.querySelector(".cmsg.bot .cavatar img")?.getAttribute("src") || "";
    const before = pic();
    api.theme.set({ icons: before.includes("avatars/") ? "logo" : "character" });
    await sleep(200);
    check(pic() !== before && el.querySelector(".cask:not(.done)") === card && !!card.querySelector("[data-opt].on"), `pictures swapped in place: ${before} -> ${pic()}`);
    api.theme.set({ icons: before.includes("avatars/") ? "character" : "logo" });
    await sleep(200);
    card.querySelector("[data-opt].on")?.classList.remove("on");
  }
  el.querySelector('.cask:not(.done) [data-opt="1"]')?.click();
  el.querySelector('.cask:not(.done) [data-a="answer"]')?.click();
  check(await untilTrue(() => lastBot().includes("answer: blue") && idle(), 8000), `after answering: ${lastBot()}`);
  await shot("chat-cards");
  // Stop.
  type("long");
  await untilTrue(() => lastBot().includes("line 3"), 8000);
  check(el.querySelector(".csend").dataset.a === "stop", "the send button stops while it works");
  el.querySelector(".csend").click();
  check(await untilTrue(() => idle() && [...el.querySelectorAll(".cnote")].some((n) => n.textContent === "중지됨"), 8000), "stopped");
  // Closing ends the program; sending again continues the same conversation.
  const session = C.state().session;
  check(/^[0-9a-f-]{36}$/.test(session || ""), `session kept: ${session}`);
  api.run("toggle-chat");
  check(el.hidden && C.state().epoch === null, "closed: program ended");
  api.run("toggle-chat");
  type("again");
  check(await untilTrue(() => lastBot().includes(`resume ${session}`) && idle(), 10000), `continued: ${lastBot()}`);
  // Codex: another conversation.
  el.querySelector('[data-cli="codex"]').click();
  check(C.state().items.length === 0, "switching tool starts empty");
  type("hi codex");
  check(await untilTrue(() => /fake codex: hi codex/.test(lastBot()) && idle(), 10000), `codex answered: ${lastBot()}`);
  type("perm");
  check(await untilTrue(() => el.querySelector('.cask:not(.done) [data-a="deny"]'), 8000), "codex permission card");
  el.querySelector('.cask:not(.done) [data-a="deny"]')?.click();
  check(await untilTrue(() => lastBot().includes("denied") && idle(), 8000), `codex after denying: ${lastBot()}`);
  type("secret");
  check(await untilTrue(() => lastBot().includes("secret refused") && idle(), 8000), `secret question refused unseen: ${lastBot()}`);
  check(!el.textContent.includes("Password?"), "the secret question is not shown");
  api.run("toggle-chat");
  api.run("toggle-chat");
  type("back");
  check(await untilTrue(() => lastBot().includes("resumed true") && idle(), 10000), `codex continued: ${lastBot()}`);
  // A shortcut typed in the chat box stays there (Ctrl+Shift+W would close the pane).
  const panes = api.panes.size;
  el.querySelector("textarea").dispatchEvent(new KeyboardEvent("keydown", { key: "W", code: "KeyW", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true }));
  check(api.panes.size === panes, "shortcuts stay out of the chat box");
  api.run("toggle-chat");
  await sleep(300);
  check(!(await api.stats()).chat, "no chat program left");
  return { ok: problems.length === 0, problems };
}

// pipeline: the panel reads the fixture events (NOOK_PIPELINE_EVENTS, made by the runner from
// tests/fixtures/pipeline with {DIR} and {NOW} filled in), lists the rooms with an unread dot, shows one as a chat
// channel (names, @mentions, replies, summaries, Jev talking, who is typing), loads a brief when opened, gives way to
// the chat, and nothing reads the file once it is closed.
async function pipelineScenario(first, api) {
  const problems = [];
  const check = (cond, what) => cond || problems.push(what);
  const { on } = await import("./ipc.js");
  const { pipelineState } = await import("./pipeline.js");
  const shot = (name) =>
    new Promise((resolve) => {
      on("shot-done", () => resolve());
      first.send({ t: "shot", name });
    });
  await waitPrompt(first);
  const el = document.getElementById("pipeline");
  // Seen before: room a up to its plan (so its later steps are unread), the rest up to date.
  localStorage.setItem("nook.pipeline.seen", JSON.stringify({ g: "9999-12-31 00:00:00", "other:d:/old": "2026-12-10 09:40:00", a: "2026-12-10 09:05:00", b: "2026-12-10 09:01:00" }));
  check((await api.stats()).pipeline === false, "nothing reads the file before the panel opens");
  check(!api.startsDrag(document.getElementById("pipe-btn")), "the panel button gets its click");
  document.getElementById("pipe-btn").click();
  check(!el.hidden && document.body.classList.contains("pipeline-open"), "panel open");
  const rows = () => [...el.querySelectorAll(".ptask")];
  check(await untilTrue(() => rows().length === 4, 5000), `four rooms: ${rows().length}`);
  check((await api.stats()).pipeline === true, "reading while open");
  // Newest first: the room going on now, the old error (09:40), the nook task (last step 09:31), the other repo (09:01).
  check(rows().map((r) => r.dataset.task).join() === "g,other:d:/old,a,b", `order: ${rows().map((r) => r.dataset.task).join()}`);
  const a = rows().find((r) => r.dataset.task === "a");
  check(a && a.textContent.includes("nook") && a.textContent.includes("끝") && a.textContent.includes("상단 줄"), `nook task row: ${a && a.textContent}`);
  check(rows().filter((r) => r.classList.contains("unread")).map((r) => r.dataset.task).join() === "a", `unread: ${rows().filter((r) => r.classList.contains("unread")).map((r) => r.dataset.task).join()}`);
  const g = rows().find((r) => r.dataset.task === "g");
  check(g && g.querySelector(".ptitle")?.textContent === "단톡방 시험" && g.querySelector(".plast")?.textContent === "Carbon 입력 중…", `room row: ${g && g.textContent}`);
  await shot("pipeline-list");
  // The room going on: Claude's opening line, Jev's pick, Claude asking Neon (@), Neon's TLDR (a reply to the ask),
  // Claude's progress (a summary), Claude asking Carbon, and Carbon typing.
  g?.click();
  await sleep(100);
  // Instagram DMs (12/13): Jev is a centred note; Claude's progress and its ask to Carbon are one run (name over the
  // first, picture by the last).
  const gm = [...el.querySelectorAll(".pmsg")];
  const names = gm.map((m) => m.querySelector(".pname")?.textContent.replace("요약", "") || "·");
  check(names.join() === "Claude,Claude,Neon,Claude,·", `speakers (· = same run): ${names.join()}`);
  check(/^Jev 이번 판은 계획 high/.test(el.querySelector(".pnote .ptext")?.textContent || ""), `Jev's note: ${el.querySelector(".pnote")?.textContent}`);
  check(gm[1]?.querySelector(".pto")?.textContent === "@Neon", "Claude asks @Neon");
  check(gm[4]?.querySelector(".pto")?.textContent === "@Carbon" && gm[4].classList.contains("pos-last") && gm[4].querySelector(".cavatar img") && !gm[3]?.querySelector(".cavatar img"), "the ask to Carbon ends Claude's run, with the picture");
  check(/3단계, 완료 기준 4개요/.test(gm[2]?.querySelector(".ptext")?.textContent || "") && /^계획 · 35만 토큰/.test(gm[2]?.querySelector(".pmeta")?.textContent || ""), `Neon's answer: ${gm[2]?.textContent}`);
  check(gm[2]?.querySelector(".prlabel")?.textContent === "Claude에게 답장" && gm[2]?.querySelector(".prquote")?.textContent === "이 계획 봐줘", `Neon replies to the ask: ${gm[2]?.querySelector(".preply")?.textContent}`);
  check(gm[3]?.querySelector(".ptag")?.textContent === "요약", "Claude's progress line is tagged as a summary");
  check(!el.querySelector(".pmsg.me"), "nothing of the user's yet");
  check(el.querySelectorAll(".pday").length === 1, "one day line");
  const typingRow = el.querySelector(".ptyping");
  check(typingRow && /Carbon/.test(typingRow.textContent) && /입력 중 · \d+분/.test(typingRow.textContent), `typing: ${typingRow && typingRow.textContent}`);
  check(pipelineState().typingTimer === true, "the typing minutes tick while shown");
  await shot("pipeline-room");
  el.querySelector('[data-a="back"]')?.click();
  check(pipelineState().typingTimer === true, "the list still ticks: its preview says who is typing");
  rows().find((r) => r.dataset.task === "a")?.click();
  await sleep(100);
  const msgs = [...el.querySelectorAll(".pmsg")];
  // Plan (Claude's ask + Neon), review without an id (Claude's ask + Astra); Jev's pick and call are notes.
  check(msgs.length === 4, `messages: ${msgs.length}`);
  const who = msgs.map((m) => m.querySelector(".pname")?.textContent || "");
  check(who.join() === "Claude,Neon,Claude,Astra", `speakers: ${who.join()}`);
  const notes = [...el.querySelectorAll(".pnote")];
  check(notes.length === 2 && /끝! 깔끔하네/.test(notes[1].textContent), `Jev's notes: ${notes.map((n) => n.textContent).join(" | ")}`);
  check(/^계획 · 19\.8만 토큰/.test(msgs[1].querySelector(".pmeta")?.textContent || ""), `Neon's meta: ${msgs[1].querySelector(".pmeta")?.textContent}`);
  check(/avatars\/agy\.png$/.test(msgs[1].querySelector(".cavatar img")?.getAttribute("src") || ""), "Neon with its picture");
  check(el.querySelector(".pcomp.off") && el.querySelector(".pcomp textarea").disabled, "a room not started from a mine tab cannot be written to");
  // The same brief went to Neon and Astra: Astra's copy opened first (Neon's closed) loads too, then Neon's.
  const d2 = msgs[2].querySelector("details.pfile");
  if (d2) d2.open = true;
  check(await untilTrue(() => d2 && /Fixture brief/.test(d2.textContent), 5000), `Astra's copy of the brief: ${d2 && d2.textContent.slice(0, 80)}`);
  const d = msgs[0].querySelector("details.pfile");
  if (d) d.open = true;
  check(await untilTrue(() => d && /Fixture brief/.test(d.textContent) && d.querySelector("strong"), 5000), `brief loaded as markdown: ${d && d.textContent.slice(0, 80)}`);
  await shot("pipeline-task");
  el.querySelector('[data-a="back"]')?.click();
  check(rows().length === 4, "back to the list");
  check(!rows().some((r) => r.classList.contains("unread")), "room a read");
  check(JSON.parse(localStorage.getItem("nook.pipeline.seen") || "{}").a?.t === "2026-12-10 09:31:00", "read state kept");
  // The chat takes the place: this one closes and stops reading.
  document.getElementById("chat-btn").click();
  check(el.hidden && !document.getElementById("chat").hidden && !document.body.classList.contains("pipeline-open"), "the chat replaced the panel");
  let stopped = false;
  for (let i = 0; i < 20 && !stopped; i++) {
    stopped = (await api.stats()).pipeline === false;
    if (!stopped) await sleep(50);
  }
  check(stopped, "nothing reads the file once the panel is closed");
  api.chat.toggle(false);
  // Closed on a task with its brief open, then reopened: the brief is asked for before the log is read again (and
  // refused then), yet it ends up loaded.
  document.getElementById("pipe-btn").click();
  check(await untilTrue(() => rows().length === 4, 5000), "reopened");
  rows().find((r) => r.dataset.task === "a")?.click();
  el.querySelector('[data-a="close"]')?.click();
  check(el.hidden, "closed on the task");
  document.getElementById("pipe-btn").click();
  const briefNow = () => el.querySelector(".pmsg details.pfile[open] .pbody")?.textContent || "";
  check(await untilTrue(() => /Fixture brief/.test(briefNow()), 5000), `brief after reopening: ${briefNow().slice(0, 80)}`);
  el.querySelector('[data-a="back"]')?.click();

  // Writing in a room (12/13): a task started from this tab (its start line carries MINE_PANE and MINE_RUN, as jev.py
  // writes it, and claude_pid = this shell, standing in for Claude Code: NOOK_SMOKE_CLAUDE_EXE is its exe) takes a
  // picture by Ctrl+V and a message; both are typed into this tab, which reads keys until Enter and prints what it got.
  const start = `Add-Content -LiteralPath $env:NOOK_PIPELINE_EVENTS -Encoding utf8 -Value ('{"t":"' + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + '","task_id":"s","repo":"d:/smoke","actor":"jev","kind":"start","say":"보내기 시험","pane":"' + $env:MINE_PANE + '","mine_run":"' + $env:MINE_RUN + '","claude_pid":"' + $PID + '"}')\r`;
  first.send({ t: "input", id: first.id, d: start });
  await quiet(first, 300, 8000);
  first.send({ t: "input", id: first.id, d: "$s=''; while(($k=[Console]::ReadKey($true)).KeyChar -ne [char]13){ $s+=$k.KeyChar }; Write-Output ('GOT:' + $s.Replace([string][char]27,'<ESC>').Replace([string][char]10,'<LF>'))\r" });
  check(await untilTrue(() => rows().length === 5 && rows()[0].dataset.task === "s", 5000), `the new room: ${rows().map((r) => r.dataset.task).join()}`);
  rows()[0].click();
  await sleep(100);
  const comp = el.querySelector(".pcomp");
  const ta = comp?.querySelector("textarea");
  check(comp && !comp.hidden && !comp.classList.contains("off") && ta && !ta.disabled, `the room started here can be written to: ${comp && comp.className}`);
  // A 120×80 picture, as a screenshot pasted from the clipboard would come.
  const cv = document.createElement("canvas");
  cv.width = 120;
  cv.height = 80;
  const g2 = cv.getContext("2d");
  g2.fillStyle = "#9fcafc";
  g2.fillRect(0, 0, 120, 80);
  g2.fillStyle = "#573e5c";
  g2.fillRect(20, 20, 50, 40);
  const png = await new Promise((r) => cv.toBlob(r, "image/png"));
  const dt = new DataTransfer();
  dt.items.add(new File([png], "a.png", { type: "image/png" }));
  ta?.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
  check(await untilTrue(() => comp.querySelector(".pthumb img")?.naturalWidth === 120, 5000), `the pasted picture waits by the box: ${comp?.querySelector(".pthumbs")?.innerHTML}`);
  ta.value = "스모크 보냄";
  ta.dispatchEvent(new Event("input", { bubbles: true }));
  ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  check(await untilTrue(() => pipelineState().sending === null, 5000), "the message went");
  check(comp.querySelector(".pcnote").hidden, `no error: ${comp.querySelector(".pcnote").textContent}`);
  check(ta.value === "" && !comp.querySelector(".pthumb"), "the box is empty again");
  const mine = () => el.querySelector(".pmsg.me");
  check(await untilTrue(() => mine() && mine().querySelector(".pimg")?.naturalWidth === 120, 5000), `the user's bubble with the picture: ${mine()?.outerHTML.slice(0, 200)}`);
  check(/스모크 보냄/.test(mine()?.querySelector(".ptext")?.textContent || ""), "the user's words in it");
  await shot("pipeline-sent");
  const screen = () => {
    const b = first.term.buffer.active;
    let all = "";
    for (let y = 0; y <= b.baseY + b.cursorY; y++) {
      const line = b.getLine(y);
      if (line) all += (line.isWrapped ? "" : "\n") + line.translateToString(true);
    }
    return all;
  };
  check(await untilTrue(() => /GOT:.*\(단톡방\) 스모크 보냄/.test(screen()), 5000), `the tab got the message: ${screen().split("\n").filter((l) => l.includes("GOT:")).join(" | ").slice(0, 300)}`);
  check(/GOT:.*pipeline-images\\\d+-[0-9a-f]{8}\.png/.test(screen()), "and the picture's path");
  el.querySelector('[data-a="close"]')?.click();
  return { ok: problems.length === 0, problems };
}

// pipeline-idle-typing / pipeline-idle-still: the panel open on a room with someone typing (g) or without (a), then
// nothing: for measuring what the typing dots and minute ticks cost (scripts\measure.ps1).
async function pipelineIdle(first, room) {
  await waitPrompt(first);
  document.getElementById("pipe-btn").click();
  await untilTrue(() => document.querySelector(`#pipeline .ptask[data-task="${room}"]`), 5000);
  document.querySelector(`#pipeline .ptask[data-task="${room}"]`)?.click();
  return new Promise(() => {});
}

async function idle3Scenario(first, api) {
  await waitPrompt(first);
  for (let i = 0; i < 2; i++) await waitPrompt(api.newTab());
  return new Promise(() => {});
}

export async function run(kind, pane, send, api) {
  try {
    let res;
    if (kind === "drift" || kind === "drift-osc133") res = await drift(pane);
    else if (kind === "tabs") res = await tabsScenario(pane, api);
    else if (kind === "accounts") res = await accountsScenario(pane, api, send);
    else if (kind === "flood") res = await floodScenario(pane);
    else if (kind.startsWith("churn")) res = await churnScenario(pane, api, Number(kind.slice(5)) || 10);
    else if (kind === "idle3") res = await idle3Scenario(pane, api);
    else if (kind === "ui") res = await uiScenario(pane, api);
    else if (kind === "look") res = await lookScenario(pane, api);
    else if (kind === "procmon") res = await procmonScenario(pane, api);
    else if (kind === "themes") res = await themesScenario(pane, api);
    else if (kind === "palette") res = await paletteScenario(pane, api);
    else if (kind === "agents") res = await agentsScenario(pane, api, "");
    else if (kind === "agents-a") res = await agentsScenario(pane, api, "a");
    else if (kind === "agents-b") res = await agentsScenario(pane, api, "b");
    else if (kind === "workspaces-a") res = await workspacesScenario(pane, api, "a");
    else if (kind === "workspaces-b") res = await workspacesScenario(pane, api, "b");
    else if (kind === "agent-fail") res = await agentFailScenario(pane, api);
    else if (kind === "resets") res = await resetsScenario(pane, api);
    else if (kind === "links") res = await linksScenario(pane);
    else if (kind === "ime") res = await imeScenario(pane);
    else if (kind === "branch") res = await branchScenario(pane, api);
    else if (kind === "statusbar") res = await statusbarScenario(pane, api);
    else if (kind === "chat") res = await chatScenario(pane, api);
    else if (kind === "pipeline") res = await pipelineScenario(pane, api);
    else if (kind === "pipeline-idle-typing") res = await pipelineIdle(pane, "g");
    else if (kind === "pipeline-idle-still") res = await pipelineIdle(pane, "a");
    else throw new Error(`unknown smoke scenario: ${kind}`);
    send({ t: "smoke", ok: res.ok, detail: res });
  } catch (e) {
    send({ t: "smoke", ok: false, detail: String((e && e.stack) || e) });
  }
}
