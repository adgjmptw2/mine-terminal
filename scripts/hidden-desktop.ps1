# Dot-source helper: start a program on a private desktop that is never shown, and clean up afterwards.
#   . scripts\hidden-desktop.ps1; $h = Start-Hidden -ExePath C:\x.exe -ArgLine '--a'; ...; Stop-Hidden $h

if (-not ('NookHidden.Desk' -as [type])) {
  Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace NookHidden {
  public static class Desk {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct STARTUPINFO {
      public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
      public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
      public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern IntPtr CreateDesktopW(string name, IntPtr dev, IntPtr mode, uint flags, uint access, IntPtr sa);
    [DllImport("user32.dll", SetLastError = true)] public static extern bool CloseDesktop(IntPtr h);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool CreateProcessW(string app, System.Text.StringBuilder cmd, IntPtr pa, IntPtr ta, bool inherit,
      uint flags, IntPtr env, string cwd, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
    [DllImport("kernel32.dll")] public static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [DllImport("kernel32.dll")] public static extern bool GetExitCodeProcess(IntPtr h, out uint code);
    [DllImport("kernel32.dll")] public static extern bool TerminateProcess(IntPtr h, uint code);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
  }
}
'@
}

function Start-Hidden([string] $ExePath, [string] $ArgLine = '') {
  $name = "nook-test-$PID-$([Environment]::TickCount)"
  $desk = [NookHidden.Desk]::CreateDesktopW($name, [IntPtr]::Zero, [IntPtr]::Zero, 0, 0x01FF, [IntPtr]::Zero)
  if ($desk -eq [IntPtr]::Zero) { throw "CreateDesktop failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
  $si = New-Object NookHidden.Desk+STARTUPINFO
  $si.cb = [Runtime.InteropServices.Marshal]::SizeOf($si)
  $si.lpDesktop = "WinSta0\$name"
  $pi = New-Object NookHidden.Desk+PROCESS_INFORMATION
  $cmd = New-Object System.Text.StringBuilder ('"' + $ExePath + '" ' + $ArgLine)
  $ok = [NookHidden.Desk]::CreateProcessW([NullString]::Value, $cmd, [IntPtr]::Zero, [IntPtr]::Zero, $false, 0, [IntPtr]::Zero, (Split-Path $ExePath), [ref]$si, [ref]$pi)
  if (-not $ok) {
    $err = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    [NookHidden.Desk]::CloseDesktop($desk) | Out-Null
    throw "CreateProcess failed: $err"
  }
  [NookHidden.Desk]::CloseHandle($pi.hThread) | Out-Null
  [pscustomobject]@{ Desk = $desk; Process = $pi.hProcess; Pid = $pi.dwProcessId }
}

function Wait-Hidden($h, [int] $TimeoutSec) {
  $r = [NookHidden.Desk]::WaitForSingleObject($h.Process, [uint32]($TimeoutSec * 1000))
  if ($r -ne 0) { return $null }
  $code = 0
  [NookHidden.Desk]::GetExitCodeProcess($h.Process, [ref]$code) | Out-Null
  return $code
}

function Stop-Hidden($h) {
  if ([NookHidden.Desk]::WaitForSingleObject($h.Process, 0) -ne 0) {
    [NookHidden.Desk]::TerminateProcess($h.Process, 99) | Out-Null
    [NookHidden.Desk]::WaitForSingleObject($h.Process, 5000) | Out-Null
  }
  [NookHidden.Desk]::CloseHandle($h.Process) | Out-Null
  # Child shells and WebView2 notice their host is gone; give them a moment before the desktop goes.
  Start-Sleep -Milliseconds 800
  [NookHidden.Desk]::CloseDesktop($h.Desk) | Out-Null
}
