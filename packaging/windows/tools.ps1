# What the scripts that try the app have in common.
$bad = 0
function Check($name, $ok) { if ($ok) { "PASS  $name" } else { "FAIL  $name"; $script:bad++ } }
function WaitFor([scriptblock]$what, $seconds = 20) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) { if (& $what) { return $true }; Start-Sleep -Milliseconds 200 }
    $false
}
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
. "$PSScriptRoot\consoles.ps1"
function Quiet($name, $seconds, [scriptblock]$what) {
    $seen = Watch $seconds $what
    Check "no terminal: $name $($seen -join ' ; ')" ($seen.Count -eq 0)
}
New-Item -ItemType Directory dist\shots -Force | Out-Null
$shots = (Resolve-Path dist\shots).Path
function Shot($name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($i)
    try { $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $i.Save("$shots\$name.png") } catch { "no picture: $_"; return }
    if ($env:SHOTS_IN_LOG) {
        $m = New-Object System.IO.MemoryStream
        $i.Save($m, [System.Drawing.Imaging.ImageFormat]::Jpeg)
        "SHOT $name " + [Convert]::ToBase64String($m.ToArray())
    }
}
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Mouse {
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
    // Moves like a hand would: placing the pointer is not enough to drag something.
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int i);
    static void To(int x, int y) { mouse_event(0x8001u, (uint)(x * 65535 / GetSystemMetrics(0)), (uint)(y * 65535 / GetSystemMetrics(1)), 0, UIntPtr.Zero); }
    public static void Drag(int x, int y, int tx, int ty) {
        To(x, y); System.Threading.Thread.Sleep(400);
        mouse_event(2u, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(400);
        for (int i = 1; i <= 40; i++) { To(x + (tx - x) * i / 40, y + (ty - y) * i / 40); System.Threading.Thread.Sleep(30); }
        System.Threading.Thread.Sleep(800); mouse_event(4u, 0, 0, 0, UIntPtr.Zero);
    }
    public static void Click(int x, int y, bool right) {
        SetCursorPos(x, y); System.Threading.Thread.Sleep(300);
        mouse_event(right ? 8u : 2u, 0, 0, 0, UIntPtr.Zero); mouse_event(right ? 16u : 4u, 0, 0, 0, UIntPtr.Zero);
    }
}
'@
# Holds a control and drops it on another one, slowly enough for the window to follow.
function Drag($from, $to) {
    $a = (Find $from).Current.BoundingRectangle; $b = (Find $to).Current.BoundingRectangle
    [Mouse]::Drag($a.X + 20, $a.Y + $a.Height / 2, $b.X + 25, $b.Y - 4)
    Start-Sleep 2
}
function Find($name, $seconds = 8) {
    $test = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $name
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        $e = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Descendants', $test)
        if ($e -and -not $e.Current.BoundingRectangle.IsEmpty) { return $e }
        Start-Sleep -Milliseconds 300
    }
}
function Click($name, [switch]$right) {
    $e = Find $name
    if (-not $e) { "      not on screen: $name"; return }
    $r = $e.Current.BoundingRectangle
    [Mouse]::Click($r.X + [Math]::Min(40, $r.Width / 2), $r.Y + $r.Height / 2, $right)
    Start-Sleep 2
}
