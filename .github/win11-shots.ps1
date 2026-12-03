# Windows 11 checks on GitHub's machine (Windows Server 2025 has Windows
# 11's shell and taskbar): PC Monitor as a user sees it, with Mesa's
# software OpenGL beside a copy of it (GitHub's machines have no GPU, and
# the PC Monitor window needs OpenGL). Run by rust.yml after packaging.
#
# Screenshots go to $Out (the run's "win11-shots" artifact): the window
# (title bar colours, the Mica trial), the desktop with the widget and the
# taskbar panel, and the panel's hover card. Where the panel sits against
# the taskbar is written as an annotation (readable through GitHub's API);
# a missing or misplaced panel is a warning, not a failed build.
param(
    [string]$App = "dist2\PC-Monitor",
    [string]$Mesa = "mesa.7z",
    [string]$Out = "win11-shots"
)
$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class W {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string c, string t);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    public delegate bool EnumProc(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr p);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    // a process's top-level windows: "class (shown WxH)", for the report
    public static string Windows(uint pid) {
        var list = new System.Collections.Generic.List<string>();
        EnumWindows((h, p) => {
            uint owner;
            GetWindowThreadProcessId(h, out owner);
            if (owner == pid) {
                var sb = new System.Text.StringBuilder(256);
                GetClassName(h, sb, 256);
                RECT r;
                GetWindowRect(h, out r);
                list.Add(string.Format("{0} ({1} {2}x{3})", sb, IsWindowVisible(h) ? "shown" : "hidden", r.Right - r.Left, r.Bottom - r.Top));
            }
            return true;
        }, IntPtr.Zero);
        return string.Join(", ", list);
    }
}
"@

function Shot([string]$name) {
    $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
    $bmp.Save((Join-Path $Out "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose()
    $bmp.Dispose()
    "shot: $name"
}

function Rect([IntPtr]$h) {
    $r = New-Object W+RECT
    [void][W]::GetWindowRect($h, [ref]$r)
    $r
}

function Text($r) { "{0}x{1} at {2},{3}" -f ($r.Right - $r.Left), ($r.Bottom - $r.Top), $r.Left, $r.Top }

New-Item -ItemType Directory $Out -Force | Out-Null
$root = Join-Path $env:RUNNER_TEMP "pcm-shots"
New-Item -ItemType Directory $root -Force | Out-Null
Copy-Item $App $root -Recurse -Force
$copy = Join-Path $root (Split-Path $App -Leaf)
# Mesa's OpenGL (llvmpipe) next to the exe, Windows loads it before its own:
# opengl32.dll and what it needs, nothing else of Mesa's
$mesaDir = Join-Path $root "mesa"
& 7z e $Mesa "-o$mesaDir" "x64\*.dll" -y | Out-Null
$mesaList = "Mesa: " + ((Get-ChildItem $mesaDir -Filter *.dll).Name -join ", ")
$mesaList
foreach ($dll in "opengl32.dll", "libgallium_wgl.dll", "libglapi.dll") {
    if (Test-Path "$mesaDir\$dll") { Copy-Item "$mesaDir\$dll" $copy }
}
if (-not (Test-Path "$copy\opengl32.dll")) { throw "no opengl32.dll from Mesa" }

$env:APPDATA = Join-Path $root "appdata"
New-Item -ItemType Directory "$env:APPDATA\PC-Monitor" -Force | Out-Null
Set-Content "$env:APPDATA\PC-Monitor\config-2.toml" "widget = true`ntaskbar = true`nwindow_mica = true`nlang = `"ru`"`n"

$os = [Environment]::OSVersion.Version
"Windows build $($os.Build)"
# Mesa: the software renderer, not its D3D12 one (no GPU to map to)
$env:GALLIUM_DRIVER = "llvmpipe"
# what the program itself sees of the taskbar (its --diag line)
# (a Windows program: Start-Process -Wait, as rust.yml's --diag step)
Start-Process "$copy\PC-Monitor.exe" -Wait -ArgumentList "--diag", "--out", (Join-Path $root "diag.txt")
$taskbarLine = (Get-Content (Join-Path $root "diag.txt") -ErrorAction SilentlyContinue | Where-Object { $_ -like "taskbar:*" }) -join " "
# by hand: the widget, the tray icons, the taskbar panel and the window
$started = Start-Process "$copy\PC-Monitor.exe" -PassThru
Start-Sleep -Seconds 30
Shot "1-window"
# what runs: the widget process, the window's (--dashboard), their windows
$procs = @(Get-CimInstance Win32_Process -Filter "Name='PC-Monitor.exe'")
$seen = @($mesaList, $taskbarLine)
if ($started.HasExited) { $seen += "the started copy exited with code $($started.ExitCode)" }
foreach ($p in $procs) {
    $kind = if ($p.CommandLine -match "--dashboard") { "window process" } else { "widget process" }
    $seen += "$kind $($p.ProcessId): " + [W]::Windows([uint32]$p.ProcessId)
}
if ($procs.Count -eq 0) { $seen += "no PC-Monitor.exe running" }
"::notice title=Windows 11 processes::" + ($seen -join " | ")

$notes = @("build $($os.Build)")
# the window, not the widget's own windows (also titled "PC Monitor", classes PCMonitor2*)
$window = [IntPtr]::Zero
$h = [IntPtr]::Zero
while ($true) {
    $h = [W]::FindWindowEx([IntPtr]::Zero, $h, $null, "PC Monitor")
    if ($h -eq [IntPtr]::Zero) { break }
    $sb = New-Object System.Text.StringBuilder 256
    [void][W]::GetClassName($h, $sb, 256)
    if (-not $sb.ToString().StartsWith("PCMonitor2")) { $window = $h; break }
}
if ($window -eq [IntPtr]::Zero) {
    "::warning title=Windows 11::the PC Monitor window did not open (OpenGL?)"
    $notes += "window: none"
} else {
    $notes += "window: " + (Text (Rect $window))
    [void][W]::ShowWindow($window, 6) # minimized: the desktop behind it
    Start-Sleep -Seconds 2
}
Shot "2-desktop"

$bar = [W]::FindWindow("Shell_TrayWnd", $null)
$panel = [W]::FindWindow("PCMonitor2Panel", $null)
if ($bar -eq [IntPtr]::Zero) {
    "::warning title=Windows 11::no taskbar on this machine"
} elseif ($panel -eq [IntPtr]::Zero -or -not [W]::IsWindowVisible($panel)) {
    "::warning title=Windows 11::the taskbar panel is not shown"
    $notes += "taskbar: " + (Text (Rect $bar)) + "; panel: none"
} else {
    $b = Rect $bar
    $p = Rect $panel
    $notes += "taskbar: " + (Text $b) + "; panel: " + (Text $p)
    $inside = $p.Left -ge $b.Left -and $p.Right -le $b.Right -and $p.Top -ge $b.Top -and $p.Bottom -le $b.Bottom
    if (-not $inside) { "::warning title=Windows 11::the taskbar panel is outside the taskbar" }
    # its hover card
    [void][W]::SetCursorPos([int](($p.Left + $p.Right) / 2), [int](($p.Top + $p.Bottom) / 2))
    Start-Sleep -Seconds 3
    Shot "3-panel-card"
}
"::notice title=Windows 11::" + ($notes -join "; ")

Get-Process PC-Monitor -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process pcm-sensors -ErrorAction SilentlyContinue | Stop-Process -Force
