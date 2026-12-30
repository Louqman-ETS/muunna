# Installs the app like a user would, then checks conversions, menus and the window.
# Meant for a throwaway machine: it installs, clicks and uninstalls. Pictures go to dist\shots.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
. "$PSScriptRoot\tools.ps1"
if ($env:LANGUAGE) { Set-Culture $env:LANGUAGE }
$lang = (Get-ItemProperty 'HKCU:\Control Panel\International').LocaleName
"System: $([Environment]::OSVersion.VersionString), language $lang"

$setup = (Get-ChildItem dist\Muunna-*-windows.exe)[0].FullName
Check 'a terminal would be noticed' ((Watch 3 { Start-Process cmd '/c timeout 1' }).Count -gt 0)
Quiet 'installation' 1 { $script:p = Start-Process $setup '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait }
Check "silent install (code $($p.ExitCode))" ($p.ExitCode -eq 0)
$app = "$env:LOCALAPPDATA\Programs\Muunna\Muunna.exe"
$cli = (Resolve-Path target\release\muunna.exe).Path
Check 'app installed' (Test-Path $app)

$dir = "$env:USERPROFILE\Desktop\Été & essais"
New-Item -ItemType Directory $dir -Force | Out-Null
Copy-Item samples\* $dir

'--- command line'
foreach ($c in @('guide.md pdf', 'guide.md docx', 'rapport.docx pdf', 'photo.png jpg', 'photo.png webp', 'draw.svg png', 'data.csv xlsx', 'api.json yaml')) {
    $f, $to = $c.Split(' ')
    $t = Measure-Command { & $cli "$dir\$f" --to $to -o "$env:TEMP\muunna-$to" | Out-Null }
    Check ("{0} -> {1} in {2:N0} ms" -f $f, $to, $t.TotalMilliseconds) ($LASTEXITCODE -eq 0)
}
& $cli "$dir\guide.md" --to pdf -o "$dir\une.pdf"
& $cli "$dir\une.pdf" --to docx -o "$dir\retour.docx"
if ($env:SHOTS_IN_LOG) { 'SHOT pdf ' + [Convert]::ToBase64String([IO.File]::ReadAllBytes("$dir\une.pdf")) }
Check 'pdf -> docx' (Test-Path "$dir\retour.docx")

'--- lighter files'
# The machine is a server: unlike the Windows of everybody, it has no video by default.
if ((Get-WindowsFeature Server-Media-Foundation).InstallState -ne 'Installed') { [void](Install-WindowsFeature Server-Media-Foundation) }
& $cli "$dir\photo.png" --to jpg -q 97 -o "$dir\grande.jpg"
$names = 'grande.jpg', 'une.pdf', 'film.mp4', 'photo.png', 'rapport.docx'
$prints = $names | ForEach-Object { (Get-FileHash "$dir\$_").Hash }
& $cli --compress ($names | ForEach-Object { "$dir\$_" }) -o "$env:TEMP\muunna-light"
Check "the command line makes files lighter (code $LASTEXITCODE)" ($LASTEXITCODE -eq 0)
Get-ChildItem "$env:TEMP\muunna-light" | ForEach-Object { "      $($_.Name)  $((Get-Item "$dir\$($_.Name -replace ' - .*(\.\w+)$', '$1')" -ErrorAction Ignore).Length) -> $($_.Length)" }
foreach ($n in 'grande.jpg', 'film.mp4') {
    $made = Get-ChildItem "$env:TEMP\muunna-light\$($n.Split('.')[0])*" | Select-Object -First 1
    Check "$n is lighter" ($made -and $made.Length -lt (Get-Item "$dir\$n").Length)
}
Check 'the originals are intact' (-not (Compare-Object $prints ($names | ForEach-Object { (Get-FileHash "$dir\$_").Hash })))

'--- entries of the full right-click menu'
$key = 'HKCU:\Software\Classes\SystemFileAssociations\.md\shell\Muunna'
Check 'menu entry of .md' (Test-Path -LiteralPath $key)
Get-ChildItem -LiteralPath "$key\shell" | ForEach-Object { "      " + $_.GetValue('MUIVerb') }
$command = (Get-ChildItem -LiteralPath "$key\shell" | Where-Object { $_.GetValue('MUIVerb') -eq 'PDF' } | ForEach-Object { (Get-ItemProperty -LiteralPath "$($_.PSPath)\command").'(default)' })
"      runs: $command"
$line = $command.Replace('%1', "$dir\guide.md")
$exe, $rest = $line -split '(?<=\.exe")\s', 2
$p = Start-Process $exe.Trim('"') $rest -PassThru -Wait
Check "menu command makes the pdf next to the original (code $($p.ExitCode))" (Test-Path "$dir\guide.pdf")
$command = (Get-ItemProperty -LiteralPath 'HKCU:\Software\Classes\SystemFileAssociations\.jpg\shell\Muunna\shell\90lighter\command').'(default)'
"      runs: $command"
$light, $words = $command.Replace('%1', "$dir\grande.jpg") -split '(?<=\.exe")\s', 2
Quiet 'compression from the menu' 1 { Start-Process $light.Trim('"') $words -Wait }
Check 'the menu makes a lighter copy beside the original' (Test-Path "$dir\grande - *.jpg")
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
Check 'one window only' (@(Get-Process Muunna -ErrorAction Ignore).Count -eq 1)
"      memory: {0:N0} MB" -f ((Get-Process Muunna | Select-Object -First 1).WorkingSet64 / 1MB)
try {
    $root = [Windows.Automation.AutomationElement]::RootElement
    $byName = { param($n, $from) $from.FindFirst('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $n)) }
    $win = & $byName 'Muunna' $root
    $all = $win.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition)
    "      controls: " + (($all | ForEach-Object { $_.Current.Name } | Where-Object { $_ }) -join ' | ')
    $go = $all | Where-Object { $_.Current.Name -in 'Convert', 'Convertir' -and $_.Current.ClassName -eq 'Button' } | Select-Object -First 1
    $before = @(Get-ChildItem $dir).Count
    $go.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    Check 'the Convert button makes files' (WaitFor { @(Get-ChildItem $dir).Count -gt $before })
} catch { Check "button: $_" $false }
Start-Sleep 2
Shot 'window-done'
Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force

'--- the button that starts is whole'
# The narrowest bar has the longest words: the text size of Windows, the language and the folder are those of the user.
$scale = 'HKCU:\Software\Microsoft\Accessibility'
$kept = "$env:LOCALAPPDATA\Muunna\folder.txt"
$long = "$env:PUBLIC\Factures et relevés de la maison pour toute une année"
New-Item -ItemType Directory $long -Force | Out-Null
if (-not (Test-Path $scale)) { New-Item $scale -Force | Out-Null }
$usual = 0
foreach ($c in @('fr-CA', 100, ''), @('en-US', 100, ''), @('fr-CA', 100, $long), @('en-US', 100, $long), @('fr-CA', 150, ''), @('en-US', 150, ''), @('fr-CA', 150, $long), @('en-US', 150, $long)) {
    $tag, $size, $folder = $c
    $case = "$($tag.Substring(0, 2))-$size$(if ($folder) { '-folder' })"
    try {
        Set-Culture $tag
        Set-ItemProperty $scale TextScaleFactor $size -Type DWord
        if ($folder) { [IO.File]::WriteAllText($kept, $folder) } else { Remove-Item $kept -ErrorAction Ignore }
        Start-Process $app "`"$dir\photo.png`" `"$dir\guide.md`" `"$dir\rapport.docx`""
        $word = if ($tag -eq 'fr-CA') { 'Convertir' } else { 'Convert' }
        $is = { param($p, $v) New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::"${p}Property"), $v }
        $test = New-Object Windows.Automation.AndCondition (& $is 'Name' $word), (& $is 'ClassName' 'Button')
        [void](WaitFor { $script:go = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Descendants', $test); $script:go })
        Start-Sleep 1
        $win = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Children', (& $is 'Name' 'Muunna')).Current.BoundingRectangle
        $b = $go.Current.BoundingRectangle
        $t = $go.FindFirst('Descendants', (& $is 'ClassName' 'TextBlock')).Current.BoundingRectangle
        if (-not $usual) { $usual = $t.Height }
        Check "$case, the text has its size ($($t.Height))" ($t.Height -ge $usual * $size / 100 * 0.9)
        # A button that is cut off has less room after its word than before.
        $before = $t.Left - $b.Left; $after = $b.Right - $t.Right
        Check "$case, window of $($win.Width), $before before the word and $after after" ($before -gt 5 -and [Math]::Abs($before - $after) -le 2 -and $b.Right -lt $win.Right - 15)
        Check "$case, on the screen" ($win.Right -le [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width)
        if ($folder) { Check "$case, the folder is the one kept" ([bool](Find (Split-Path $folder -Leaf))) }
        Shot "bar-$case"
    } catch { Check "${case}: $_" $false }
    Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force
}
Remove-ItemProperty $scale TextScaleFactor -ErrorAction Ignore
Remove-Item $kept -ErrorAction Ignore
Set-Culture $lang

'--- a video made lighter from the menu'
Start-Process $app "--compress `"$dir\film.mp4`""
Check 'the lighter video is made' (WaitFor { Test-Path "$dir\film - *.mp4" } 40)
Start-Sleep 1
Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force

'--- several files in one'
try {
    $few = "$env:PUBLIC\ordre"; New-Item -ItemType Directory $few -Force | Out-Null
    Set-Content "$few\un.txt" 'premier'; Set-Content "$few\deux.txt" 'second'; Set-Content "$few\trois.txt" 'dernier'
    Start-Process $app "--merge $few\un.txt $few\deux.txt $few\trois.txt"
    Check 'the window lists them by name' ([bool](Find '1. deux.txt'))
    Start-Sleep 1
    Shot 'merge-files'
    # un.txt goes first with the mouse, then trois.txt before deux.txt with its button.
    Drag '3. un.txt' '1. deux.txt'
    Check 'the mouse changes the order' ([bool](Find '1. un.txt'))
    Shot 'merge-dragged'
    $test = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), 'Monter'
    $all = [Windows.Automation.AutomationElement]::RootElement.FindAll('Descendants', $test)
    $all[2].GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Start-Sleep 1
    Check 'the arrows too' ([bool](Find '2. trois.txt'))
    Click 'Fusionner…'
    Start-Sleep 3
    Shot 'merge-save'
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Check 'one file is made' (WaitFor { Test-Path "$few\Fusion.pdf" })
    Start-Sleep 1
    Shot 'merge-done'
    & $cli "$few\Fusion.pdf" --to txt -o "$env:TEMP\fusion.txt"
    $words = (Get-Content "$env:TEMP\fusion.txt") -join ' '
    Check "in the order chosen: $words" ($words -match 'premier.*dernier.*second')
} catch { Check "merge: $_" $false }
Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force

'--- right-click for real'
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
    Check 'package registered' ([bool](Get-AppxPackage Muunna.Menu))
    if (-not (Get-AppxPackage Muunna.Menu)) { Quiet 'short menu, as administrator' 1 { Start-Process $app '--short-menu' -Wait } }
    Check 'package registered at last' ([bool](Get-AppxPackage Muunna.Menu))
    $class = [Type]::GetTypeFromCLSID('323af80a-6b66-4b3b-af77-0b44adfa3629')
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

'--- long work from the menu'
# FFmpeg makes work that lasts. Installed this late, nothing above sees it.
try {
    $slow = "$env:PUBLIC\long"; New-Item -ItemType Directory $slow -Force | Out-Null
    if (-not (Get-Command ffmpeg -ErrorAction Ignore)) { choco install ffmpeg -y --no-progress | Select-Object -Last 3 }
    ffmpeg -v error -y -f lavfi -i 'testsrc2=s=1920x1080:r=30:d=60' -c:v libx264 -preset ultrafast "$slow\film.mp4"
    Check 'a long video to try' (Test-Path "$slow\film.mp4")
    function Windows { @(Get-Process Muunna -ErrorAction Ignore | Where-Object { $_.MainWindowHandle -ne 0 }).Count }
    function Press($name) { (Find $name).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
    function Made($what) { @(Get-ChildItem $slow -Filter $what -Force).Count }

    Copy-Item samples\guide.md $slow
    $p = Start-Process $app "--convert pdf $slow\guide.md" -PassThru
    $seen = 0
    [void](WaitFor { $script:seen += Windows; $p.HasExited } 10)
    Check "a small file has no window (seen: $seen)" ($p.HasExited -and $seen -eq 0 -and (Made 'guide*.pdf') -eq 1)

    $t = Get-Date
    $p = Start-Process $app "--convert webm $slow\film.mp4" -PassThru
    $come = WaitFor { Windows } 12
    Check ("a long video opens a window after {0:N1} s" -f ((Get-Date) - $t).TotalSeconds) $come
    Check 'with its name' ($come -and [bool](Find 'film.mp4'))
    Start-Sleep 1
    Shot 'long-video'
    "      FFmpeg runs $(@(Get-Process ffmpeg -ErrorAction Ignore).Count) times"
    if ($come) { Press 'Annuler' }
    Check 'Cancel stops it' ($come -and (WaitFor { -not (Get-Process ffmpeg -ErrorAction Ignore) } 5))
    Start-Sleep 1
    Shot 'long-cancelled'
    "      $(Get-ChildItem $slow -Force)"
    Check 'and leaves nothing behind' ((Made '*.webm') -eq 0 -and (Made '*.part') -eq 0)
    Get-Process Muunna, ffmpeg -ErrorAction Ignore | Stop-Process -Force; Start-Sleep 1; Remove-Item "$slow\.*", "$slow\*.webm" -ErrorAction Ignore -Force

    $p = Start-Process $app "--compress $slow\film.mp4" -PassThru
    $come = WaitFor { Windows } 12
    Check 'a video made lighter opens it too' ($come -and [bool](Find 'film.mp4'))
    if ($come) { Press 'Annuler' }
    Check 'with the same Cancel' ($come -and (WaitFor { -not (Get-Process ffmpeg -ErrorAction Ignore) } 5) -and -not (Start-Sleep 1) -and (Made 'film*') -eq 1 -and (Made '*.part') -eq 0)
    Get-Process Muunna, ffmpeg -ErrorAction Ignore | Stop-Process -Force; Start-Sleep 1

    # Closed by habit, the window does not take the work with it.
    $p = Start-Process $app "--convert mkv $slow\film.mp4" -PassThru
    $come = WaitFor { Windows } 12
    [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point 0, 0
    if ($come) { Start-Sleep 1; $p.Refresh(); [void]$p.CloseMainWindow() }
    Check 'the window can be closed before the end' ($come -and (WaitFor { -not (Windows) } 5) -and (Made 'film.mkv') -eq 0)
    Check 'the video is made all the same, once' ((WaitFor { $p.HasExited } 90) -and (Made '*.mkv') -eq 1)

    # The full menu starts one program for each file.
    ffmpeg -v error -y -f lavfi -i 'testsrc2=s=3000x2000:r=1:d=60,noise=alls=30:allf=t' "$slow\photo%02d.png"
    $n = Made 'photo*.png'
    Get-ChildItem "$slow\photo*.png" | ForEach-Object { Start-Process $app "--convert webp $($_.FullName)" }
    $come = WaitFor { Windows } 12
    Check "a batch of $n files opens a window" $come
    Start-Sleep 1
    Shot 'long-batch'
    Check "one for all ($(Windows))" ((Windows) -eq 1)
    Check 'each file gives one result' ((WaitFor { (Made 'photo*.webp') -ge $n } 90) -and -not (Start-Sleep 2) -and (Made 'photo*.webp') -eq $n)
    Shot 'long-batch-done'
} catch { Check "long work: $_" $false }
Get-Process Muunna, ffmpeg -ErrorAction Ignore | Stop-Process -Force

Get-ChildItem $dir | ForEach-Object { "      $($_.Name)  $($_.Length)" }

'--- uninstall'
# Over itself, while Explorer holds the library of the menu.
Quiet 'installation over the last one' 1 { $script:p = Start-Process $setup '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait }
Check "installs over itself (code $($p.ExitCode))" ($p.ExitCode -eq 0)
Check 'the short menu is still there' ((Get-AppxPackage Muunna.Menu) -and (Test-Path "$env:LOCALAPPDATA\Programs\Muunna\muunna_shell.dll"))
$p = Start-Process "$env:LOCALAPPDATA\Programs\Muunna\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
Check 'package removed' (-not (Get-AppxPackage Muunna.Menu))
Check 'menu entries removed' (-not (Test-Path -LiteralPath $key))
"$bad failed"
exit $bad
