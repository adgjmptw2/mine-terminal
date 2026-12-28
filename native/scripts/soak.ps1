<#
.SYNOPSIS
  A shell printing without end for -Minutes on a hidden desktop: mine-native's private memory (it must level off once
  the scrollback is full) and CPU every 30 s. Uses mine's privws reader (cargo build --release --example privws in the repository).
  12/15: 56.2 MB flat for 5 minutes (24 MB idle; the scrollback fills in 10 s).
#>
param([int] $Minutes = 5)
$root = Split-Path (Split-Path $PSScriptRoot)
. (Join-Path $root 'scripts\hidden-desktop.ps1')
$privws = Join-Path $root 'target\release\examples\privws.exe'
$env:NOOK_HOME = Join-Path $root 'data\regress-native\soak'
if (Test-Path $env:NOOK_HOME) { Remove-Item $env:NOOK_HOME -Recurse -Force }
New-Item -ItemType Directory -Force $env:NOOK_HOME | Out-Null
Set-Content (Join-Path $env:NOOK_HOME 'smoke-home') 'soak.ps1'
$env:NOOK_NO_READERS = '1'
$h = Start-Hidden -ExePath (Join-Path $root 'native\target\release\mine-native.exe') -ArgLine "--smoke=idle-soak --exit-after=$((($Minutes * 60) + 20) * 1000)"
try {
  Start-Sleep -Seconds 10
  $p = Get-Process -Id $h.Pid
  for ($t = 0; $t -le $Minutes * 60; $t += 30) {
    $p.Refresh()
    $kb = [long]((& $privws "$($h.Pid)") -split ' ')[1]
    "t=$t s  mine-native $([math]::Round($kb/1KB,1)) MB  cpu $([int]$p.TotalProcessorTime.TotalSeconds) s"
    Start-Sleep -Seconds 30
  }
  $null = Wait-Hidden $h 60
} finally { Stop-Hidden $h }
