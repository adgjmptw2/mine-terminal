<#
.SYNOPSIS
  Runs a program on a private, never-shown desktop and waits for it, so GUI tests put no window on the user's
  screen. Prints the exit code.

.EXAMPLE
  & scripts\hidden-run.ps1 -Exe target\debug\mine.exe -ArgLine '--smoke=drift --smoke-out=D:\nook\data\smoke\drift.json' -TimeoutSec 120 -Env @{ NOOK_HOME = 'D:\nook\data\smoke' }
#>
param(
  [Parameter(Mandatory)] [string] $Exe,
  [string] $ArgLine = '',
  [int] $TimeoutSec = 120,
  [hashtable] $Env = @{}
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'hidden-desktop.ps1')
# Remember the caller's values (or that there was none) and put them back afterwards.
$before = @{}
foreach ($k in $Env.Keys) {
  $before[$k] = if (Test-Path "env:$k") { (Get-Item "env:$k").Value } else { $null }
  Set-Item -Path "env:$k" -Value ([string]$Env[$k])
}
$sw = [Diagnostics.Stopwatch]::StartNew()
$h = $null
try {
  $h = Start-Hidden -ExePath (Resolve-Path $Exe).Path -ArgLine $ArgLine
  $code = Wait-Hidden $h $TimeoutSec
  if ($null -eq $code) { Write-Output "timeout after $TimeoutSec s (killed)" }
  else { Write-Output "pid $($h.Pid) exit $code in $([int]$sw.Elapsed.TotalMilliseconds) ms" }
}
finally {
  if ($h) { Stop-Hidden $h }
  # Removed, not set to "" (PowerShell turns $null into "" for a .NET string argument, and "" is still "set").
  foreach ($k in $Env.Keys) {
    if ($null -eq $before[$k]) { Remove-Item -Path "env:$k" -ErrorAction SilentlyContinue }
    else { Set-Item -Path "env:$k" -Value $before[$k] }
  }
}
