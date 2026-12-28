<#
.SYNOPSIS
  mine-native's private working set (Task Manager's "Memory") with one idle pwsh tab, and its idle CPU, on a hidden
  desktop. Uses mine's privws reader (cargo build --release --example privws in the repository).
  -Smoke pipeline-idle-typing / pipeline-idle-still: the same with the pipeline panel open on a room (someone typing or
  not), reading a copy of the test log.
#>
param([string] $Exe = (Join-Path (Split-Path $PSScriptRoot) 'target\release\mine-native.exe'), [int] $Runs = 2, [int] $IdleSec = 20, [string] $Smoke = '')
$root = Split-Path (Split-Path $PSScriptRoot)
. (Join-Path $root 'scripts\hidden-desktop.ps1')
$privws = Join-Path $root 'target\release\examples\privws.exe'
# No usage readers (Headroom, OpenCode, Codex): nothing real runs while measuring. Put back afterwards (the
# variable would stay in this PowerShell and turn off a resets smoke run after it).
$noReaders = $env:NOOK_NO_READERS
$env:NOOK_NO_READERS = '1'
try {
foreach ($i in 1..$Runs) {
  $env:NOOK_HOME = Join-Path $root "data\regress-native\measure$i"
  $arg = "--exit-after=$((8 + $IdleSec + 2) * 1000)"
  if ($Smoke) {
    # A smoke that opens the panel: its own folder (marked as a test's) and a copy of the test log, never the real one.
    New-Item -ItemType Directory -Force $env:NOOK_HOME | Out-Null
    Set-Content (Join-Path $env:NOOK_HOME 'smoke-home') 'measure.ps1'
    $fxp = Join-Path $root 'tests\fixtures\pipeline'
    $copy = Join-Path $env:NOOK_HOME 'events.jsonl'
    $text = [IO.File]::ReadAllText((Join-Path $fxp 'events.template.jsonl')).Replace('{DIR}', $fxp.Replace('\', '\\')).Replace('{NOW}', (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'))
    [IO.File]::WriteAllText($copy, $text, (New-Object Text.UTF8Encoding $false))
    $env:NOOK_PIPELINE_EVENTS = $copy
    $arg = "--smoke=$Smoke $arg"
  }
  $h = Start-Hidden -ExePath $Exe -ArgLine $arg
  try {
    Start-Sleep -Seconds 8
    $p = Get-Process -Id $h.Pid
    $cpu0 = $p.TotalProcessorTime.TotalMilliseconds
    Start-Sleep -Seconds $IdleSec
    $p.Refresh()
    $cpu = [int]($p.TotalProcessorTime.TotalMilliseconds - $cpu0)
    $kb = [long]((& $privws "$($h.Pid)") -split ' ')[1]
    "run $i : mine-native $([math]::Round($kb/1KB,1)) MB, idle CPU $cpu ms / $IdleSec s"
    $null = Wait-Hidden $h 20
  } finally { Stop-Hidden $h }
}
} finally { $env:NOOK_NO_READERS = $noReaders; if ($Smoke) { Remove-Item Env:NOOK_PIPELINE_EVENTS -ErrorAction SilentlyContinue } }
