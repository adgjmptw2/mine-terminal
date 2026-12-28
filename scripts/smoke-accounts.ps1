<#
.SYNOPSIS
  Account smoke test with a fake home and a fake Headroom folder (the real ~/.claude and Headroom files are never
  used). Runs mine --smoke=accounts on a hidden desktop, then checks the new account folder on disk.

.EXAMPLE
  & scripts\smoke-accounts.ps1 -Exe target\debug\mine.exe
#>
param([string] $Exe = 'target\debug\mine.exe', [string] $Root = (Join-Path (Split-Path $PSScriptRoot) 'data\smoke-acc'))

$ErrorActionPreference = 'Stop'
$exePath = (Resolve-Path $Exe).Path
if (Test-Path $Root) {
  # Junctions in here point only inside $Root (the fake home); PowerShell 7 removes a junction, not its target.
  Remove-Item $Root -Recurse -Force
}
$home2 = Join-Path $Root 'home'
$claude = Join-Path $home2 '.claude'
New-Item -ItemType Directory -Force (Join-Path $claude 'skills'), (Join-Path $claude 'projects\p\memory'), (Join-Path $home2 '.codex') | Out-Null
Set-Content (Join-Path $claude 'skills\s.md') 'skill'
Set-Content (Join-Path $claude 'projects\p\memory\MEMORY.md') 'memo'
Set-Content (Join-Path $claude 'CLAUDE.md') 'rules'
Set-Content (Join-Path $claude 'settings.json') '{"model":"a"}'
Set-Content (Join-Path $claude '.credentials.json') '{"fake":"never copy me"}'
Set-Content (Join-Path $home2 '.claude.json') '{"projects":{"D:/x":{"hasTrustDialogAccepted":true}},"oauthAccount":{"emailAddress":"fake@example.invalid"}}'
$out = Join-Path $Root 'result.json'
# A second workspace's folder (the folder picker's answer in smoke runs).
$ws2 = Join-Path $Root 'ws2'
New-Item -ItemType Directory -Force $ws2 | Out-Null

& (Join-Path $PSScriptRoot 'hidden-run.ps1') -Exe $exePath -ArgLine "--smoke=accounts --smoke-out=$out" -TimeoutSec 120 -Env @{
  NOOK_HOME = (Join-Path $Root 'mine'); HEADROOM_HOME = (Join-Path $Root 'headroom'); USERPROFILE = $home2; NOOK_LOG = '1'
  NOOK_SMOKE_PICK = $ws2
  # A usage chip click opens an agent tab: fake agents only (never the real tools).
  NOOK_AGENT_CMD_CLAUDE = "node $(Split-Path $PSScriptRoot)\tests\fixtures\fake-agent.mjs claude"
  NOOK_AGENT_CMD_CODEX = "node $(Split-Path $PSScriptRoot)\tests\fixtures\fake-agent.mjs codex"
  NOOK_AGENT_CMD_AGY = "node $(Split-Path $PSScriptRoot)\tests\fixtures\fake-agent.mjs agy"
  NOOK_AGENT_CMD_OPENCODE = "node $(Split-Path $PSScriptRoot)\tests\fixtures\fake-agent.mjs opencode"
} | Out-Null

$problems = @()
if (-not (Test-Path $out)) { $problems += 'no result file' }
else {
  $j = Get-Content $out -Raw | ConvertFrom-Json
  if (-not $j.ok) { $problems += "page: $($j.detail | ConvertTo-Json -Compress -Depth 4)" }
}
$acct = Join-Path $Root 'mine\accounts\claude-smoke'
$skills = Get-Item (Join-Path $acct 'skills') -ErrorAction SilentlyContinue
if (-not $skills -or $skills.LinkType -ne 'Junction') { $problems += 'skills is not a junction' }
elseif ((Get-Content (Join-Path $acct 'skills\s.md') -Raw).Trim() -ne 'skill') { $problems += 'junction does not reach the skill' }
if ((Get-Content (Join-Path $acct 'projects\p\memory\MEMORY.md') -Raw -ErrorAction SilentlyContinue).Trim() -ne 'memo') { $problems += 'memory not shared' }
if ((Get-Content (Join-Path $acct 'CLAUDE.md') -Raw -ErrorAction SilentlyContinue) -ne "@~/.claude/CLAUDE.md`n") { $problems += 'CLAUDE.md is not the import line' }
if (Test-Path (Join-Path $acct '.credentials.json')) { $problems += 'credentials were copied' }
$cj = Get-Content (Join-Path $acct '.claude.json') -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json
if (-not $cj -or ($cj.PSObject.Properties.Name -join ',') -ne 'projects') { $problems += ".claude.json keys: $($cj.PSObject.Properties.Name -join ',')" }
$toml = Get-Content (Join-Path $Root 'headroom\accounts.toml') -Raw -ErrorAction SilentlyContinue
if ($toml -notmatch 'name = "default"' -or $toml -notmatch 'name = "smoke"') { $problems += "accounts.toml: $toml" }
if ((Get-Content (Join-Path $claude 'skills\s.md') -Raw).Trim() -ne 'skill') { $problems += 'the source skill changed' }

if ($problems.Count) { "FAIL"; $problems } else { "OK accounts smoke ($((Get-Content $out -Raw | ConvertFrom-Json).elapsed_ms) ms)" }
