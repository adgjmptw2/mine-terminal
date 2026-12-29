<#
.SYNOPSIS
  mine-native's smokes on hidden desktops, each with its own data folder; one line per smoke (mine's result format).
.EXAMPLE
  & native\scripts\regress.ps1
  & native\scripts\regress.ps1 -Only echo,ime
  & native\scripts\regress.ps1 -Company     # the company build (cargo build --features company --target-dir target\company)
#>
param([string] $Exe, [string[]] $Only, [switch] $Company)
$Only = @($Only | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$root = Split-Path (Split-Path $PSScriptRoot)
if (-not $Exe) { $Exe = Join-Path $root $(if ($Company) { 'native\target\company\release\mine-native.exe' } else { 'native\target\release\mine-native.exe' }) }
$base = Join-Path $root 'data\regress-native'
New-Item -ItemType Directory -Force $base | Out-Null
# The sideloaded ConPTY next to the exe, as for mine.exe.
foreach ($f in 'conpty.dll', 'OpenConsole.exe') {
  $src = Join-Path $root "app\$f"; $dst = Join-Path (Split-Path $Exe) $f
  if ((Test-Path $src) -and -not (Test-Path $dst)) { Copy-Item $src $dst }
}
# The chrome's font (Pretendard, as next to mine.exe), from get-assets.ps1's pinned download, when it is there.
$ttf = Join-Path $root 'vendor-bin\pretendard-1.3.9\PretendardVariable.ttf'
$fontDir = Join-Path (Split-Path $Exe) 'assets'
if ((Test-Path $ttf) -and -not (Test-Path (Join-Path $fontDir 'PretendardVariable.ttf'))) {
  New-Item -ItemType Directory -Force $fontDir | Out-Null; Copy-Item $ttf $fontDir
}
# branch: the smoke makes its own repository under NOOK_SMOKE_BRANCH_ROOT, outside this one (whose .git
# would answer).
$all = 'echo', 'ime', 'latency', 'flood', 'exit', 'tabs', 'procmon', 'programs', 'branch', 'churn', 'stream', 'mem', 'ui', 'links', 'settings', 'workspaces-a', 'workspaces-b', 'agents', 'agent-fail', 'accounts', 'switch', 'shell-agent', 'chips', 'resets', 'themes', 'wallpaper', 'pane-look', 'palette', 'settings-win', 'shots', 'chat', 'pipeline', 'talk', 'tracks', 'orchestration'
# The company build has no resets, shots or pipeline smokes; its own "company" checks what it leaves out.
if ($Company) { $all = @($all | Where-Object { $_ -notin 'resets', 'shots', 'pipeline', 'talk', 'tracks', 'orchestration' }) + 'company' }
# workspaces-a saves, workspaces-b starts again on the same data folder and checks what came back; the folder
# "picked" for a new workspace is a test folder outside this repository.
$outside = Join-Path ([IO.Path]::GetTempPath()) 'mine-native-smoke'
$pick = Join-Path $outside 'pick'
New-Item -ItemType Directory -Force $pick | Out-Null
foreach ($n in $all) {
  if ($Only -and $Only -notcontains $n) { continue }
  $home2 = Join-Path $base $n
  if ($n -eq 'workspaces-b') { $home2 = Join-Path $base 'workspaces-a' }
  elseif (Test-Path $home2) { Remove-Item $home2 -Recurse -Force }
  New-Item -ItemType Directory -Force $home2 | Out-Null
  # The mark smokes that change settings or pictures look for: this folder is theirs, not a user's profile.
  Set-Content (Join-Path $home2 'smoke-home') 'regress.ps1'
  # NOOK_SMOKE_USAGE only where set below (one in the runner's environment would stand in for real reads), and no
  # NOOK_NO_READERS left from a measuring run in the same session (it turns the fake readers off).
  $envs = @{ NOOK_HOME = $home2; NOOK_LOG = '1'; NOOK_SMOKE_BRANCH_ROOT = $outside; NOOK_SMOKE_USAGE = ''; NOOK_NO_READERS = '' }
  # A key in the runner's own environment would make mine leave Claude sessions on their accounts (switch, chat).
  foreach ($k in 'ANTHROPIC_API_KEY', 'ANTHROPIC_AUTH_TOKEN', 'CLAUDE_CODE_OAUTH_TOKEN') { $envs[$k] = '' }
  if ($n -like 'workspaces-*') { $envs.NOOK_SMOKE_WORKSPACES = '1'; $envs.NOOK_SMOKE_PICK = $pick }
  # Fake agents (tests\fixtures\fake-agent.mjs) for every smoke: no real tool, no network (a chip or start row
  # pressed anywhere opens one of these; mine-native also refuses an agent a test run did not name).
  foreach ($a in 'claude', 'codex', 'agy', 'opencode') { $envs["NOOK_AGENT_CMD_$($a.ToUpper())"] = "node $root\tests\fixtures\fake-agent.mjs $a" }
  if ($n -eq 'agent-fail') { $envs.NOOK_AGENT_CMD_CODEX = 'Z:\missing\codex.exe' }
  # The side chat's fakes (tests\fixtures\fake-*-chat.mjs) for every smoke: the real Claude and Codex never start.
  $envs.NOOK_CHAT_CMD_CLAUDE = "node $root\tests\fixtures\fake-claude-chat.mjs"
  $envs.NOOK_SMOKE_MOUSE_ECHO = "$root\tests\fixtures\mouse-echo.mjs"
  $envs.NOOK_CHAT_CMD_CODEX = "node $root\tests\fixtures\fake-codex-chat.mjs"
  # The pipeline panel reads a copy of tests\fixtures\pipeline\events.template.jsonl ({DIR}, {NOW} filled in) where
  # a smoke opens it, a file that is not there anywhere else: never the pipeline's own log.
  $envs.NOOK_PIPELINE_EVENTS = Join-Path $base 'no-pipeline-events.jsonl'
  if ($n -in 'pipeline', 'shots') {
    $fxp = Join-Path $root 'tests\fixtures\pipeline'
    $copy = Join-Path $base "$n-events.jsonl"
    $text = [IO.File]::ReadAllText((Join-Path $fxp 'events.template.jsonl')).Replace('{DIR}', $fxp.Replace('\', '\\')).Replace('{NOW}', (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'))
    [IO.File]::WriteAllText($copy, $text, (New-Object Text.UTF8Encoding $false))
    $envs.NOOK_PIPELINE_EVENTS = $copy
    # The room's own tab stands in for Claude Code.
    $envs.NOOK_SMOKE_CLAUDE_EXE = if (Get-Command pwsh.exe -ErrorAction SilentlyContinue) { 'pwsh.exe' } else { 'powershell.exe' }
  }
  # chips: fake usage readings (Claude 5-hour 64 / weekly 40, Codex weekly only, agy near its limit, none for OpenCode).
  if ($n -in 'chips', 'shots') {
    $envs.NOOK_SMOKE_USAGE = '[{"vendor":"claude","name":"default","windows":{"five_hour":{"pct":64,"resets_at":"2030-01-01T00:00:00Z"},"weekly":{"pct":40}}},{"vendor":"codex","name":"default","windows":{"weekly":{"pct":30}}},{"vendor":"agy","name":"agy","windows":{"five_hour":{"pct":90}}}]'
  }
  # resets: GPT resets from a fake Codex app server (2 resets, 88 % / 95 %; using one sets 0 %), never the real Codex.
  # company: the same reads (its Codex numbers come from them; the resets held are not shown).
  if ($n -in 'resets', 'company') {
    $state = Join-Path $base 'resets-state.json'; $log = Join-Path $base 'resets-log.jsonl'
    Remove-Item $state, $log -ErrorAction SilentlyContinue
    $envs.NOOK_SMOKE_RESETS = '1'; $envs.NOOK_CODEX_APP_SERVER = "node $root\tests\fixtures\fake-codex-app-server.mjs"
    $envs.FAKE_RESETS_STATE = $state; $envs.FAKE_RESETS_LOG = $log
  }
  # wallpaper: test pictures instead of the picker and the user's desktop picture (made by the smoke).
  if ($n -eq 'wallpaper') {
    $wp = Join-Path $base 'wallpaper-env'
    New-Item -ItemType Directory -Force $wp | Out-Null
    $envs.NOOK_SMOKE_WALLPAPER = Join-Path $wp 'pick.png'; $envs.NOOK_SMOKE_DESKTOP_WALLPAPER = Join-Path $wp 'desktop.png'
  }
  # palette: the theme panel's own colour (instead of Windows' colour dialog) and a desktop picture for the glass look.
  if ($n -eq 'palette') {
    $wp = Join-Path $base 'wallpaper-env'
    New-Item -ItemType Directory -Force $wp | Out-Null
    $envs.NOOK_SMOKE_COLOR = '#c05030'; $envs.NOOK_SMOKE_DESKTOP_WALLPAPER = Join-Path $wp 'desktop.png'
  }
  # shots: the pictures go next to the results (look at them after a run).
  if ($n -in 'shots', 'programs') { $envs.NOOK_SMOKE_SHOTS = Join-Path $base $n }
  # accounts: a fake home and Headroom folder (the real ~/.claude and Headroom's accounts.toml are never used).
  if ($n -eq 'accounts') {
    $fake = Join-Path $base 'accounts-env'
    if (Test-Path $fake) { Remove-Item $fake -Recurse -Force }
    New-Item -ItemType Directory -Force (Join-Path $fake 'home\.claude'), (Join-Path $fake 'home\.codex'), (Join-Path $fake 'headroom') | Out-Null
    Set-Content (Join-Path $fake 'home\.claude\settings.json') '{"model":"a"}'
    $envs.HEADROOM_HOME = Join-Path $fake 'headroom'; $envs.USERPROFILE = Join-Path $fake 'home'; $envs.NOOK_SMOKE_ACCOUNTS = '1'
    $envs.NOOK_SMOKE_WORKSPACES = '1'; $envs.NOOK_SMOKE_PICK = $pick
  }
  # switch: two Claude accounts in a fake home (default and b, b's projects linked to the default's as mine does),
  # stand-ins for their sign-in files (looked for, never read), and a claude.cmd (typed by its path) running the fake agent, which
  # keeps Claude Code's session notes there (FAKE_CLAUDE_SESSIONS: only inside this folder).
  # chat: a fake home for the side chat's Claude (its pick follows only to a signed-in account that sees the transcript).
  if ($n -eq 'chat') {
    $fake = Join-Path $base 'chat-env'
    if (Test-Path $fake) { Remove-Item $fake -Recurse -Force }
    New-Item -ItemType Directory -Force (Join-Path $fake 'home\.claude'), (Join-Path $fake 'home\.codex') | Out-Null
    Set-Content (Join-Path $fake 'home\.claude\.credentials.json') '{}'
    $envs.USERPROFILE = Join-Path $fake 'home'; $envs.FAKE_CLAUDE_SESSIONS = $fake
  }
  # shell-agent: the same fake home, Claude Code started from the shell tab.
  if ($n -in 'switch', 'shell-agent') {
    $fake = Join-Path $base "$n-env"
    $link = Join-Path $fake 'b\projects'
    # The link goes first (never what it points to).
    if (Test-Path $link) { [IO.Directory]::Delete($link, $false) }
    if (Test-Path $fake) { Remove-Item $fake -Recurse -Force }
    $claudeHome = Join-Path $fake 'home\.claude'
    New-Item -ItemType Directory -Force (Join-Path $claudeHome 'projects'), (Join-Path $fake 'home\.codex'), (Join-Path $fake 'headroom'), (Join-Path $fake 'b'), (Join-Path $fake 'bin') | Out-Null
    Set-Content (Join-Path $claudeHome '.credentials.json') '{}'
    Set-Content (Join-Path $fake 'b\.credentials.json') '{}'
    New-Item -ItemType Junction -Path $link -Target (Join-Path $claudeHome 'projects') | Out-Null
    $toml = "[[claude]]`nname = 'default'`ndir = '$claudeHome'`n`n[[claude]]`nname = 'b'`ndir = '$(Join-Path $fake 'b')'`n"
    [IO.File]::WriteAllText((Join-Path $fake 'headroom\accounts.toml'), $toml)
    Set-Content (Join-Path $fake 'bin\claude.cmd') "@node `"$root\tests\fixtures\fake-agent.mjs`" claude %*"
    Set-Content (Join-Path $fake 'bin\codex.cmd') "@node `"$root\tests\fixtures\fake-agent.mjs`" codex %*"
    $envs.NOOK_SMOKE_CODEX_CMD = Join-Path $fake 'bin\codex.cmd'; $envs.NOOK_SMOKE_CODEX_IMAGE = 'node.exe'
    $envs.HEADROOM_HOME = Join-Path $fake 'headroom'; $envs.USERPROFILE = Join-Path $fake 'home'; $envs.NOOK_SMOKE_ACCOUNTS = '1'
    $envs.FAKE_CLAUDE_SESSIONS = $fake; $envs.NOOK_SMOKE_CLAUDE_CMD = Join-Path $fake 'bin\claude.cmd'
    # A key in the runner's own environment would make mine leave the sessions alone.
    foreach ($k in 'ANTHROPIC_API_KEY', 'ANTHROPIC_AUTH_TOKEN', 'CLAUDE_CODE_OAUTH_TOKEN') { $envs[$k] = '' }
  }
  # talk: a fake home whose Claude tab keeps a session note and a log, and a fake OpenCode (never the real one).
  # tracks: the same fake home, for the logs of two Claude sessions.
  # orchestration: the same, for its Claude Code settings; the tools it is told are there.
  if ($n -in 'talk', 'tracks', 'orchestration') {
    $fake = Join-Path $base "$n-env"
    if (Test-Path $fake) { Remove-Item $fake -Recurse -Force }
    New-Item -ItemType Directory -Force (Join-Path $fake 'home\.claude'), (Join-Path $fake 'home\.codex'), (Join-Path $fake 'headroom') | Out-Null
    $envs.HEADROOM_HOME = Join-Path $fake 'headroom'; $envs.USERPROFILE = Join-Path $fake 'home'; $envs.NOOK_SMOKE_ACCOUNTS = '1'
    $envs.FAKE_CLAUDE_SESSIONS = $fake; $envs.NOOK_SMOKE_CLAUDE_EXE = 'node.exe'
    $envs.NOOK_PIPELINE_EVENTS = Join-Path $base "$n-events.jsonl"
    Remove-Item $envs.NOOK_PIPELINE_EVENTS -ErrorAction SilentlyContinue
    if ($n -eq 'orchestration') { $envs.NOOK_SMOKE_TOOLS = 'codex,agy,opencode,headroom,jev' }
    $envs.NOOK_SMOKE_TALK = "node $root\tests\fixtures\fake-opencode.mjs"
    $envs.FAKE_OPENCODE_STATE = Join-Path $fake 'state.txt'; $envs.FAKE_OPENCODE_LOG = Join-Path $fake 'calls.jsonl'
  }
  $out = Join-Path $base "$n.json"
  Remove-Item $out -ErrorAction SilentlyContinue
  $limit = if ($n -eq 'talk') { 140 } else { 80 }  # talk waits for its rests and its answers
  & (Join-Path $root 'scripts\hidden-run.ps1') -Exe $Exe -ArgLine "--smoke=$n --smoke-out=$out --smoke-timeout=$limit" -TimeoutSec ($limit + 20) -Env $envs | Out-Null
  if (Test-Path $out) {
    $j = Get-Content $out -Raw -Encoding UTF8 | ConvertFrom-Json
    $d = $j.detail
    $extra = ($d.PSObject.Properties | Where-Object { $_.Name -notin 'ok', 'problems' } | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join ' '
    '{0,-8} {1,-5} {2,6} ms {3} {4}' -f $n, $(if ($j.ok) { 'ok' } else { 'FAIL' }), $j.elapsed_ms, (($d.problems | Select-Object -First 3) -join ' | '), $extra
  } else { '{0,-8} NO RESULT' -f $n }
}
