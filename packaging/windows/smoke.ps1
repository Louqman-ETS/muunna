# Installs the app like a user would, then checks conversions, menus and the window.
# Meant for a throwaway machine: it installs, clicks and uninstalls. Pictures go to dist\shots.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
$bad = 0
function Check($name, $ok) { if ($ok) { "PASS  $name" } else { "FAIL  $name"; $script:bad++ } }
function WaitFor([scriptblock]$what, $seconds = 20) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) { if (& $what) { return $true }; Start-Sleep -Milliseconds 200 }
    $false
}
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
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
if ($env:LANGUAGE) { Set-Culture $env:LANGUAGE }
$lang = (Get-ItemProperty 'HKCU:\Control Panel\International').LocaleName
"System: $([Environment]::OSVersion.VersionString), language $lang"

$setup = (Get-ChildItem dist\Kimia-*-windows.exe)[0].FullName
$p = Start-Process $setup '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
Check "silent install (code $($p.ExitCode))" ($p.ExitCode -eq 0)
$app = "$env:LOCALAPPDATA\Programs\Kimia\Kimia.exe"
$cli = (Resolve-Path target\release\kimia.exe).Path
Check 'app installed' (Test-Path $app)

$dir = "$env:USERPROFILE\Desktop\Été & essais"
New-Item -ItemType Directory $dir -Force | Out-Null
Copy-Item samples\* $dir

'--- command line'
foreach ($c in @('guide.md pdf', 'guide.md docx', 'rapport.docx pdf', 'photo.png jpg', 'photo.png webp', 'draw.svg png', 'data.csv xlsx', 'api.json yaml')) {
    $f, $to = $c.Split(' ')
    $t = Measure-Command { & $cli "$dir\$f" --to $to -o "$env:TEMP\kimia-$to" | Out-Null }
    Check ("{0} -> {1} in {2:N0} ms" -f $f, $to, $t.TotalMilliseconds) ($LASTEXITCODE -eq 0)
}
& $cli "$dir\guide.md" --to pdf -o "$dir\une.pdf"
& $cli "$dir\une.pdf" --to docx -o "$dir\retour.docx"
if ($env:SHOTS_IN_LOG) { 'SHOT pdf ' + [Convert]::ToBase64String([IO.File]::ReadAllBytes("$dir\une.pdf")) }
Check 'pdf -> docx' (Test-Path "$dir\retour.docx")

'--- entries of the full right-click menu'
$key = 'HKCU:\Software\Classes\SystemFileAssociations\.md\shell\Kimia'
Check 'menu entry of .md' (Test-Path -LiteralPath $key)
Get-ChildItem -LiteralPath "$key\shell" | ForEach-Object { "      " + $_.GetValue('MUIVerb') }
$verbs = (New-Object -ComObject Shell.Application).NameSpace($dir).ParseName('guide.md').Verbs() | ForEach-Object Name
"      Explorer says: " + ($verbs -join ' | ')
Check 'Explorer lists it' ([bool]($verbs -match 'Conver'))
$command = (Get-ChildItem -LiteralPath "$key\shell" | Where-Object { $_.GetValue('MUIVerb') -eq 'PDF' } | ForEach-Object { (Get-ItemProperty -LiteralPath "$($_.PSPath)\command").'(default)' })
"      runs: $command"
$line = $command.Replace('%1', "$dir\guide.md")
$exe, $rest = $line -split '(?<=\.exe")\s', 2
$p = Start-Process $exe.Trim('"') $rest -PassThru -Wait
Check "menu command makes the pdf next to the original (code $($p.ExitCode))" (Test-Path "$dir\guide.pdf")
Start-Process $exe.Trim('"') $rest -Wait
Check 'a second time keeps the first result' (Test-Path "$dir\guide (2).pdf")

'--- short menu of Windows 11'
try {
    & "$env:LOCALAPPDATA\Programs\Kimia\menu.ps1"
    Check 'package registered' ([bool](Get-AppxPackage Kimia.Menu))
    $class = [Type]::GetTypeFromCLSID('6b1d7a52-0c5e-4f43-9d0a-3f6c2b8e71a4')
    $object = [Activator]::CreateInstance($class)
    Check 'Windows loads the menu library' ($null -ne $object)
} catch { Check "short menu: $_" $false }

'--- window'
$w = Start-Process $app -PassThru
Check 'window opens' (WaitFor { $w.Refresh(); $w.HasExited -or $w.MainWindowHandle -ne 0 })
Start-Sleep 3
Shot 'window-empty'
Check 'still running' (-not $w.HasExited)
if ($w.HasExited) { "      code $($w.ExitCode)" }
Start-Process $app "`"$dir\photo.png`" `"$dir\guide.md`" `"$dir\rapport.docx`""
Start-Sleep 3
Shot 'window-files'
Check 'one window only' (@(Get-Process Kimia -ErrorAction Ignore).Count -eq 1)
"      memory: {0:N0} MB" -f ((Get-Process Kimia | Select-Object -First 1).WorkingSet64 / 1MB)
try {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $root = [Windows.Automation.AutomationElement]::RootElement
    $byName = { param($n, $from) $from.FindFirst('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $n)) }
    $win = & $byName 'Kimia' $root
    $all = $win.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition)
    "      controls: " + (($all | ForEach-Object { $_.Current.Name } | Where-Object { $_ }) -join ' | ')
    $go = $all | Where-Object { $_.Current.Name -in 'Convert', 'Convertir' -and $_.Current.ClassName -eq 'Button' } | Select-Object -First 1
    $before = @(Get-ChildItem $dir).Count
    $go.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    Check 'the Convert button makes files' (WaitFor { @(Get-ChildItem $dir).Count -gt $before })
} catch { Check "button: $_" $false }
Start-Sleep 2
Shot 'window-done'
Get-Process Kimia -ErrorAction Ignore | Stop-Process -Force

'--- right-click for real'
try {
    Start-Process explorer.exe "/select,`"$dir\guide.md`""
    Start-Sleep 5
    Shot 'explorer'
    [System.Windows.Forms.SendKeys]::SendWait('+{F10}')
    Start-Sleep 3
    Shot 'explorer-menu'
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
} catch { "no menu picture: $_" }
Get-ChildItem $dir | ForEach-Object { "      $($_.Name)  $($_.Length)" }

'--- uninstall'
& "$env:LOCALAPPDATA\Programs\Kimia\menu.ps1" -Remove
$p = Start-Process "$env:LOCALAPPDATA\Programs\Kimia\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
Check 'menu entries removed' (-not (Test-Path -LiteralPath $key))
"$bad failed"
exit $bad
