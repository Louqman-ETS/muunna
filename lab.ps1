$ErrorActionPreference = 'Continue'
. .\packaging\windows\tools.ps1
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Hand {
    [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int i);
    static void To(int x, int y) { mouse_event(0x8001u, x * 65535 / GetSystemMetrics(0), y * 65535 / GetSystemMetrics(1), 0, UIntPtr.Zero); }
    public static void Down(int x, int y) { To(x, y); System.Threading.Thread.Sleep(400); mouse_event(2u, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(300); }
    public static void Move(int x, int y, int tx, int ty) { for (int i = 1; i <= 40; i++) { To(x + (tx - x) * i / 40, y + (ty - y) * i / 40); System.Threading.Thread.Sleep(30); } System.Threading.Thread.Sleep(700); }
    public static void Up() { mouse_event(4u, 0, 0, 0, UIntPtr.Zero); }
}
'@
$app = (Resolve-Path dist\Muunna\Muunna.exe).Path
$few = "$env:PUBLIC\ordre"; New-Item -ItemType Directory $few -Force | Out-Null
'un', 'deux', 'trois' | ForEach-Object { Set-Content "$few\$_.txt" $_ }
$list = "--merge $few\un.txt $few\deux.txt $few\trois.txt"
Set-Content "$few\go.cmd" "whoami /groups | findstr /i label > $few\who.txt`r`nstart `"`" `"$app`" $list"
Set-Content "$few\go2.cmd" "set LAB_NODROP=1`r`nstart `"`" `"$app`" $list"
foreach ($case in 'plain', 'limited', 'plain-nodrop', 'limited-nodrop') {
    Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force; Start-Sleep 1
    $cmd = if ($case -like '*nodrop') { "$few\go2.cmd" } else { "$few\go.cmd" }
    if ($case -like 'limited*') {
        schtasks /create /f /tn lab /tr $cmd /sc once /st 23:59 /rl LIMITED /it | Out-Null; schtasks /run /tn lab | Out-Null
    } else { Start-Process cmd "/c $cmd" -WindowStyle Hidden }
    Start-Sleep 6; Get-Content "$few\who.txt"
    $a = (Find '3. un.txt'); $b = (Find '1. deux.txt')
    if (-not $a) { "LAB $case no window"; Shot "$case-none"; continue }
    $a = $a.Current.BoundingRectangle; $b = $b.Current.BoundingRectangle
    [Hand]::Down($a.X + 20, $a.Y + 8); [Hand]::Move($a.X + 20, $a.Y + 8, $b.X + 25, $b.Y - 4); Shot "$case-during"; [Hand]::Up(); Start-Sleep 2; Shot "$case-after"
    "LAB $case moved: $([bool](Find '1. un.txt' 2))"
}
