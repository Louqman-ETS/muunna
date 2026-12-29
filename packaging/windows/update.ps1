# Tries real updates: an app that believes it is 0.0.1 finds the installer of dist on a local server.
# Meant for a throwaway machine, after smoke.ps1.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
. "$PSScriptRoot\tools.ps1"
# Out of the way: on a button of the title bar it opens a tooltip, which would be closed instead of the window.
[System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point 0, 0
$setup = (Get-ChildItem dist\Muunna-*-windows.exe)[0].FullName
$new = (Get-FileHash dist\Muunna\Muunna.exe).Hash
$home1 = "$env:LOCALAPPDATA\Programs\Muunna"
$app = "$home1\Muunna.exe"
$folder = "$env:LOCALAPPDATA\Muunna\updates"

$env:MUUNNA_API = 'http://127.0.0.1:8127'; $env:MUUNNA_AS = '0.0.1'
cargo build --release --locked -p muunna-app --bin muunna-app
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$env:MUUNNA_API = $null; $env:MUUNNA_AS = $null
Copy-Item target\release\muunna-app.exe dist\old.exe

function Serve($mode) {
    if ($script:server) { $script:server | Stop-Process -Force }
    $script:server = Start-Process python "packaging\update-server.py 8127 `"$setup`" $mode" -PassThru -NoNewWindow -RedirectStandardOutput dist\server.txt
    Start-Sleep 2
}
function Old { Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force; Start-Sleep 1; Copy-Item dist\old.exe $app -Force }
# Reads without standing in the way of the installer.
function Now {
    try {
        $f = [IO.File]::Open($app, 'Open', 'Read', 'ReadWrite, Delete')
        try { (Get-FileHash -InputStream $f).Hash } finally { $f.Dispose() }
    } catch { '' }
}
function Again { Remove-Item "$folder\next.txt", "$folder\off.txt" -ErrorAction Ignore }
function Press($name) {
    $e = Find $name
    if (-not $e) { "      not on screen: $name"; return }
    $e.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Start-Sleep 1
}

Start-Process $setup '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait
Start-Process $app '--short-menu' -Wait
Start-Sleep 5
# Has Windows load the library of the menu, so that the update meets it in use.
$object = [Activator]::CreateInstance([Type]::GetTypeFromCLSID('323af80a-6b66-4b3b-af77-0b44adfa3629'))
Old; Serve; if (Test-Path $folder) { Remove-Item $folder -Recurse -Force }
'--- found without asking anything'
Start-Process $app
Check 'the new version is downloaded' (WaitFor { Test-Path "$folder\ready.txt" } 30)
Start-Sleep 3
Shot 'update-ready'
Press 'Mises à jour automatiques'
Shot 'update-page'
Press 'Retour'
'--- restart into the new version'
$t = Get-Date
Quiet 'update' 1 {
    Press 'Redémarrer'
    $script:done = WaitFor { (Now) -eq $new } 60
    $script:back = WaitFor { $k = Get-Process Muunna -ErrorAction Ignore; $k -and $k[0].MainWindowHandle -ne 0 } 30
}
Check ("the new version is installed, {0:N0} s in all" -f ((Get-Date) - $t).TotalSeconds) $done
Check 'and opens by itself' $back
Start-Sleep 3
Shot 'update-after'
Check 'the short menu is still there' ((Get-AppxPackage Muunna.Menu) -and (Test-Path "$home1\muunna_shell.dll") -and (Test-Path "$home1\short-menu.txt"))
$object = $null

'--- installed when the window is closed'
function Tell {
    Get-Process Muunna*, *windows* -ErrorAction Ignore | ForEach-Object { "      runs: $($_.ProcessName) $($_.StartTime)" }
    Get-ChildItem $folder | ForEach-Object { "      $($_.LastWriteTime.ToString('HH:mm:ss')) $($_.Name) $($_.Length)" }
    if (Test-Path "$folder\tries.txt") { "      tries: $(Get-Content "$folder\tries.txt")" }
    if (Test-Path "$folder\install.log") { Get-Content "$folder\install.log" | Select-Object -Last 45 | ForEach-Object { "      $_" } }
}
foreach ($i in 1..4) {
    Old; Again; Remove-Item "$folder\ready.txt", "$folder\install.log" -ErrorAction Ignore
    Start-Process $app
    Check "downloaded again, $i" (WaitFor { Test-Path "$folder\ready.txt" } 30)
    Quiet 'closing' 1 {
        [void](WaitFor { (Get-Process Muunna)[0].MainWindowHandle -ne 0 })
        $script:closed = (Get-Process Muunna)[0].CloseMainWindow()
        $script:done = WaitFor { (Now) -eq $new } 40
    }
    Check "the new version is installed (closed: $closed)" $done
    if (-not $done) { Tell }
    Start-Sleep 5
    Check 'and nothing opens' (-not (Get-Process Muunna -ErrorAction Ignore))
}

'--- closed before the end of the check'
Old; Again; Remove-Item "$folder\ready.txt" -ErrorAction Ignore
$w = Start-Process $app -PassThru
[void](WaitFor { $w.Refresh(); $w.MainWindowHandle -ne 0 })
[void]$w.CloseMainWindow()
Check 'the new version is installed all the same' (WaitFor { (Now) -eq $new } 60)
Start-Sleep 5

'--- from the right-click menu only'
Old; Again; Remove-Item "$folder\ready.txt" -ErrorAction Ignore
Copy-Item samples\guide.md "$env:TEMP\guide.md"
Quiet 'conversion with an update' 1 {
    Start-Process $app "--convert pdf `"$env:TEMP\guide.md`"" -Wait
    $script:made = Test-Path "$env:TEMP\guide.pdf"
    $script:done = WaitFor { (Now) -eq $new } 60
}
Check 'the conversion is made' $made
Check 'then the new version is installed' $done
Start-Sleep 5

'--- turned off'
Old; Again; Remove-Item "$folder\ready.txt" -ErrorAction Ignore
Set-Content "$folder\off.txt" ''
$asked = @(Get-Content dist\server.txt).Count
Start-Process $app; Start-Sleep 5
Check 'nothing is asked on the network' (@(Get-Content dist\server.txt).Count -eq $asked)
Press 'Mises à jour automatiques'
Shot 'update-off'

'--- a file that is not the right one'
Old; Again; Remove-Item "$folder\ready.txt" -ErrorAction Ignore
Serve 'wrong'
Start-Process $app '--update' -Wait
Start-Sleep 3
Check 'is downloaded' ([bool](Select-String -Path dist\server.txt -Pattern '8128.*200' -Quiet))
Check 'is never installed' ((Now) -ne $new -and -not (Test-Path "$folder\ready.txt") -and -not (Test-Path "$folder\*.exe"))
Get-Content dist\server.txt | Select-Object -Last 4
if (Test-Path "$folder\install.log") { Get-Content "$folder\install.log" | Select-String 'error|abort|in use' | Select-Object -First 10 }

# The version people have today: its published installer, then the same program looking at the local server.
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$last = git ls-remote --tags --sort=-v:refname origin 'v*' | ForEach-Object { ($_ -split '/')[-1] } | Where-Object { $_ -match '^v[\d.]+$' -and $_ -ne "v$version" } | Select-Object -First 1
"--- from the last release, $last"
$published = "$env:TEMP\$last.exe"
[Net.ServicePointManager]::SecurityProtocol = 'Tls12'; $ProgressPreference = 'SilentlyContinue'
Invoke-WebRequest "https://github.com/Louqman-ETS/muunna/releases/download/$last/Muunna-$($last.Substring(1))-windows.exe" -OutFile $published -UseBasicParsing
cmd /c "git fetch --quiet --depth 1 origin tag $last 2>&1 && git worktree add --quiet dist\last $last 2>&1"
$env:MUUNNA_API = 'http://127.0.0.1:8127'
cargo build --release --locked --manifest-path dist\last\Cargo.toml --target-dir target -p muunna-app --bin muunna-app
Check 'it can be built' ($LASTEXITCODE -eq 0)
$env:MUUNNA_API = $null
Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force; Start-Sleep 1
Start-Process "$home1\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait; Start-Sleep 3
Start-Process $published '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait; Start-Sleep 3
Check "the published $last is installed" ((Get-Item $app).VersionInfo.ProductVersion.Trim() -eq $last.Substring(1))
Copy-Item target\release\muunna-app.exe dist\old.exe -Force
Old; Again; Remove-Item "$folder\ready.txt" -ErrorAction Ignore; Serve
Start-Process $app
Check 'the new version is downloaded' (WaitFor { Test-Path "$folder\ready.txt" } 30)
Start-Sleep 2
[void](Get-Process Muunna)[0].CloseMainWindow()
Check "$last becomes $version when it is closed" (WaitFor { (Now) -eq $new } 60)
Start-Sleep 4
Copy-Item samples\guide.md "$env:TEMP\last.md"
Start-Process $app "--convert pdf `"$env:TEMP\last.md`"" -Wait
Check 'and it converts' (Test-Path "$env:TEMP\last.pdf")
$server | Stop-Process -Force
Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force
"$bad failed"
exit $bad
