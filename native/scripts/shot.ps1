<#
.SYNOPSIS
  A screenshot of mine-native on a hidden desktop (PrintWindow), for checking how it draws without showing a window.
  Run with Windows PowerShell 5.1 (System.Drawing): powershell.exe -File native\scripts\shot.ps1
#>
param([string] $Exe = (Join-Path (Split-Path $PSScriptRoot) 'target\release\mine-native.exe'),
      [string] $Png = (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'data\regress-native\shot.png'),
      [string] $Smoke = 'echo', [int] $ShotAfter = 4)
. (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'scripts\hidden-desktop.ps1')
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System; using System.Drawing; using System.Drawing.Imaging; using System.Runtime.InteropServices;
public static class NativeShot {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumDesktopWindows(IntPtr desk, EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
  [StructLayout(LayoutKind.Sequential)] struct RECT { public int L, T, R, B; }
  public static string Take(IntPtr desk, uint pid, string path) {
    IntPtr found = IntPtr.Zero; int best = 0;
    EnumDesktopWindows(desk, (h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { RECT q; GetWindowRect(h, out q); int a = (q.R - q.L) * (q.B - q.T); if (a > best) { best = a; found = h; } } return true; }, IntPtr.Zero);
    if (found == IntPtr.Zero) return "no window";
    RECT r; GetWindowRect(found, out r);
    int w = r.R - r.L, hgt = r.B - r.T;
    using (var bmp = new Bitmap(w, hgt)) { using (var g = Graphics.FromImage(bmp)) { IntPtr dc = g.GetHdc(); bool ok = PrintWindow(found, dc, 2); g.ReleaseHdc(dc); if (!ok) return "PrintWindow failed"; } bmp.Save(path, ImageFormat.Png); }
    return "saved " + w + "x" + hgt;
  }
}
'@
$home2 = Join-Path (Split-Path $Png) 'shot-home'
New-Item -ItemType Directory -Force $home2 | Out-Null
$env:NOOK_HOME = $home2
$h = Start-Hidden -ExePath $Exe -ArgLine "--smoke=$Smoke --exit-after=12000"
try { Start-Sleep -Seconds $ShotAfter; [NativeShot]::Take($h.Desk, [uint32]$h.Pid, $Png); $null = Wait-Hidden $h 15 } finally { Stop-Hidden $h }
