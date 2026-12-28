#Requires -Version 7
<#
.SYNOPSIS
  Builds mine-native twice, the default build and the company build (`--features company`: no reset credits, no
  pipeline panel or 오케스트레이션 settings, no online wallpapers, no OpenCode usage), and writes a zip of each for a
  GitHub release: the exe, Microsoft's ConPTY (conpty.dll, OpenConsole.exe), the Pretendard font and the licenses.

  Files come only from the builds, the repository and vendor-bin\ (get-conpty.ps1's and get-assets.ps1's checked
  downloads), never from an app folder (data, pictures). The zips are put together in a folder of this run's own
  (removed at the end); in -Out only the two zip files are replaced, nothing else there is touched. Each zip's files
  are checked before it is written, and the exes are checked to be the builds they are named for.

.EXAMPLE
  & native\scripts\package.ps1
  & native\scripts\package.ps1 -Out D:\release
#>
param([string] $Out = (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'data\release'))

$ErrorActionPreference = 'Stop'
# Resolved the way PowerShell itself would (relative to its location).
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out).TrimEnd('\')
$native = Split-Path $PSScriptRoot
$root = Split-Path $native
$manifest = Join-Path $native 'Cargo.toml'
$version = (Select-String -LiteralPath $manifest -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$vendor = Join-Path $root 'vendor-bin'
$conpty = Join-Path $vendor 'conpty-1.25.261109001\pkg'
$font = Join-Path $vendor 'pretendard-1.3.9'

# Path in the zip -> source.
$common = [ordered]@{
  'conpty.dll'                    = Join-Path $conpty 'runtimes\win-x64\native\conpty.dll'
  'OpenConsole.exe'               = Join-Path $conpty 'build\native\runtimes\x64\OpenConsole.exe'
  'assets\PretendardVariable.ttf' = Join-Path $font 'PretendardVariable.ttf'
  'assets\LICENSE-Pretendard.txt' = Join-Path $font 'LICENSE.txt'
  'LICENSE.txt'                   = Join-Path $root 'LICENSE'
}
# The pictures native/src/assets.rs embeds, and their notices.
$artwork = @(
  @{ What = 'icons claude.svg, codex.svg, agy.svg (in the exe): @lobehub/icons, MIT'; File = Join-Path $root 'ui\vendor\LICENSE-lobe-icons.txt' },
  @{ What = 'avatars claude.png, codex.png, agy.png (in the exe): Aynx (lzyxion/aynx, src/lib/assets/app-icons/), MIT'; File = Join-Path $root 'ui\vendor\LICENSE-aynx.txt' }
)
foreach ($f in @($common.Values) + @($artwork.File)) {
  if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { throw "missing $f (run scripts\get-conpty.ps1 and scripts\get-assets.ps1 first)" }
}
foreach ($n in 'conpty.dll', 'OpenConsole.exe') {
  $s = Get-AuthenticodeSignature -LiteralPath $common[$n]
  if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') { throw "${n}: no valid Microsoft signature" }
}

# Every crate the exe is built from, its license and its own license files (one copy of a text many share).
function Write-Licenses([string] $path) {
  $meta = & cargo metadata --offline --format-version 1 --filter-platform x86_64-pc-windows-gnu --manifest-path $manifest | ConvertFrom-Json -Depth 64
  if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed ($LASTEXITCODE)" }
  $used = @{}
  foreach ($n in $meta.resolve.nodes) { $used[$n.id] = $true }
  $sb = [Text.StringBuilder]::new()
  $mit = @'
MIT License

Copyright (c) Microsoft Corporation. All rights reserved.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
'@
  [void]$sb.AppendLine('Third-party software in mine-native').AppendLine()
  [void]$sb.AppendLine('== conpty.dll, OpenConsole.exe: Microsoft.Windows.Console.ConPTY 1.25.261109001 (https://github.com/microsoft/terminal), MIT').AppendLine().AppendLine($mit)
  [void]$sb.AppendLine('== assets\PretendardVariable.ttf: Pretendard 1.3.9 (https://github.com/orioncactus/pretendard), SIL Open Font License 1.1: assets\LICENSE-Pretendard.txt').AppendLine()
  foreach ($a in $artwork) {
    [void]$sb.AppendLine("== $($a.What)").AppendLine().AppendLine((Get-Content -LiteralPath $a.File -Raw).Replace("`r`n", "`n").Trim()).AppendLine()
  }
  [void]$sb.AppendLine('== Rust crates (Cargo.lock). gpui 0.3.0 is built with two changes: build.rs compiles no .rc file on windows-gnu; window.rs treats a file drop as pointer input.').AppendLine()
  $seen = @{}
  $pkgs = $meta.packages | Where-Object { $used[$_.id] -and $_.name -notin 'mine-native', 'nook' } | Sort-Object name, version
  foreach ($p in $pkgs) {
    $lic = if ($p.license) { $p.license } else { 'see repository' }
    [void]$sb.AppendLine("-- $($p.name) $($p.version): $lic$(if ($p.repository) { " ($($p.repository))" })")
    $dir = Split-Path $p.manifest_path
    $files = Get-ChildItem -LiteralPath $dir -File | Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE)' } | Sort-Object Name
    foreach ($f in $files) {
      $t = (Get-Content -LiteralPath $f.FullName -Raw).Replace("`r`n", "`n").Trim()
      if ($seen.ContainsKey($t)) {
        [void]$sb.AppendLine("   $($f.Name): the same text as $($seen[$t])")
      } else {
        $seen[$t] = "$($p.name)'s $($f.Name)"
        [void]$sb.AppendLine("   $($f.Name):").AppendLine().AppendLine($t).AppendLine()
      }
    }
    [void]$sb.AppendLine()
  }
  [IO.File]::WriteAllText($path, $sb.ToString().Replace("`r`n", "`n").Replace("`n", "`r`n"))
  return $pkgs.Count
}

New-Item -ItemType Directory -Force $Out | Out-Null
# This run's own folder: made new here (never an existing one), removed at the end.
$work = Join-Path $Out ".package-$PID-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
New-Item -ItemType Directory $work | Out-Null
try {
  # Each build's exe where cargo says it wrote it (a target set in the environment or config moves it), copied at once
  # into this run's folder: what is checked below is what goes into the zip, whatever builds after.
  $builds = @(
    @{ Name = "mine-native-$version-win-x64"; Target = Join-Path $native 'target'; Features = @() },
    @{ Name = "mine-native-company-$version-win-x64"; Target = Join-Path $native 'target\company'; Features = @('--features', 'company') }
  )
  # The folders of whoever builds it (and with them their user name) stay out of the exes: the compiler writes every
  # source file's path into them. Added after the caller's own flags; of two rules for a path the later one wins.
  $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
  $flagsBefore = $env:CARGO_ENCODED_RUSTFLAGS
  $given = @(if ($flagsBefore) { $flagsBefore -split [char]0x1f } elseif ($env:RUSTFLAGS) { $env:RUSTFLAGS -split '\s+' | Where-Object { $_ } })
  $env:CARGO_ENCODED_RUSTFLAGS = ($given + @("--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=mine")) -join [char]0x1f
  foreach ($b in $builds) {
    $lines = & cargo build --release --offline --manifest-path $manifest --target-dir $b.Target --message-format=json-render-diagnostics @($b.Features)
    if ($LASTEXITCODE -ne 0) { throw "cargo build $($b.Features) failed ($LASTEXITCODE)" }
    $exe = $lines | Where-Object { $_.StartsWith('{') } | ForEach-Object { $_ | ConvertFrom-Json -Depth 32 } |
      Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'mine-native' -and $_.target.kind -contains 'bin' -and $_.executable } |
      Select-Object -Last 1 -ExpandProperty executable
    if (-not $exe -or -not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "cargo named no mine-native.exe for $($b.Name)" }
    $b.Exe = Join-Path $work "$($b.Name).exe"
    Copy-Item -LiteralPath $exe $b.Exe
  }
  $env:CARGO_ENCODED_RUSTFLAGS = $flagsBefore

  # The company exe must not carry the parts it leaves out (their URLs, commands and the group chat's agent); the
  # default exe must (so it is not a company build under the default name). Neither may carry the builder's folders.
  $marks = 'konachan', 'opencode.ai/inference', '/limit-reset', 'mine-chat', 'rateLimitResetCredit/consume'
  # (as UTF-8 and as UTF-16, each byte read as one character, like the exe's below).
  $own = @($env:USERPROFILE, $root) | ForEach-Object { $_; $_.Replace('\', '/') } | ForEach-Object {
    [Text.Encoding]::Latin1.GetString([Text.Encoding]::UTF8.GetBytes($_)); [Text.Encoding]::Latin1.GetString([Text.Encoding]::Unicode.GetBytes($_))
  }
  foreach ($b in $builds) {
    $text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($b.Exe))
    $company = $b.Features.Count -gt 0
    foreach ($m in $own) {
      if ($text.IndexOf($m, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "$($b.Name): the exe has the builder's own folder in it" }
    }
    foreach ($m in $marks) {
      if ($company -and $text.Contains($m)) { throw "the company exe still has '$m'" }
      if (-not $company -and -not $text.Contains($m)) { throw "the default exe has no '$m': not the default build?" }
    }
  }

  # Both exes carry build.rs's resources: the app icon (group 1, which gpui loads; 16 and 256 px) and the manifest.
  if (-not ('MineRsrc' -as [type])) {
    Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class MineRsrc {
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr LoadLibraryExW(string f, IntPtr h, uint flags);
  [DllImport("kernel32.dll")] public static extern bool FreeLibrary(IntPtr m);
  [DllImport("kernel32.dll")] public static extern IntPtr FindResourceW(IntPtr m, IntPtr name, IntPtr type);
  [DllImport("kernel32.dll")] public static extern uint SizeofResource(IntPtr m, IntPtr r);
  [DllImport("kernel32.dll")] public static extern IntPtr LoadResource(IntPtr m, IntPtr r);
  [DllImport("kernel32.dll")] public static extern IntPtr LockResource(IntPtr g);
  [DllImport("user32.dll")] public static extern IntPtr LoadImageW(IntPtr m, IntPtr name, uint type, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool DestroyIcon(IntPtr h);
}
'@
  }
  foreach ($b in $builds) {
    $m = [MineRsrc]::LoadLibraryExW($b.Exe, [IntPtr]::Zero, 0x22) # LOAD_LIBRARY_AS_DATAFILE | AS_IMAGE_RESOURCE
    if ($m -eq [IntPtr]::Zero) { throw "$($b.Name): could not open its resources" }
    try {
      $read = {
        param([int] $type)
        $r = [MineRsrc]::FindResourceW($m, [IntPtr]1, [IntPtr]$type)
        if ($r -eq [IntPtr]::Zero) { return $null }
        $n = [MineRsrc]::SizeofResource($m, $r)
        $bytes = [byte[]]::new($n)
        [Runtime.InteropServices.Marshal]::Copy([MineRsrc]::LockResource([MineRsrc]::LoadResource($m, $r)), $bytes, 0, $n)
        , $bytes
      }
      # The group's own entries (Windows would scale one image to any size asked): 6-byte header, 14 bytes each.
      $group = & $read 14
      if (-not $group -or $group.Length -lt 6) { throw "$($b.Name): no icon group 1" }
      # Square images only (width byte = height byte).
      $sizes = foreach ($i in 0..([BitConverter]::ToUInt16($group, 4) - 1)) {
        $w = $group[6 + 14 * $i]
        if ($w -eq $group[7 + 14 * $i]) { if ($w -eq 0) { 256 } else { $w } }
      }
      foreach ($px in 16, 20, 24, 32, 48, 256) {
        if ($sizes -notcontains $px) { throw "$($b.Name): the icon has no $px px image ($($sizes -join ', '))" }
        $h = [MineRsrc]::LoadImageW($m, [IntPtr]1, 1, $px, $px, 0) # IMAGE_ICON
        if ($h -eq [IntPtr]::Zero) { throw "$($b.Name): the $px px icon does not load" }
        [void][MineRsrc]::DestroyIcon($h)
      }
      $bytes = & $read 24
      if (-not $bytes) { throw "$($b.Name): no manifest" }
      $xml = [Text.Encoding]::UTF8.GetString($bytes)
      foreach ($w in 'permonitorv2', 'SegmentHeap', '6595b64144ccf1df') {
        if (-not $xml.Contains($w)) { throw "$($b.Name): the manifest has no $w" }
      }
    } finally { [void][MineRsrc]::FreeLibrary($m) }
  }

  $licenses = Join-Path $work 'THIRD-PARTY-LICENSES.txt'
  $crates = Write-Licenses $licenses
  $want = @('mine-native.exe', 'THIRD-PARTY-LICENSES.txt') + $common.Keys | Sort-Object
  foreach ($b in $builds) {
    $stage = Join-Path $work $b.Name
    New-Item -ItemType Directory $stage | Out-Null
    New-Item -ItemType Directory (Join-Path $stage 'assets') | Out-Null
    Copy-Item -LiteralPath $b.Exe (Join-Path $stage 'mine-native.exe')
    Copy-Item -LiteralPath $licenses (Join-Path $stage 'THIRD-PARTY-LICENSES.txt')
    foreach ($k in $common.Keys) { Copy-Item -LiteralPath $common[$k] (Join-Path $stage $k) }
    $full = (Get-Item -LiteralPath $stage).FullName
    $have = Get-ChildItem -LiteralPath $full -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($full.Length + 1) } | Sort-Object
    if (Compare-Object $want $have) { throw "$($b.Name): files are not the expected ones: $($have -join ', ')" }
    $tmp = Join-Path $work "$($b.Name).zip"
    Compress-Archive -LiteralPath $stage -DestinationPath $tmp
    # Only a zip file of that name is replaced in -Out.
    $zip = Join-Path $Out "$($b.Name).zip"
    if (Test-Path -LiteralPath $zip -PathType Container) { throw "$zip is a folder; not replaced" }
    Move-Item -LiteralPath $tmp -Destination $zip -Force
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
    '{0}.zip  {1:N1} MB  sha256 {2}' -f $b.Name, ((Get-Item -LiteralPath $zip).Length / 1MB), $hash
  }
  "licenses of $crates crates; exes checked; zips in $Out"
}
finally {
  if (Test-Path variable:flagsBefore) { $env:CARGO_ENCODED_RUSTFLAGS = $flagsBefore }
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
