<#
.SYNOPSIS
  Puts the Pretendard variable font (OFL-1.1, https://github.com/orioncactus/pretendard) next to mine.exe in
  assets\. mine's page uses it for its own text (not the terminal); without it the page uses Segoe UI. The TTF is
  the same font for mine-native (DirectWrite does not read woff2).

  Downloads the pinned file once into vendor-bin\, checks its SHA-256, and copies it and the license into -Dest\assets.

.EXAMPLE
  & scripts\get-assets.ps1 -Dest D:\nook\app
#>
param(
  [Parameter(Mandatory)] [string] $Dest,
  [string] $Cache = (Join-Path (Split-Path $PSScriptRoot) 'vendor-bin')
)

$ErrorActionPreference = 'Stop'
$version = '1.3.9'
$base = "https://cdn.jsdelivr.net/gh/orioncactus/pretendard@v$version"
$files = @(
  @{ Name = 'PretendardVariable.woff2'; Url = "$base/packages/pretendard/dist/web/variable/woff2/PretendardVariable.woff2";
     Sha256 = '9599f12fd42fc0bce1cd50b47a0c022e108d7aa64dd0d1bb0ed44f3282d900b4' },
  @{ Name = 'PretendardVariable.ttf'; Url = "$base/packages/pretendard/dist/public/variable/PretendardVariable.ttf";
     Sha256 = '3090ccde0442bb347aa7685d9ba8b17436a60682df6e8f92a9a670de14056e22' },
  @{ Name = 'LICENSE.txt'; Url = "$base/LICENSE"; Sha256 = $null }
)
$dir = Join-Path $Cache "pretendard-$version"
New-Item -ItemType Directory -Force $dir | Out-Null
foreach ($f in $files) {
  $path = Join-Path $dir $f.Name
  if (-not (Test-Path $path)) { Invoke-WebRequest -UseBasicParsing $f.Url -OutFile $path }
  if ($f.Sha256) {
    $hash = (Get-FileHash -Algorithm SHA256 $path).Hash.ToLowerInvariant()
    if ($hash -ne $f.Sha256) {
      Remove-Item $path
      throw "$($f.Name): SHA-256 $hash is not the pinned one; not used"
    }
  }
}
$out = Join-Path $Dest 'assets'
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item (Join-Path $dir 'PretendardVariable.woff2') $out -Force
Copy-Item (Join-Path $dir 'PretendardVariable.ttf') $out -Force
Copy-Item (Join-Path $dir 'LICENSE.txt') (Join-Path $out 'LICENSE-Pretendard.txt') -Force
"Pretendard $version (OFL-1.1, SHA-256 ok) -> $out"
