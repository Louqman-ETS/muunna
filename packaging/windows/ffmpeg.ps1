# Tries what the window offers when FFmpeg is missing: without winget, with a network that fails, stopped, then for
# real, without the rights of an administrator. Run it after smoke.ps1.
# Meant for a throwaway machine: it installs FFmpeg. Pictures go to dist\shots.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
. "$PSScriptRoot\tools.ps1"
Set-Culture fr-CA
$app = "$env:LOCALAPPDATA\Programs\Muunna\Muunna.exe"
if (-not (Test-Path $app)) { Start-Process (Get-ChildItem dist\Muunna-*-windows.exe)[0].FullName '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait }
if (Get-Command ffmpeg -ErrorAction Ignore) { throw 'FFmpeg is already on this machine: nothing to try.' }

$dir = "$env:PUBLIC\sans ffmpeg"
New-Item -ItemType Directory $dir -Force | Out-Null
Copy-Item samples\film.mp4, samples\photo.png $dir
$apps = "$env:LOCALAPPDATA\Microsoft\WindowsApps"
$about = 'FFmpeg est un programme gratuit qui permet à Muunna de convertir le son et la vidéo, comme MP4 vers MP3. Les images, les PDF et les documents marchent sans lui.'
$menu = 'HKCU:\Software\Classes\SystemFileAssociations\.mp4\shell\Muunna\shell'
function Has($name, $seconds = 8) { [bool](Find $name $seconds) }
function Says($part) {
    $all = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Children', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), 'Muunna')).FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition)
    $line = $all | ForEach-Object { $_.Current.Name } | Where-Object { $_ -like $part } | Select-Object -First 1
    if ($line) { Write-Host "      says: $line" }
    [bool]$line
}
# Like a user, not like the administrator that this machine works as.
function Open-Muunna($file) {
    Set-Content "$env:PUBLIC\open.cmd" "@start `"`" `"$app`" `"$file`"" -Encoding Default
    runas /trustlevel:0x20000 "$env:PUBLIC\open.cmd" | Out-Null
    if (-not (WaitFor { Get-Process Muunna -ErrorAction Ignore | Where-Object MainWindowHandle })) { throw 'Muunna does not open.' }
    Start-Sleep 2
}
function Close-Muunna { Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force; Start-Sleep 1 }

'--- only for the files that need it'
Open-Muunna "$dir\photo.png"
Check 'nothing about FFmpeg for a picture' (-not (Has 'Installer FFmpeg…' 2))
Close-Muunna

'--- without winget'
cmd /c ren "$apps\winget.exe" winget.off
Check 'winget is away' (-not (Get-Item "$apps\winget.exe" -Force -ErrorAction Ignore))
Open-Muunna "$dir\film.mp4"
Check 'the window explains FFmpeg' (Has $about)
Check 'the file says it as well' (Has 'MP4 · demande FFmpeg')
Shot 'ffmpeg-offered'
Click 'Installer FFmpeg…'
Check 'the question names the page' (Says '*page de téléchargement*')
Check 'the question says whose it is' (Says '*autre projet, avec sa propre licence*')
Shot 'ffmpeg-ask-page'
$before = @(Get-Process msedge -ErrorAction Ignore).Count
Click 'Ouvrir la page de FFmpeg'
Check 'the browser opens' (WaitFor { @(Get-Process msedge -ErrorAction Ignore).Count -gt $before })
Start-Sleep 4
Shot 'ffmpeg-page'
Get-Process msedge -ErrorAction Ignore | Stop-Process -Force
Start-Sleep 1
Click 'Vérifier à nouveau'
Check 'still missing, and said so' (Says 'FFmpeg reste introuvable*')
Check 'the file is still there' (Has 'film.mp4')
Shot 'ffmpeg-not-found'
Close-Muunna
cmd /c ren "$apps\winget.off" winget.exe
Check 'winget is back' ([bool](Get-Item "$apps\winget.exe" -Force -ErrorAction Ignore))

'--- with winget'
Open-Muunna "$dir\film.mp4"
$id = (Get-Process Muunna)[0].Id
Click 'Installer FFmpeg…'
Check 'the question names winget and the Internet' (Says 'winget*Internet*')
Shot 'ffmpeg-ask'
Click 'Annuler'
Start-Sleep 2
Check 'a no installs nothing' (-not (Get-Process winget, WindowsPackageManagerServer -ErrorAction Ignore) -and (Has 'Installer FFmpeg…'))

$names = "$env:SystemRoot\System32\drivers\etc\hosts"
$kept = [IO.File]::ReadAllText($names)
try {
    [IO.File]::AppendAllText($names, "`r`n127.0.0.1 github.com`r`n"); ipconfig /flushdns | Out-Null
    Click 'Installer FFmpeg…'; Click 'Installer'
    Check 'a failure is explained' (WaitFor { Says 'Internet ne répond pas*' } 90)
} finally { [IO.File]::WriteAllText($names, $kept); ipconfig /flushdns | Out-Null }
Check 'the list is as it was' (Has 'MP4 · demande FFmpeg')
Shot 'ffmpeg-failed'

Click 'Installer FFmpeg…'; Click 'Installer'
Check 'the window says that it works on it' (Has 'Installation de FFmpeg… Cela peut prendre quelques minutes.')
Click 'Annuler'
Check 'it can be stopped' (Has 'Installation annulée.')
Check 'nothing goes on' (WaitFor { -not (Get-Process winget -ErrorAction Ignore) } 5)
Check 'the list is as it was after a stop' (Has 'MP4 · demande FFmpeg')

$seen = Watch 5 { Click 'Installer FFmpeg…'; Click 'Installer' }
Check "no terminal: installation $($seen -join ' ; ')" ($seen.Count -eq 0)
Shot 'ffmpeg-installing'
$t = Measure-Command { $script:gone = WaitFor { -not (Find $about 1) } 240 }
Check ("installed in {0:N0} s, and the explanation leaves" -f $t.TotalSeconds) $gone
if (-not $gone) { [void](Says 'FFmpeg*installé*') }
Shot 'ffmpeg-installed'
"      " + (Get-Item HKCU:\Environment).GetValue('Path', '', 'DoNotExpandEnvironmentNames')
Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet" -Recurse -Filter ff*.exe -ErrorAction Ignore | ForEach-Object { "      $($_.FullName)" }
Check 'the same Muunna, not started again' ((Get-Process Muunna)[0].Id -eq $id)
Click 'Convertir'
Check 'the file that waited is converted' (WaitFor { @(Get-ChildItem $dir -Filter film*).Count -gt 1 } 60)
Start-Sleep 1
Shot 'ffmpeg-converted'
Check 'the right-click menu converts videos now' (@(Get-ChildItem -LiteralPath $menu -ErrorAction Ignore | Where-Object { (Get-ItemProperty -LiteralPath "$($_.PSPath)\command").'(default)' -like '*--convert*' }).Count -gt 0)
Close-Muunna

'--- with FFmpeg'
Open-Muunna "$dir\film.mp4"
Check 'nothing to explain any more' (-not (Has 'Installer FFmpeg…' 2))
Close-Muunna
$cli = 'target\release\muunna.exe'
if (Test-Path $cli) {
    $env:Path += ';' + (Get-Item HKCU:\Environment).GetValue('Path')
    foreach ($to in 'mp3', 'm4a', 'wav', 'flac', 'ogg', 'opus', 'aiff', 'mov', 'mkv', 'webm', 'avi', 'gif') {
        & $cli "$dir\film.mp4" --to $to -o "$env:TEMP\ffmpeg-$to" | Out-Null
        Check "film.mp4 -> $to" ($LASTEXITCODE -eq 0)
    }
}
"$bad failed"
exit $bad
