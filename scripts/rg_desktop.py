#!/usr/bin/env python3
"""Desktop-level probe helpers for RG-side G2.3 capture.

Menu dropdowns are separate top-level windows, so window-only captures miss
them. PowerShell -Command does not bind named args to embedded param blocks,
so the .ps1 helpers are written to disk and invoked with -File.

  shot <out.png>            full-desktop screenshot
  click <x> <y> [--double]  real mouse click at screen pixels
  key <name>                key press (enter/escape/alt+r/alt+t/down/up/tab/space)

Coordinates are raw screen pixels (physical).
"""

import subprocess
import sys
import tempfile
from pathlib import Path

PS_SHOT = r"""
param([Parameter(Mandatory)][string]$Out)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [System.Windows.Forms.SystemInformation]::VirtualScreen
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
$g.Dispose()
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Host "shot $($b.Width)x$($b.Height) -> $Out"
"""

PS_CLICK = r"""
param([Parameter(Mandatory)][int]$X, [Parameter(Mandatory)][int]$Y, [switch]$Double)
Add-Type @'
using System;using System.Runtime.InteropServices;
public class M {
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, int d, IntPtr e);
 public static void ClickAt(int x, int y, bool dbl) {
   SetCursorPos(x, y);
   System.Threading.Thread.Sleep(250);
   mouse_event(2, 0, 0, 0, IntPtr.Zero);
   System.Threading.Thread.Sleep(80);
   mouse_event(4, 0, 0, 0, IntPtr.Zero);
   if (dbl) {
     System.Threading.Thread.Sleep(150);
     mouse_event(2, 0, 0, 0, IntPtr.Zero);
     System.Threading.Thread.Sleep(80);
     mouse_event(4, 0, 0, 0, IntPtr.Zero);
   }
 }
}
'@
[M]::ClickAt($X, $Y, [bool]$Double)
Write-Host "clicked $X,$Y double=$Double"
"""

PS_KEY = r"""
param([Parameter(Mandatory)][string]$Name)
Add-Type @'
using System;using System.Runtime.InteropServices;
public class K {
 [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
}
'@
function Send-Key([byte]$vk) {
  [K]::keybd_event($vk, 0, 0, [IntPtr]::Zero)
  Start-Sleep -Milliseconds 120
  [K]::keybd_event($vk, 0, 2, [IntPtr]::Zero)
}
if ($Name -like 'alt+*') {
  $vk = [int][char]($Name.Substring(4).ToUpper())
  [K]::keybd_event(0x12, 0, 0, [IntPtr]::Zero)
  Start-Sleep -Milliseconds 150
  Send-Key $vk
  [K]::keybd_event(0x12, 0, 2, [IntPtr]::Zero)
} else {
  $map = @{
    'enter' = 0x0D; 'escape' = 0x1B; 'down' = 0x28; 'up' = 0x26;
    'left' = 0x25; 'right' = 0x27; 'tab' = 0x09; 'space' = 0x20;
    'home' = 0x24; 'end' = 0x23;
  }
  if ($map.ContainsKey($Name)) {
    Send-Key ([byte][int]$map[$Name])
  } elseif ($Name.Length -eq 1) {
    Send-Key ([byte][int][char]$Name.ToUpper())
  } else {
    Write-Host "unknown key $Name"
    exit 1
  }
}
Write-Host "key $Name sent"
"""

CODES = {"shot": PS_SHOT, "click": PS_CLICK, "key": PS_KEY}


def run_ps(code: str, args: list[str]) -> str:
    with tempfile.NamedTemporaryFile("w", suffix=".ps1", delete=False, encoding="utf-8") as f:
        f.write(code)
        tmp = f.name
    try:
        r = subprocess.run(
            ["pwsh", "-NoProfile", "-File", tmp] + args,
            capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30,
        )
        return (r.stdout + r.stderr).strip()
    finally:
        Path(tmp).unlink(missing_ok=True)


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 1
    cmd = sys.argv[1]
    if cmd == "shot":
        print(run_ps(PS_SHOT, ["-Out", sys.argv[2]]))
    elif cmd == "click":
        args = ["-X", sys.argv[2], "-Y", sys.argv[3]]
        if "--double" in sys.argv:
            args.append("-Double")
        print(run_ps(PS_CLICK, args))
    elif cmd == "key":
        print(run_ps(PS_KEY, ["-Name", sys.argv[2]]))
    else:
        print(__doc__)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
