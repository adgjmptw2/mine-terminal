<#
.SYNOPSIS
  Starts mine on a hidden desktop, lets it sit idle, then reports the private working set (Task Manager's
  "memory" column) of mine.exe, its WebView2 processes and its shells, plus idle CPU time. Then ends it.

.EXAMPLE
  & scripts\measure.ps1 -Exe target\release\mine.exe -IdleSec 15
#>
param(
  [Parameter(Mandatory)] [string] $Exe,
  [string] $ArgLine = '',
  [int] $SettleSec = 8,
  [int] $IdleSec = 15,
  [string] $NookHome = (Join-Path (Split-Path $PSScriptRoot) 'data\measure'),
  # Built by `cargo build --release --example privws`.
  [string] $PrivWs = (Join-Path (Split-Path $PSScriptRoot) 'target\release\examples\privws.exe')
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'hidden-desktop.ps1')

$exePath = (Resolve-Path $Exe).Path
if (-not (Test-Path $PrivWs)) { throw "$PrivWs is missing: cargo build --release --example privws" }
New-Item -ItemType Directory -Force $NookHome | Out-Null
$env:NOOK_HOME = $NookHome
$env:NOOK_LOG = '1'
Remove-Item (Join-Path $NookHome 'nook.log') -ErrorAction SilentlyContinue

$h = Start-Hidden -ExePath $exePath -ArgLine $ArgLine
try {
  Start-Sleep -Seconds $SettleSec

  function Get-Tree([int] $root) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name
    $ids = [System.Collections.Generic.HashSet[int]]::new()
    [void]$ids.Add($root)
    do {
      $added = $false
      foreach ($p in $all) {
        if ($ids.Contains([int]$p.ParentProcessId) -and $ids.Add([int]$p.ProcessId)) { $added = $true }
      }
    } while ($added)
    $all | Where-Object { $ids.Contains([int]$_.ProcessId) }
  }

  $tree = Get-Tree $h.Pid
  $cpu0 = @{}
  foreach ($p in $tree) { $gp = Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue; if ($gp) { $cpu0[$p.ProcessId] = $gp.TotalProcessorTime.TotalMilliseconds } }
  Start-Sleep -Seconds $IdleSec
  $tree = Get-Tree $h.Pid
  # Private working set (Task Manager's "Memory") from mine's own reader: WMI's performance classes can hang.
  $wsByPid = @{}
  foreach ($line in & $PrivWs (($tree | ForEach-Object { $_.ProcessId }) -join ',')) {
    $a = $line -split ' '
    $wsByPid[[int]$a[0]] = [long]$a[1] * 1KB
  }
  $rows = foreach ($p in $tree) {
    $ws = $wsByPid[[int]$p.ProcessId]
    $gp = Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue
    $cpu = if ($gp -and $cpu0.ContainsKey($p.ProcessId)) { $gp.TotalProcessorTime.TotalMilliseconds - $cpu0[$p.ProcessId] } else { $null }
    $group = switch -Regex ($p.Name) { '^(mine|nook)' { 'mine' } '^msedgewebview2' { 'webview2' } default { 'shell' } }
    [pscustomobject]@{ Group = $group; Name = $p.Name; Pid = $p.ProcessId; PrivateMB = [math]::Round($ws / 1MB, 1); IdleCpuMs = if ($null -ne $cpu) { [int]$cpu } else { '' } }
  }
  $rows | Sort-Object Group, Name | Format-Table -AutoSize | Out-String -Width 160
  foreach ($g in 'mine', 'webview2', 'shell') {
    $sel = $rows | Where-Object Group -eq $g
    "{0,-9} {1,3} procs  {2,7:N1} MB  idle CPU {3} ms / {4} s" -f $g, @($sel).Count, (($sel | Measure-Object PrivateMB -Sum).Sum), (($sel | Where-Object { $_.IdleCpuMs -ne '' } | Measure-Object IdleCpuMs -Sum).Sum), $IdleSec
  }
  "total     {0,7:N1} MB" -f (($rows | Measure-Object PrivateMB -Sum).Sum)
  Get-Content (Join-Path $NookHome 'nook.log') -ErrorAction SilentlyContinue | Select-String 'shown after'
}
finally {
  Stop-Hidden $h
}
