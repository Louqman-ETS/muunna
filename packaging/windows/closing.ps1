# Trial only: closes the window many times, before and after the change, right after an update is ready.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
. "$PSScriptRoot\tools.ps1"
$dir = (Resolve-Path dist\Muunna).Path
$app = "$dir\Muunna.exe"
$folder = "$env:LOCALAPPDATA\Muunna\updates"
New-Item -ItemType Directory dist\fake -Force | Out-Null
$setup = "$((Resolve-Path dist\fake).Path)\Muunna-9.9.9-windows.exe"
Copy-Item "$env:SystemRoot\System32\where.exe" $setup
Copy-Item $setup "$dir\unins000.exe"
Start-Process python "packaging\update-server.py 8127 `"$setup`"" -NoNewWindow -RedirectStandardOutput dist\server.txt
Start-Sleep 2
$stuck = @{ before = 0; after = 0 }; $n = @{ before = 0; after = 0 }
$end = (Get-Date).AddMinutes(14)
while ((Get-Date) -lt $end) {
    foreach ($which in 'before', 'after') {
        Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force; Start-Sleep -Milliseconds 300
        Copy-Item "dist\$which.exe" $app -Force
        Remove-Item "$folder\ready.txt", "$folder\next.txt", "$folder\tries.txt" -ErrorAction Ignore
        $p = Start-Process $app -PassThru
        if (-not (WaitFor { Test-Path "$folder\ready.txt" } 20)) { "$which no update"; Shot 'no-update'; continue }
        [void](WaitFor { $p.Refresh(); $p.MainWindowHandle -ne 0 })
        $n[$which]++
        $closed = $p.CloseMainWindow()
        if (-not $p.WaitForExit(8000)) {
            $stuck[$which]++
            $p.Refresh()
            "STUCK $which $($n[$which]) (closed: $closed, handle $($p.MainWindowHandle), answers $($p.Responding), cpu $($p.TotalProcessorTime.TotalSeconds))"
            $p.Threads | Group-Object ThreadState, WaitReason | ForEach-Object { "      $($_.Count) $($_.Name)" }
            Shot "stuck-$which-$($n[$which])"
            $again = $p.CloseMainWindow(); "      asked again: $again, ends: $($p.WaitForExit(5000))"
        }
    }
}
"before: $($stuck.before) stuck of $($n.before); after: $($stuck.after) stuck of $($n.after)"
