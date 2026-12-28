<#
.SYNOPSIS
  Runs the regression smokes one at a time on hidden desktops, each with its own data folder, always with fake
  agents and fake chat tools (never the real ones), and prints one line per smoke.
.EXAMPLE
  & scripts\regress.ps1                              # all, debug build
  & scripts\regress.ps1 -Exe app\mine.exe -Only tabs,ui
#>
param([string] $Exe = (Join-Path (Split-Path $PSScriptRoot) 'target\debug\mine.exe'), [string[]] $Only)
# -Only a,b through `pwsh -File` arrives as one string: split it.
$Only = @($Only | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$root = Split-Path $PSScriptRoot
$base = Join-Path $root 'data\regress'
New-Item -ItemType Directory -Force $base | Out-Null
$fx = Join-Path $root 'tests\fixtures'
$fake = @{
  # Switches a caller's environment may carry are turned off (hidden-run only sets what it is given; an empty value is
  # off): usage and resets readers start real tools. The resets smoke turns its own back on with fakes.
  NOOK_SMOKE_RESETS       = ''
  NOOK_SMOKE_USAGE        = ''
  NOOK_SMOKE_SETUP        = ''
  NOOK_CODEX_APP_SERVER   = "node $fx\fake-codex-app-server.mjs"
  NOOK_OPENCODE_USAGE_URL = 'http://127.0.0.1:9/'
  # Headroom's accounts and state: an empty folder of the run's own, never the developer's.
  HEADROOM_HOME           = $headroom
  NOOK_AGENT_CMD_CLAUDE   = "node $fx\fake-agent.mjs claude"
  NOOK_AGENT_CMD_CODEX    = "node $fx\fake-agent.mjs codex"
  NOOK_AGENT_CMD_AGY      = "node $fx\fake-agent.mjs agy"
  NOOK_AGENT_CMD_OPENCODE = "node $fx\fake-agent.mjs opencode"
  NOOK_CHAT_CMD_CLAUDE    = "node $fx\fake-claude-chat.mjs"
  NOOK_CHAT_CMD_CODEX     = "node $fx\fake-codex-chat.mjs"
  NOOK_LOG                = '1'
}
# Headroom's folder for these runs starts empty every time (a left-over accounts.toml would change what they see).
$headroom = Join-Path $base 'headroom'
if (Test-Path $headroom) { Remove-Item $headroom -Recurse -Force }
New-Item -ItemType Directory -Force $headroom | Out-Null
$pick = Join-Path $base 'pick'
New-Item -ItemType Directory -Force $pick | Out-Null
# The pipeline panel's fixture: events naming the fixture's own brief and answer by absolute path.
$pipeDir = Join-Path $fx 'pipeline'
$pipeEvents = Join-Path $base 'pipeline-events.jsonl'
(Get-Content (Join-Path $pipeDir 'events.template.jsonl') -Raw -Encoding utf8).Replace('{DIR}', $pipeDir.Replace('\', '\\')).Replace('{NOW}', (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) |
  Set-Content $pipeEvents -Encoding utf8NoBOM -NoNewline
$wall = Join-Path $root 'data\ui-pass\wall.png'
$runs = @(
  @{ n = 'drift' }, @{ n = 'tabs' }, @{ n = 'ui' }, @{ n = 'palette' }, @{ n = 'look' },
  @{ n = 'themes'; env = @{ NOOK_SMOKE_WALLPAPER = $wall; NOOK_SMOKE_DESKTOP_WALLPAPER = $wall; NOOK_SMOKE_RANDOM_WALLPAPER = (Join-Path $root 'data\ref\meme\3567.jpg') } },
  @{ n = 'procmon' }, @{ n = 'links' }, @{ n = 'ime' },
  @{ n = 'agent-fail'; env = @{ NOOK_AGENT_CMD_CODEX = (Join-Path $root 'no-such-agent.exe') } },
  # a/b pairs share a data folder: a saves, b starts from it (b's folder is not cleared).
  @{ n = 'agents-a'; home = 'ag'; fresh = $true; env = @{ NOOK_SMOKE_WORKSPACES = '1'; NOOK_AGENT_CMD_CODEX = "$fx\fake-codex.cmd" } },
  @{ n = 'agents-b'; home = 'ag'; env = @{ NOOK_SMOKE_WORKSPACES = '1'; NOOK_AGENT_CMD_CODEX = "$fx\fake-codex.cmd" } },
  @{ n = 'workspaces-a'; home = 'ws'; fresh = $true; env = @{ NOOK_SMOKE_WORKSPACES = '1'; NOOK_SMOKE_PICK = $pick } },
  @{ n = 'workspaces-b'; home = 'ws'; env = @{ NOOK_SMOKE_WORKSPACES = '1'; NOOK_SMOKE_PICK = $pick } },
  @{ n = 'chat' },
  @{ n = 'statusbar'; env = @{ ANTHROPIC_API_KEY = 'smoke-not-a-key' } },
  # The tab stands in for Claude Code when a room writes to it (its shell, not claude.exe).
  @{ n = 'pipeline'; env = @{ NOOK_PIPELINE_EVENTS = $pipeEvents; NOOK_SMOKE_CLAUDE_EXE = 'pwsh.exe' } },
  @{ n = 'agents' },
  @{ n = 'resets'; env = @{ NOOK_SMOKE_RESETS = '1'; NOOK_CODEX_APP_SERVER = "node $fx\fake-codex-app-server.mjs"; FAKE_RESETS_STATE = (Join-Path $base 'resets-state.json'); FAKE_RESETS_LOG = (Join-Path $base 'resets-log.txt') } }
)
foreach ($r in $runs) {
  if ($Only -and $Only -notcontains $r.n) { continue }
  $home2 = Join-Path $base ($(if ($r.home) { $r.home } else { $r.n }))
  # A smoke of its own (or the first of a pair) starts from an empty data folder.
  if ((-not $r.home -or $r.fresh) -and (Test-Path $home2)) { Remove-Item $home2 -Recurse -Force }
  $out = Join-Path $base "$($r.n).json"
  Remove-Item $out -ErrorAction SilentlyContinue
  # The fake app server keeps its credits in a file: every resets run starts from a fresh one.
  if ($r.n -eq 'resets') { Remove-Item (Join-Path $base 'resets-state.json'), (Join-Path $base 'resets-log.txt') -ErrorAction SilentlyContinue }
  $env2 = @{ NOOK_HOME = $home2 } + $fake
  if ($r.env) { foreach ($k in $r.env.Keys) { $env2[$k] = $r.env[$k] } }
  & (Join-Path $PSScriptRoot 'hidden-run.ps1') -Exe $Exe -ArgLine "--smoke=$($r.n) --smoke-out=$out" -TimeoutSec 150 -Env $env2 | Out-Null
  if (Test-Path $out) {
    $j = Get-Content $out -Raw | ConvertFrom-Json
    $p = if ($j.detail -and $j.detail.problems) { ($j.detail.problems | Select-Object -First 4) -join ' | ' } elseif (-not $j.ok) { ($j.detail | ConvertTo-Json -Compress -Depth 4) } else { '' }
    '{0,-13} {1,-5} {2,6} ms {3}' -f $r.n, $(if ($j.ok) { 'ok' } else { 'FAIL' }), $j.elapsed_ms, $p
  } else { '{0,-13} NO RESULT' -f $r.n }
}
