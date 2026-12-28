# Tries real updates: an app that believes it is 0.0.1 finds the installer of dist on a local server.
# Meant for a throwaway machine, after smoke.ps1.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
. "$PSScriptRoot\tools.ps1"
$key = 'github_pat_11111111111111111111'
$setup = (Get-ChildItem dist\Kimia-*-windows.exe)[0].FullName
$new = (Get-FileHash dist\Kimia\Kimia.exe).Hash
$home1 = "$env:LOCALAPPDATA\Programs\Kimia"
$app = "$home1\Kimia.exe"
$folder = "$env:LOCALAPPDATA\Kimia\updates"

$env:KIMIA_API = 'http://127.0.0.1:8127'; $env:KIMIA_AS = '0.0.1'
cargo build --release --locked -p kimia-app --bin kimia-app
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$env:KIMIA_API = $null; $env:KIMIA_AS = $null
Copy-Item target\release\kimia-app.exe dist\old.exe

function Serve($mode) {
    if ($script:server) { $script:server | Stop-Process -Force }
    $script:server = Start-Process python "packaging\update-server.py 8127 $key `"$setup`" $mode" -PassThru -NoNewWindow -RedirectStandardOutput dist\server.txt
    Start-Sleep 2
}
function Old { Get-Process Kimia -ErrorAction Ignore | Stop-Process -Force; Start-Sleep 1; Copy-Item dist\old.exe $app -Force }
function Now { try { (Get-FileHash $app -ErrorAction Stop).Hash } catch { '' } }
function Again { 'next.txt', 'refused.txt' | ForEach-Object { Remove-Item "$folder\$_" -ErrorAction Ignore } }
function Press($name) {
    $e = Find $name
    if (-not $e) { "      not on screen: $name"; return }
    $e.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Start-Sleep 1
}
function Type-Key($k) {
    $test = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ClassNameProperty), 'PasswordBox'
    $e = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Descendants', $test)
    $e.SetFocus(); Start-Sleep -Milliseconds 300
    [System.Windows.Forms.Clipboard]::SetText($k)
    [System.Windows.Forms.SendKeys]::SendWait('^a^v'); Start-Sleep 1
}

Start-Process $setup '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait
Start-Process $app '--short-menu' -Wait
Start-Sleep 5
# Has Windows load the library of the menu, so that the update meets it in use.
$object = [Activator]::CreateInstance([Type]::GetTypeFromCLSID('6b1d7a52-0c5e-4f43-9d0a-3f6c2b8e71a4'))
Old; Serve
'--- the user gives the key'
Start-Process $app; Start-Sleep 4
Press 'Mises à jour automatiques'
Type-Key 'github_pat_00000000000000000000'
Press 'Activer'
Check 'a wrong key is refused' ($null -ne (Find 'GitHub ne reconnaît pas cette clé.'))
Shot 'update-key'
Type-Key $key
Press 'Activer'
Check 'the new version is downloaded' (WaitFor { Test-Path "$folder\ready.txt" })
Start-Sleep 2
Shot 'update-ready'
Check 'the key is in the vault of Windows' ((cmdkey /list | Out-String) -match 'Kimia/GitHub')
Check 'the key is in no file' (-not (Get-ChildItem "$env:LOCALAPPDATA\Kimia", $home1 -Recurse -File | Where-Object { $_.Length -lt 1MB } | Select-String $key -List))
'--- restart into the new version'
$t = Get-Date
Quiet 'update' 1 {
    Press 'Redémarrer'
    $script:done = WaitFor { (Now) -eq $new } 60
    $script:back = WaitFor { $k = Get-Process Kimia -ErrorAction Ignore; $k -and $k[0].MainWindowHandle -ne 0 } 30
}
Check ("the new version is installed, {0:N0} s in all" -f ((Get-Date) - $t).TotalSeconds) $done
Check 'and opens by itself' $back
Start-Sleep 3
Shot 'update-after'
Check 'the short menu is still there' ((Get-AppxPackage Kimia.Menu) -and (Test-Path "$home1\kimia_shell.dll") -and (Test-Path "$home1\short-menu.txt"))
$object = $null

'--- installed when the window is closed'
Old; Again; Remove-Item "$folder\ready.txt" -ErrorAction Ignore
Start-Process $app
Check 'downloaded again' (WaitFor { Test-Path "$folder\ready.txt" } 30)
Quiet 'closing' 1 {
    [void](WaitFor { (Get-Process Kimia)[0].MainWindowHandle -ne 0 })
    (Get-Process Kimia)[0].CloseMainWindow()
    $script:done = WaitFor { (Now) -eq $new } 60
}
Check 'the new version is installed' $done
Start-Sleep 5
Check 'and nothing opens' (-not (Get-Process Kimia -ErrorAction Ignore))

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

'--- a file that is not the right one'
Old; Again; Remove-Item "$folder\ready.txt" -ErrorAction Ignore
Serve 'wrong'
Start-Process $app '--update' -Wait
Start-Sleep 3
Check 'is never installed' ((Now) -ne $new -and -not (Test-Path "$folder\ready.txt") -and -not (Test-Path "$folder\*.exe"))
Get-Content dist\server.txt | Select-Object -Last 4
if (Test-Path "$folder\install.log") { Get-Content "$folder\install.log" | Select-String 'error|abort|in use' | Select-Object -First 10 }
$server | Stop-Process -Force
Get-Process Kimia -ErrorAction Ignore | Stop-Process -Force
cmdkey /delete:Kimia/GitHub | Out-Null
"$bad failed"
exit $bad
