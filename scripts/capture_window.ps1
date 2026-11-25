# Capture a window's on-screen pixels to PNG (window title substring match).
# GPU-rendered windows (wgpu/Bevy) often fail PrintWindow -> black, so this
# brings the window to the foreground and copies the screen rect instead.
# Usage: pwsh scripts/capture_window.ps1 -TitleLike "rgx workbench" -Out shot.png
#          [-ProcessId N] [-Hwnd <hwnd>]   (-Hwnd captures that exact window)
# Non-zero exit = window not found or capture failed.

param(
    [Parameter(Mandatory)][string]$TitleLike,
    [Parameter(Mandatory)][string]$Out,
    [int]$ProcessId = 0,
    [IntPtr]$Hwnd = 0
)

$ErrorActionPreference = "Stop"

# 锁屏哨兵：锁屏时 CopyFromScreen 会静默抓到锁屏壁纸（一次假出图教训）。
# LogonUI 进程在场 = 工作站已锁/在登录界面。
if (Get-Process LogonUI -ErrorAction SilentlyContinue) {
    Write-Host "capture: workstation is locked (LogonUI present) - refusing to capture"
    exit 1
}

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class Win32Cap {
    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder s, int n);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hWnd, int attr, out RECT rect, int size);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }

    // Find this pid's visible window whose title contains `like` (case-insensitive).
    // Get-Process.MainWindowHandle is a z-order heuristic and can resolve to the
    // untitled Winit event window; match by title text instead.
    public static IntPtr FindTitledWindow(uint pid, string like) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint wpid;
            GetWindowThreadProcessId(h, out wpid);
            if (wpid == pid && IsWindowVisible(h)) {
                var sb = new StringBuilder(256);
                GetWindowTextW(h, sb, 256);
                if (sb.ToString().IndexOf(like, StringComparison.OrdinalIgnoreCase) >= 0) {
                    found = h;
                    return false;
                }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
"@

if ($Hwnd -ne 0) {
    if (-not [Win32Cap]::IsWindow($Hwnd)) {
        Write-Host "capture: -Hwnd $Hwnd is not a window"
        exit 1
    }
} else {
    # Window may still be under construction (Bevy cold start ~3-4s here); retry
    # up to 15s instead of failing on the first look (2026-11-24 race lesson).
    $deadline = (Get-Date).AddSeconds(15)
    while ($true) {
        if ($ProcessId -gt 0) {
            $Hwnd = [Win32Cap]::FindTitledWindow([uint32]$ProcessId, $TitleLike)
        } else {
            $proc = Get-Process | Where-Object { $_.MainWindowTitle -like "*$TitleLike*" } | Select-Object -First 1
            if ($proc) { $Hwnd = [IntPtr]$proc.MainWindowHandle }
        }
        if ($Hwnd -ne 0) { break }
        if ((Get-Date) -gt $deadline) {
            Write-Host "capture: no window matching '$TitleLike' within 15s"
            exit 1
        }
        Start-Sleep -Milliseconds 200
    }
}
$hwnd = $Hwnd
if ([Win32Cap]::IsIconic($hwnd)) { [Win32Cap]::ShowWindow($hwnd, 9) | Out-Null }  # SW_RESTORE
[Win32Cap]::SetForegroundWindow($hwnd) | Out-Null
Start-Sleep -Milliseconds 600   # let the GPU present a fresh frame after focus

$rect = New-Object Win32Cap+RECT
# DWMWA_EXTENDED_FRAME_BOUNDS (9) = visible bounds; GetWindowRect on Win10/11
# inflates by the invisible drop-shadow frame (happened once: captured margins).
$dwmOk = [Win32Cap]::DwmGetWindowAttribute($hwnd, 9, [ref]$rect, 16) -eq 0
if (-not $dwmOk) {
    if (-not [Win32Cap]::GetWindowRect($hwnd, [ref]$rect)) {
        Write-Host "capture: GetWindowRect failed"
        exit 1
    }
}
$w = $rect.Right - $rect.Left
$h = $rect.Bottom - $rect.Top
if ($w -le 0 -or $h -le 0) {
    Write-Host "capture: bad window rect ${w}x${h}"
    exit 1
}

$bmp = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($rect.Left, $rect.Top, 0, 0, (New-Object System.Drawing.Size $w, $h))
$g.Dispose()
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Host "capture: $Out ${w}x${h}"
