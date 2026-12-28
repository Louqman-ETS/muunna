# Drags the window of a program with a simulated mouse and tells how far it trails behind.
#   drag.ps1 -Exe path [-Rate 8000] [-Title Muunna]
# Meant for a throwaway machine: it takes the mouse for a few seconds.
param([string]$Exe, [int[]]$Rate = @(125, 1000, 8000), [string]$Title = 'Muunna', [string]$Name = 'app')
Add-Type @'
using System; using System.Collections.Generic; using System.Diagnostics; using System.Runtime.InteropServices; using System.Text; using System.Threading;
public static class Drag {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct Pt { public int X, Y; }
    delegate bool Each(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr p);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out Pt p);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] static extern bool SystemParametersInfo(uint a, uint b, IntPtr c, uint d);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
    [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
    [StructLayout(LayoutKind.Sequential)] struct Input { public uint Type, Pad; public int X, Y; public uint Data, Flags, Time; public UIntPtr Extra; }
    [DllImport("user32.dll")] static extern uint SendInput(uint n, Input[] i, int size);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int i);
    [DllImport("winmm.dll")] static extern uint timeBeginPeriod(uint ms);
    public static IntPtr Find(string title) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, p) => { var s = new StringBuilder(200); GetWindowText(h, s, 200);
            if (IsWindowVisible(h) && s.ToString().Contains(title)) { found = h; return false; } return true; }, IntPtr.Zero);
        return found;
    }
    static double At(List<double> v, double q) { v.Sort(); return v.Count == 0 ? -1 : v[Math.Min(v.Count - 1, (int)(v.Count * q))]; }
    // Time of a move ordered by another program: it waits until the window has done its part.
    public static string Moves(IntPtr h) {
        var v = new List<double>(); var w = new Stopwatch();
        for (int i = 0; i < 300; i++) { w.Restart(); SetWindowPos(h, IntPtr.Zero, 60 + i % 150, 60 + i % 90, 0, 0, 0x15); v.Add(w.Elapsed.TotalMilliseconds); Thread.Sleep(3); }
        return string.Format("one move: median {0:F2} ms, slow ones (95%) {1:F2} ms, worst {2:F1} ms", At(v, .5), At(v, .95), At(v, 1));
    }
    // A real drag by the title bar, the mouse going round in a circle at a steady speed.
    public static string Run(IntPtr h, int rate) {
        timeBeginPeriod(1); SetProcessDPIAware(); SystemParametersInfo(37, 1, IntPtr.Zero, 0);
        SetWindowPos(h, IntPtr.Zero, 200, 80, 0, 0, 0x11); SetForegroundWindow(h); Thread.Sleep(500);
        Rect r; GetWindowRect(h, out r); int gx = 260, gy = 16;
        SetCursorPos(r.L + gx, r.T + gy); Thread.Sleep(200);
        mouse_event(2, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(100);
        double sw = GetSystemMetrics(0), sh = GetSystemMetrics(1); int cx = r.L + gx - 100, cy = r.T + gy; bool done = false; long sent = 0;
        var lag = new List<double>(); var still = new List<double>(); int steps = 0;
        const double speed = 2 * Math.PI * 1.5, radius = 100; // 1.5 turns a second, 942 pixels a second
        var t = Stopwatch.StartNew();
        var sender = new Thread(() => {
            int n = Math.Max(1, rate / 1000); var batch = new Input[n]; int size = Marshal.SizeOf(typeof(Input));
            long next = 0; double every = (double)Stopwatch.Frequency / rate * n;
            while (!done) {
                while (t.ElapsedTicks < next * every) { if (rate < 500) Thread.Sleep(0); }
                double now = t.Elapsed.TotalSeconds;
                for (int k = 0; k < n; k++) {
                    double a = (now + (double)(k - n + 1) / rate) * speed;
                    int x = (int)(cx + radius * Math.Cos(a)), y = (int)(cy + 0.5 * radius * Math.Sin(a));
                    batch[k].X = (int)((x + .5) * 65536 / sw); batch[k].Y = (int)((y + .5) * 65536 / sh); batch[k].Flags = 0x8001 | 0x2000; // absolute, not merged
                }
                SendInput((uint)n, batch, size);
                sent += n; next = (long)(t.ElapsedTicks / every) + 1;
            }
        }); sender.Start();
        Rect last = r; double since = 0; var points = new List<KeyValuePair<double, Pt>>();
        while (t.ElapsedMilliseconds < 5000) {
            Pt c; GetCursorPos(out c); GetWindowRect(h, out r); double now = t.Elapsed.TotalMilliseconds;
            if (now > 500) {
                double dx = c.X - (r.L + gx), dy = c.Y - (r.T + gy); lag.Add(Math.Sqrt(dx * dx + dy * dy));
                if (r.L != last.L || r.T != last.T) { if (since > 0) still.Add(now - since); since = now; steps++; }
            }
            last = r; Thread.Sleep(0);
        }
        done = true; sender.Join(); mouse_event(4, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(800);
        return string.Format("drag, mouse at {0,4} Hz ({1:F0} sent/s): trails by {2:F0} px, 95% {3:F0} px, worst {4:F0} px; {5:F0} positions/s, longest stop {6:F0} ms",
            rate, sent / 5.0, At(lag, .5), At(lag, .95), At(lag, 1), steps / 4.5, At(still, 1));
    }
}
'@
if ($Exe) { $p = Start-Process $Exe -PassThru }
$h = [IntPtr]::Zero
foreach ($i in 1..60) { $h = [Drag]::Find($Title); if ($h -ne [IntPtr]::Zero) { break }; Start-Sleep -Milliseconds 300 }
if ($h -eq [IntPtr]::Zero) { "$Name : no window"; return }
Start-Sleep 3
"$Name : " + [Drag]::Moves($h)
foreach ($r in $Rate) { "$Name : " + [Drag]::Run($h, $r) }
if ($p) { Stop-Process -Id $p.Id -Force -ErrorAction Ignore; Start-Sleep 1 }
