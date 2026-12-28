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
. "$PSScriptRoot\consoles.ps1"
function Quiet($name, $seconds, [scriptblock]$what) {
    $seen = Watch $seconds $what
    Check "no terminal: $name $($seen -join ' ; ')" ($seen.Count -eq 0)
}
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
Check 'a terminal would be noticed' ((Watch 3 { Start-Process cmd '/c timeout 1' }).Count -gt 0)
Quiet 'installation' 1 { $script:p = Start-Process $setup '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait }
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
$command = (Get-ChildItem -LiteralPath "$key\shell" | Where-Object { $_.GetValue('MUIVerb') -eq 'PDF' } | ForEach-Object { (Get-ItemProperty -LiteralPath "$($_.PSPath)\command").'(default)' })
"      runs: $command"
$line = $command.Replace('%1', "$dir\guide.md")
$exe, $rest = $line -split '(?<=\.exe")\s', 2
$p = Start-Process $exe.Trim('"') $rest -PassThru -Wait
Check "menu command makes the pdf next to the original (code $($p.ExitCode))" (Test-Path "$dir\guide.pdf")
Quiet 'conversion' 1 { Start-Process $exe.Trim('"') $rest -Wait }
Check 'a second time keeps the first result' (Test-Path "$dir\guide (2).pdf")

'--- window'
Quiet 'first start' 5 { $script:w = Start-Process $app -PassThru }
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
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Mouse {
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
    public static void Click(int x, int y, bool right) {
        SetCursorPos(x, y); System.Threading.Thread.Sleep(300);
        mouse_event(right ? 8u : 2u, 0, 0, 0, UIntPtr.Zero); mouse_event(right ? 16u : 4u, 0, 0, 0, UIntPtr.Zero);
    }
}
'@
function Find($name, $seconds = 8) {
    $test = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $name
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        $e = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Descendants', $test)
        if ($e -and -not $e.Current.BoundingRectangle.IsEmpty) { return $e }
        Start-Sleep -Milliseconds 300
    }
}
function Click($name, [switch]$right) {
    $e = Find $name
    if (-not $e) { "      not on screen: $name"; return }
    $r = $e.Current.BoundingRectangle
    [Mouse]::Click($r.X + [Math]::Min(40, $r.Width / 2), $r.Y + $r.Height / 2, $right)
    Start-Sleep 2
}
try {
    Start-Process explorer.exe "`"$dir`""
    Start-Sleep 4
    $before = @(Get-ChildItem $dir).Count
    Click 'guide.md' -right
    Click 'Show more options'
    # The second entry, right after "Open with".
    [System.Windows.Forms.SendKeys]::SendWait('{DOWN}{DOWN}{RIGHT}')
    Start-Sleep 1
    Shot 'menu-full'
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Check 'the full menu converts' (WaitFor { @(Get-ChildItem $dir).Count -gt $before } 10)
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}{ESC}{ESC}')
} catch { Check "right-click: $_" $false }
'--- short menu of Windows 11'
try {
    # Without the rights of an administrator first, like for a user: the app asks for them by itself.
    Quiet 'short menu' 15 { runas /trustlevel:0x20000 "`"$app`" --short-menu" }
    Check 'package registered' ([bool](Get-AppxPackage Kimia.Menu))
    if (-not (Get-AppxPackage Kimia.Menu)) { Quiet 'short menu, as administrator' 1 { Start-Process $app '--short-menu' -Wait } }
    Check 'package registered at last' ([bool](Get-AppxPackage Kimia.Menu))
    $class = [Type]::GetTypeFromCLSID('6b1d7a52-0c5e-4f43-9d0a-3f6c2b8e71a4')
    $object = [Activator]::CreateInstance($class)
    Check 'Windows loads the menu library' ($null -ne $object)
    Check 'no second entry in the full menu' (-not (Test-Path -LiteralPath $key))
    $before = @(Get-ChildItem $dir).Count
    Check 'Explorer comes back' (WaitFor { Get-Process explorer -ErrorAction Ignore })
    Start-Sleep 5
    Start-Process explorer.exe "`"$dir`""
    Start-Sleep 5
    Click 'guide.md' -right
    Click 'Convertir'
    Shot 'menu-short'
    Click 'PDF'
    Check 'the short menu converts' (WaitFor { @(Get-ChildItem $dir).Count -gt $before } 10)
} catch { Check "short menu: $_" $false }

Get-ChildItem $dir | ForEach-Object { "      $($_.Name)  $($_.Length)" }

'--- uninstall'
# Over itself, while Explorer holds the library of the menu.
Quiet 'installation over the last one' 1 { $script:p = Start-Process $setup '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait }
Check "installs over itself (code $($p.ExitCode))" ($p.ExitCode -eq 0)
Check 'the short menu is still there' ((Get-AppxPackage Kimia.Menu) -and (Test-Path "$env:LOCALAPPDATA\Programs\Kimia\kimia_shell.dll"))
$p = Start-Process "$env:LOCALAPPDATA\Programs\Kimia\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
Check 'package removed' (-not (Get-AppxPackage Kimia.Menu))
Check 'menu entries removed' (-not (Test-Path -LiteralPath $key))
"$bad failed"
exit $bad
