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

'--- what could not be kept'
foreach ($c in @('scan.pdf docx scan', 'formula.docx pdf equation', 'chart.pptx pdf chart', 'guide.md docx')) {
    $f, $to, $word = $c.Split(' ')
    # Through cmd: PowerShell takes the words of a program on its second output for errors.
    $said = (cmd /c "`"$cli`" `"samples\$f`" --to $to -o `"$env:TEMP\muunna-kept-$f.$to`" 2>&1 1>nul") -join ' '
    Check "$f -> ${to}: $said" ($LASTEXITCODE -eq 0 -and $(if ($word) { $said -match $word } else { -not $said }))
}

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
        Shot "bar-$case"
    } catch { Check "${case}: $_" $false }
    Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force
}
Remove-ItemProperty $scale TextScaleFactor -ErrorAction Ignore
Remove-Item $kept -ErrorAction Ignore
Set-Culture $lang

'--- what could not be kept, in both languages'
$less = "$env:PUBLIC\pertes"
New-Item -ItemType Directory $less -Force | Out-Null
Copy-Item samples\chart.pptx, samples\formula.docx, samples\scan.pdf, samples\rapport.docx $less
function Told($line, $seconds = 10) {
    $like = { [Windows.Automation.AutomationElement]::RootElement.FindAll('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty), ([Windows.Automation.ControlType]::Text))) | Where-Object { $_.Current.Name -like "*$line*" } }
    [bool](WaitFor $like $seconds)
}
# The title and the words of the message of a program: Windows may show others.
function Message($process) {
    $test = New-Object Windows.Automation.AndCondition (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ClassNameProperty), '#32770'), (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ProcessIdProperty), $process.Id)
    [void](WaitFor { $script:box = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Children', $test); $script:box })
    if ($box) { (@($box) + @($box.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition)) | ForEach-Object { $_.Current.Name }) -join ' | ' -replace '\s+', ' ' }
}
foreach ($c in @(
    @('fr-CA', "1 graphique n’a pas été gardé", "1 formule n’a pas été gardée telle quelle", "Ce PDF est un scan : son texte ne peut pas être modifié", "Tout n’a pas été gardé", 'Convertir'),
    @('en-US', '1 chart was left out', '1 equation was not kept as it was', 'This PDF is a scan: its text cannot be edited', 'Not everything was kept', 'Convert'))) {
    $tag, $noChart, $noFormula, $noText, $title, $word = $c
    $case = $tag.Substring(0, 2)
    try {
        Set-Culture $tag
        $test = New-Object Windows.Automation.AndCondition (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $word), (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ClassNameProperty), 'Button')
        foreach ($w in @('office', "`"$less\chart.pptx`" `"$less\formula.docx`" `"$less\rapport.docx`"", $noChart, $noFormula), @('scan', "`"$less\scan.pdf`"", $noText)) {
            $name, $files, $lines = $w
            Start-Process $app $files
            [void](WaitFor { $script:go = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Descendants', $test); $script:go })
            Start-Sleep 1
            $go.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
            foreach ($line in $lines) { Check "$case, under the file: $line" (Told $line) }
            Shot "lost-$case-$name"
            Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force
        }
        # From the menu: one message, and nothing when nothing is lost.
        foreach ($m in @('pdf', 'chart.pptx', $noChart), @('docx', 'scan.pdf', $noText)) {
            $to, $file, $line = $m
            $p = Start-Process $app "--convert $to `"$less\$file`"" -PassThru
            $said = Message $p
            Check "$case, after the menu: $said" ($said -and $said.Contains($title) -and $said.Contains("$file $line"))
            Shot "lost-$case-menu-$to"
            $p.Refresh(); [void]$p.CloseMainWindow()
            Check "$case, the message closes" ($p.WaitForExit(5000))
        }
        $p = Start-Process $app "--convert pdf `"$less\rapport.docx`"" -PassThru
        Check "$case, a conversion that loses nothing says nothing" ($p.WaitForExit(20000))
    } catch { Check "lost, ${case}: $_" $false }
    Get-Process Muunna -ErrorAction Ignore | Stop-Process -Force
}
Set-Culture $lang

'--- a video opens the window'
Start-Process $app "--compress `"$dir\film.mp4`""
try {
    Check 'it is in the list' ([bool](Find 'film.mp4'))
    Start-Sleep 1
    Shot 'compress-files'
    $test = New-Object Windows.Automation.AndCondition (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), 'Compresser'), (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ClassNameProperty), 'Button')
    [Windows.Automation.AutomationElement]::RootElement.FindFirst('Descendants', $test).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    Check 'the lighter video is made' (WaitFor { Test-Path "$dir\film - *.mp4" } 40)
    Start-Sleep 1
    Shot 'compress-done'
} catch { Check "compress: $_" $false }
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
