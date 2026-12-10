<#
.SYNOPSIS
  Copies the committed tree (HEAD) to the public repository's folder, without the private working notes (plan/).
  Then commit and push there by hand.

  Everything is unpacked next to the destination first; the destination (all but its .git) is replaced only after
  that worked, and any failing step stops the script.

.EXAMPLE
  & scripts\export-public.ps1 -Dest D:\mine-terminal
#>
param([Parameter(Mandatory)] [string] $Dest)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Split-Path -Parent $PSScriptRoot)).ProviderPath.TrimEnd('\')
# Resolved the way PowerShell itself would (relative to its location, ~, a drive-less \path); native programs would
# read a relative path differently.
$Dest = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Dest).TrimEnd('\')
if ($Dest -ieq $repo -or $Dest.StartsWith("$repo\", [StringComparison]::OrdinalIgnoreCase) -or $repo.StartsWith("$Dest\", [StringComparison]::OrdinalIgnoreCase)) {
  throw "Dest must be outside the repository: $Dest"
}
$parent = Split-Path -Parent $Dest
if (-not (Test-Path -LiteralPath $parent)) { throw "No folder $parent" }
$stage = Join-Path $parent (".{0}.export-{1}" -f (Split-Path -Leaf $Dest), $PID)
$tar = "$stage.tar"
$tarExe = Join-Path $env:SystemRoot 'System32\tar.exe'
try {
  git -C $repo archive --format=tar -o $tar HEAD
  if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $tar)) { throw "git archive failed ($LASTEXITCODE)" }
  New-Item -ItemType Directory $stage | Out-Null
  & $tarExe -xf $tar -C $stage
  if ($LASTEXITCODE -ne 0) { throw "tar failed ($LASTEXITCODE)" }
  Remove-Item -LiteralPath (Join-Path $stage 'plan') -Recurse -Force -ErrorAction SilentlyContinue
  $n = (Get-ChildItem -LiteralPath $stage -Recurse -File -Force).Count
  if ($n -lt 10) { throw "only $n files unpacked; nothing replaced" }
  if (-not (Test-Path -LiteralPath $Dest)) { New-Item -ItemType Directory $Dest | Out-Null }
  Get-ChildItem -LiteralPath $Dest -Force | Where-Object { $_.Name -ne '.git' } | Remove-Item -Recurse -Force
  Get-ChildItem -LiteralPath $stage -Force | Move-Item -Destination $Dest
  Write-Output "exported $n files from $(git -C $repo rev-parse --short HEAD) to $Dest (plan/ left out)"
}
finally {
  Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $tar -Force -ErrorAction SilentlyContinue
}
