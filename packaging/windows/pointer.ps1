# Trial only: what the scripts close when the pointer rests on a button of the title bar.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
. "$PSScriptRoot\tools.ps1"
Add-Type @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class Wins {
    delegate bool Each(IntPtr w, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr p);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr w, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint p);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, int[] r);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    public static string Of(int pid) {
        var l = new List<string>();
        EnumWindows((w, _) => { uint p; GetWindowThreadProcessId(w, out p); if (p != pid || !IsWindowVisible(w)) return true;
            var s = new StringBuilder(200); GetClassName(w, s, 200); l.Add(w.ToInt64() + "=" + s); return true; }, IntPtr.Zero);
        return string.Join(" ; ", l);
    }
    public static int[] Rect(IntPtr w) { var r = new int[4]; GetWindowRect(w, r); return r; }
    public static void Close(IntPtr w) { PostMessage(w, 0x10, IntPtr.Zero, IntPtr.Zero); }
    public static void Point(int x, int y) { SetCursorPos(x, y); }
}
'@
$app = "$env:LOCALAPPDATA\Programs\Muunna\Muunna.exe"
foreach ($which in 'before', 'after') {
    Start-Process (Get-ChildItem "$which\*.exe")[0].FullName '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait
    foreach ($where in 'away', 'minimize', 'maximize', 'close', 'title') {
        foreach ($i in 1..2) {
            [Wins]::Point(5, 5)
            $p = Start-Process $app -PassThru
            [void](WaitFor { $p.Refresh(); $p.MainWindowHandle -ne 0 })
            Start-Sleep 2
            $p.Refresh(); $main = $p.MainWindowHandle; $r = [Wins]::Rect($main)
            $from = @{ minimize = 115; maximize = 70; close = 25; title = 250 }[$where]
            if ($from) { [Wins]::Point($r[2] - $from, $r[1] + 15); Start-Sleep -Milliseconds 300; [Wins]::Point($r[2] - $from + 1, $r[1] + 16); Start-Sleep 2 }
            if ($i -eq 1) { Shot "$which-$where" }
            $p.Refresh(); $seen = $p.MainWindowHandle
            "$which $where  window $main, taken for it $seen, all: $([Wins]::Of($p.Id))"
            [void]$p.CloseMainWindow()
            $ok = $p.WaitForExit(5000)
            $then = ''
            if (-not $ok) { [Wins]::Close($main); $then = ", WM_CLOSE to the real window ends it: $($p.WaitForExit(5000))" }
            "RESULT $which $where closed: $ok$then"
            Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force; Start-Sleep -Milliseconds 300
        }
    }
}
