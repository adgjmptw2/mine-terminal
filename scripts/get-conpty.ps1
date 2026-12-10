<#
.SYNOPSIS
  Puts Microsoft's ConPTY (the one Windows Terminal ships: conpty.dll + OpenConsole.exe, MIT) next to mine.exe.
  mine uses it instead of Windows 10's built-in one, which leaks a handle per tab and is about 4-5x slower on big
  output (measured 12/08).

  Downloads the pinned NuGet package, checks it against nuget.org's published SHA-512, checks both files are signed
  by Microsoft, and copies the x64 files into -Dest.

.EXAMPLE
  & scripts\get-conpty.ps1 -Dest D:\nook\app
#>
param(
  [Parameter(Mandatory)] [string] $Dest,
  [string] $Version = '1.25.261109001',
  [string] $Cache = (Join-Path (Split-Path $PSScriptRoot) 'vendor-bin')
)

$ErrorActionPreference = 'Stop'
$id = 'microsoft.windows.console.conpty'
$dir = Join-Path $Cache "conpty-$Version"
$pkg = Join-Path $dir 'pkg.nupkg'
New-Item -ItemType Directory -Force $dir | Out-Null
if (-not (Test-Path $pkg)) {
  Invoke-WebRequest -UseBasicParsing "https://api.nuget.org/v3-flatcontainer/$id/$Version/$id.$Version.nupkg" -OutFile $pkg
}

# The package hash nuget.org publishes for this version.
$leaf = Invoke-RestMethod "https://api.nuget.org/v3/registration5-semver1/$id/$Version.json"
$catalog = Invoke-RestMethod $leaf.catalogEntry
$bytes = [IO.File]::ReadAllBytes($pkg)
$mine = [Convert]::ToBase64String([Security.Cryptography.SHA512]::Create().ComputeHash($bytes))
if ($catalog.packageHashAlgorithm -ne 'SHA512' -or $catalog.packageHash -ne $mine) {
  Remove-Item $pkg
  throw "package hash does not match nuget.org's; not used"
}
if ($catalog.authors -ne 'Microsoft') { throw "unexpected package authors: $($catalog.authors)" }

$x = Join-Path $dir 'pkg'
if (-not (Test-Path $x)) { Expand-Archive -Path $pkg -DestinationPath $x }
$files = @(
  (Join-Path $x 'runtimes\win-x64\native\conpty.dll'),
  (Join-Path $x 'build\native\runtimes\x64\OpenConsole.exe')
)
foreach ($f in $files) {
  $sig = Get-AuthenticodeSignature $f
  if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch '^CN=Microsoft Corporation,') {
    throw "$f is not validly signed by Microsoft ($($sig.Status), $($sig.SignerCertificate.Subject))"
  }
}
New-Item -ItemType Directory -Force $Dest | Out-Null
foreach ($f in $files) { Copy-Item $f $Dest -Force }
"ConPTY $Version (Microsoft, MIT, signature valid) -> $Dest"
