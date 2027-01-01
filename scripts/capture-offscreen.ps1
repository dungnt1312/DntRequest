param([int]$Wait = 8, [string]$Name = 'offscreen', [string]$Size = '1400x1000', [int]$Ticks = 0, [int]$WheelX = 700, [string]$Clicks = '')
# Off-screen, no-focus screenshot of the debug build (REQ_STUDIO_CAPTURE=1). A watchdog kills the app at
# once if its window ever overlaps a monitor. Scrolling uses posted WM_MOUSEWHEEL to that window
# only (the real cursor never moves).
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\debug\ReqStudio.exe"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class W4 {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  public delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint from, uint to, bool attach);
  [DllImport("user32.dll")] public static extern bool GetKeyboardState(byte[] state);
  [DllImport("user32.dll")] public static extern bool SetKeyboardState(byte[] state);
  [DllImport("user32.dll")] public static extern bool PeekMessage(out int msg, IntPtr h, uint min, uint max, uint remove);
  [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint kind);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  // A key with modifiers for that window only: its thread's key state (what the app reads with
  // GetKeyState) is set while the key message is handled. The real keyboard is never touched.
  public static void Chord(IntPtr h, int vk, int[] mods) {
    uint pid; uint target = GetWindowThreadProcessId(h, out pid); uint me = GetCurrentThreadId();
    int msg; PeekMessage(out msg, IntPtr.Zero, 0, 0, 0);
    if (!AttachThreadInput(me, target, true)) return;
    byte[] before = new byte[256]; GetKeyboardState(before);
    byte[] held = (byte[])before.Clone();
    foreach (int m in mods) held[m] = 0x80;
    SetKeyboardState(held);
    bool alt = Array.IndexOf(mods, 0x12) >= 0;
    // Like a real key: repeat count, scan code and, with Alt, the context bit.
    long down = 1L | ((long)MapVirtualKey((uint)vk, 0) << 16) | (alt ? 1L << 29 : 0L);
    PostMessage(h, alt ? 0x0104u : 0x0100u, (IntPtr)vk, (IntPtr)down);
    System.Threading.Thread.Sleep(400);
    PostMessage(h, alt ? 0x0105u : 0x0101u, (IntPtr)vk, (IntPtr)(down | 0xC0000000L));
    System.Threading.Thread.Sleep(80);
    SetKeyboardState(before);
    AttachThreadInput(me, target, false);
  }
  // Largest visible window of the process (GPUI also owns 0x0 helper windows).
  public static IntPtr Find(uint pid) { IntPtr found = IntPtr.Zero; long best = 0; EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid && IsWindowVisible(h)) { RECT r; GetWindowRect(h, out r); long a = (long)(r.R - r.L) * (r.B - r.T); if (a > best) { best = a; found = h; } } return true; }, IntPtr.Zero); return found; }
  // True when any visible, non-empty window of the process overlaps the virtual screen.
  public static bool AnyOnScreen(uint pid, int vx, int vy, int vw, int vh) { bool hit = false; EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); if (q == pid && IsWindowVisible(h)) { RECT r; GetWindowRect(h, out r); if (r.R - r.L > 1 && r.B - r.T > 1 && r.R > vx && r.L < vx + vw && r.B > vy && r.T < vy + vh) hit = true; } return true; }, IntPtr.Zero); return hit; }
}
"@
$vx = [W4]::GetSystemMetrics(76); $vy = [W4]::GetSystemMetrics(77); $vw = [W4]::GetSystemMetrics(78); $vh = [W4]::GetSystemMetrics(79)
$env:REQ_STUDIO_CAPTURE = '1'; $env:REQ_STUDIO_CAPTURE_SIZE = $Size
$p = Start-Process -FilePath $exe -WorkingDirectory $root -NoNewWindow -PassThru
Remove-Item Env:REQ_STUDIO_CAPTURE, Env:REQ_STUDIO_CAPTURE_SIZE
$h = [IntPtr]::Zero
$deadline = (Get-Date).AddSeconds($Wait)
while ((Get-Date) -lt $deadline) {
  Start-Sleep -Milliseconds 100
  if ([W4]::AnyOnScreen([uint32]$p.Id, $vx, $vy, $vw, $vh)) {
    Stop-Process -Id $p.Id -Force; "ABORTED: a window became visible on a monitor"; return
  }
  $h = [W4]::Find([uint32]$p.Id)
}
if ($h -eq [IntPtr]::Zero) { Stop-Process -Id $p.Id -Force; "ABORTED: no window found"; return }
$r = New-Object W4+RECT; [W4]::GetWindowRect($h, [ref]$r) | Out-Null
if ($Ticks -gt 0) {
  $sx = $r.L + $WheelX; $sy = $r.T + 600
  $l = [IntPtr](($sy -shl 16) -bor ($sx -band 0xffff))
  for ($i = 0; $i -lt $Ticks; $i++) { [W4]::PostMessage($h, 0x020A, [IntPtr]([int](((-120) -shl 16) -band 0xffff0000)), $l) | Out-Null; Start-Sleep -Milliseconds 80 }
  Start-Sleep -Seconds 2
}
# -Clicks: steps split by ";", posted to that window only (the real cursor and keyboard are never used).
#   x,y  left click      r:x,y  right click      t:text  type      k:vk  press a virtual key (decimal)
#   c:ctrl+shift+80  chord (modifiers + decimal virtual key)   w:ms  wait
#   d:x1,y1,x2,y2  drag and drop      h:x1,y1,x2,y2  drag and keep holding (to see the drop mark)
function Send([int]$msg, [int]$w, [int]$x, [int]$y) { [W4]::PostMessage($h, $msg, [IntPtr]$w, [IntPtr](($y -shl 16) -bor ($x -band 0xffff))) | Out-Null; Start-Sleep -Milliseconds 100 }
if ($Clicks) {
  foreach ($c in $Clicks.Split(';')) {
    $kind = 'l'; if ($c -match '^([rtkdhcw]):(.*)$') { $kind = $Matches[1]; $c = $Matches[2] }
    if ($kind -eq 'c') {
      $parts = $c.Split('+'); $vk = [int]$parts[-1]
      $mods = [int[]]@($parts[0..($parts.Count - 2)] | ForEach-Object { @{ ctrl = 0x11; shift = 0x10; alt = 0x12 }[$_] })
      [W4]::Chord($h, $vk, $mods)
    } elseif ($kind -eq 'w') {
      Start-Sleep -Milliseconds ([int]$c)
    } elseif ($kind -eq 't') {
      foreach ($ch in $c.ToCharArray()) { [W4]::PostMessage($h, 0x0102, [IntPtr][int]$ch, [IntPtr]1) | Out-Null; Start-Sleep -Milliseconds 40 }
    } elseif ($kind -eq 'k') {
      [W4]::PostMessage($h, 0x0100, [IntPtr][int]$c, [IntPtr]1) | Out-Null; Start-Sleep -Milliseconds 80
      [W4]::PostMessage($h, 0x0101, [IntPtr][int]$c, [IntPtr]1) | Out-Null
    } else {
      $n = $c.Split(',') | ForEach-Object { [int]$_ }
      Send 0x0200 0 $n[0] $n[1]
      if ($kind -eq 'r') { Send 0x0204 2 $n[0] $n[1]; Send 0x0205 0 $n[0] $n[1] }
      else {
        Send 0x0201 1 $n[0] $n[1]
        if ($kind -eq 'l') { Send 0x0202 0 $n[0] $n[1] }
        else {
          for ($i = 1; $i -le 5; $i++) { Send 0x0200 1 ([int]($n[0] + ($n[2] - $n[0]) * $i / 5)) ([int]($n[1] + ($n[3] - $n[1]) * $i / 5)) }
          if ($kind -eq 'd') { Send 0x0202 0 $n[2] $n[3] }
        }
      }
    }
    Start-Sleep -Milliseconds 500
  }
}
$bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
$g = [System.Drawing.Graphics]::FromImage($bmp); $hdc = $g.GetHdc()
[W4]::PrintWindow($h, $hdc, 2) | Out-Null
$g.ReleaseHdc($hdc); $g.Dispose()
$dir = if ($env:REQ_STUDIO_CAPTURE_OUT) { $env:REQ_STUDIO_CAPTURE_OUT } else { $env:TEMP }; $out = Join-Path $dir "$Name.png"; $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
Stop-Process -Id $p.Id -Force
"rect $($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T); virtual screen $vx,$vy ${vw}x$vh"
$out
