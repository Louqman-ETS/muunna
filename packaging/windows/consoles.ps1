# Runs a script block and lists every console window that shows on the screen meanwhile.
#   . consoles.ps1; Watch 20 { Start-Process Muunna.exe }
Add-Type @'
using System; using System.Collections.Generic; using System.Diagnostics; using System.Runtime.InteropServices; using System.Text; using System.Threading;
public static class Consoles {
    delegate bool Each(IntPtr w, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr p);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr w, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr w, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint p);
    static Dictionary<IntPtr, string> seen = new Dictionary<IntPtr, string>();
    static volatile bool on; static Thread thread; static HashSet<IntPtr> before;
    static Dictionary<IntPtr, string> Now() {
        var found = new Dictionary<IntPtr, string>();
        EnumWindows((w, _) => {
            if (!IsWindowVisible(w)) return true;
            var c = new StringBuilder(200); GetClassName(w, c, 200);
            var name = c.ToString();
            if (name != "ConsoleWindowClass" && name != "PseudoConsoleWindow" && !name.StartsWith("CASCADIA")) return true;
            var t = new StringBuilder(300); GetWindowText(w, t, 300);
            uint p; GetWindowThreadProcessId(w, out p);
            string who = "?"; try { who = Process.GetProcessById((int)p).ProcessName; } catch {}
            found[w] = name + " | " + who + " | " + t;
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static void Start() {
        before = new HashSet<IntPtr>(Now().Keys); seen.Clear(); on = true;
        thread = new Thread(() => { while (on) { foreach (var f in Now()) if (!before.Contains(f.Key)) seen[f.Key] = f.Value; Thread.Sleep(8); } });
        thread.Start();
    }
    public static string[] Stop() { on = false; thread.Join(); return new List<string>(seen.Values).ToArray(); }
}
'@
function Watch($seconds, [scriptblock]$what) {
    [Consoles]::Start()
    try { & $what | Out-Null; Start-Sleep $seconds } finally { $found = [Consoles]::Stop() }
    , @($found)
}
