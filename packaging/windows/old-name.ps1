# The app was called Kimia until 0.2.1: installs that one, then Muunna, and checks that nothing is left
# of the old name. Meant for a throwaway machine, before smoke.ps1.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
. "$PSScriptRoot\tools.ps1"
gh release download v0.2.1 -p '*.exe' -D dist\before
if ($LASTEXITCODE) { 'Kimia is no longer published: nothing to try.'; exit 0 }
$old = "$env:LOCALAPPDATA\Programs\Kimia"
$new = "$env:LOCALAPPDATA\Programs\Muunna"
$menus = 'HKCU:\Software\Classes\SystemFileAssociations\.md\shell'
Start-Process (Get-ChildItem dist\before\*.exe)[0].FullName '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait
Check 'the full menu of Kimia is there' (Test-Path "$menus\Kimia")
Start-Process "$old\Kimia.exe" '--short-menu' -Wait
Start-Sleep 8
Check 'the short menu of Kimia is there' ([bool](Get-AppxPackage Kimia.Menu))
# Explorer holds the library of the menu, and the window is open.
$object = [Activator]::CreateInstance([Type]::GetTypeFromCLSID('6b1d7a52-0c5e-4f43-9d0a-3f6c2b8e71a4'))
Start-Process "$old\Kimia.exe"
Start-Sleep 4
Set-Content "$env:LOCALAPPDATA\Kimia\folder.txt" $env:TEMP
Quiet 'Muunna in the place of Kimia' 2 { $script:p = Start-Process (Get-ChildItem dist\Muunna-*-windows.exe)[0].FullName '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait }
Check "installed (code $($p.ExitCode))" ($p.ExitCode -eq 0 -and (Test-Path "$new\Muunna.exe"))
Check 'the old app is closed' (-not (Get-Process Kimia -ErrorAction Ignore))
Check 'its folder is gone' (-not (Test-Path $old))
if (Test-Path $old) { Get-ChildItem $old -Recurse | Select-Object -First 5 | ForEach-Object { "      $($_.FullName)" } }
Check 'its short menu is gone' (-not (Get-AppxPackage Kimia.Menu))
Check 'one "Convert" only in the full menu' (-not (Test-Path "$menus\Kimia") -and (Test-Path "$menus\Muunna"))
Check 'its shortcut is gone' (-not (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Kimia.lnk"))
$apps = Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall | ForEach-Object { $_.GetValue('DisplayName') } | Where-Object { $_ -match 'Kimia|Muunna' }
Check "one app in the list of Windows: $($apps -join ', ')" (@($apps).Count -eq 1)
$w = Start-Process "$new\Muunna.exe" -PassThru
Start-Sleep 5
Check 'the settings are taken over' ((Test-Path "$env:LOCALAPPDATA\Muunna\folder.txt") -and -not (Test-Path "$env:LOCALAPPDATA\Kimia"))
Shot 'new-name'
$w | Stop-Process -Force
$object = $null
Remove-Item "$env:LOCALAPPDATA\Muunna" -Recurse -Force
Start-Process "$new\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait
"$bad failed"
exit $bad
