# The same on Windows: NTFS, exFAT and FAT32.
$cli = (Resolve-Path target\release\muunna.exe).Path; $root = (Get-Location).Path; $bad = 0
function Check($n, $ok) { if ($ok) { "PASS  $n" } else { "FAIL  $n"; $script:bad++ } }
& $cli "$root\samples\photo.png" --to bmp -o "$env:TEMP\ref.bmp"; $ref = (Get-FileHash "$env:TEMP\ref.bmp").Hash
$dirs = @("$env:TEMP\plain"); New-Item -ItemType Directory $dirs[0] -Force | Out-Null
foreach ($k in @(@('exfat', 'X'), @('fat32', 'Y'))) {
    "create vdisk file=C:\$($k[0]).vhd maximum=300`nselect vdisk file=C:\$($k[0]).vhd`nattach vdisk`ncreate partition primary`nformat fs=$($k[0]) quick`nassign letter=$($k[1])" | Set-Content "$env:TEMP\d.txt" -Encoding ascii
    diskpart /s "$env:TEMP\d.txt" | Out-Null; $dirs += "$($k[1]):\"
}
$long = "$env:TEMP\" + ('long name ' * 12).Trim() + '\' + ('and deeper ' * 10).Trim(); New-Item -ItemType Directory "\\?\$long" -Force | Out-Null; $dirs += $long
foreach ($d in $dirs) {
    "--- $d ($($d.Length))"
    Copy-Item "$root\samples\photo.png" $d; Set-Location $d
    1..3 | ForEach-Object { & $cli "$d\photo.png" --to bmp | Out-Null }
    Check 'three in a row' (@(Get-ChildItem $d -Filter *.bmp | Where-Object { (Get-FileHash $_.FullName).Hash -eq $ref }).Count -eq 3)
    New-Item -ItemType Directory "$d\all" | Out-Null; Copy-Item photo.png "$d\all"
    $p = 1..12 | ForEach-Object { Start-Process $cli "`"$d\all\photo.png`" --to bmp" -PassThru -NoNewWindow -RedirectStandardOutput "$env:TEMP\o$_.txt" }; $p | ForEach-Object { $_.WaitForExit() }
    $made = @(Get-ChildItem "$d\all" -Filter *.bmp | Where-Object { (Get-FileHash $_.FullName).Hash -eq $ref }).Count
    Check "twelve programs at once: $made good files" ($made -eq 12)
    Check 'no temporary file left' (@(Get-ChildItem "$d\all" -Force).Count -eq 13)
    Set-Location $root
}
"$bad failed"; exit $bad
