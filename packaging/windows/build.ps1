# Builds dist\Kimia (the app and its files) and, with Inno Setup, dist\Kimia-<version>-windows.exe.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value

cargo build --release --locked -p kimia-app -p kimia-shell -p kimia-cli
if ($LASTEXITCODE) { exit $LASTEXITCODE }

$out = 'dist\Kimia'
if (Test-Path dist) { Remove-Item dist -Recurse -Force }
New-Item -ItemType Directory $out, "$out\bin" | Out-Null
$release = 'target\release'
# The WinUI 3 files put there by the build, whatever their names.
$ours = 'kimia-app.exe', 'kimia.exe', 'kimia_shell.dll'
Get-ChildItem $release -File | Where-Object { $_.Extension -in '.dll', '.pri', '.winmd', '.mui', '.png' -and $_.Name -notin $ours } |
    Copy-Item -Destination $out
Get-ChildItem $release -Directory | Where-Object { $_.Name -notin 'build', 'deps', 'examples', 'incremental', '.fingerprint' } |
    Copy-Item -Destination $out -Recurse
Copy-Item "$release\kimia-app.exe" "$out\Kimia.exe"
Copy-Item "$release\kimia_shell.dll" $out
Copy-Item "$release\kimia.exe" "$out\bin\kimia.exe"
Copy-Item LICENSE, THIRD-PARTY-NOTICES.txt $out

# The package of the short menu of Windows 11. Unsigned packages must carry this publisher.
$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" -ErrorAction Ignore | Sort-Object FullName | Select-Object -Last 1
if ($makeappx) {
    $menu = 'dist\menu'
    New-Item -ItemType Directory $menu | Out-Null
    Copy-Item packaging\windows\assets $menu -Recurse
    (Get-Content packaging\windows\AppxManifest.xml -Raw).Replace('"PUBLISHER"', '"CN=Kimia, OID.2.25.311729368913984317654407730594956997722=1"').Replace('VERSION', $version) |
        Set-Content "$menu\AppxManifest.xml" -Encoding utf8
    & $makeappx pack /nv /o /d $menu /p "$out\KimiaMenu.msix"
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    Remove-Item $menu -Recurse
    Copy-Item packaging\windows\menu.ps1 $out
}

$iscc = @("$env:ProgramFiles\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) { & $iscc /Qp "/DVersion=$version" packaging\windows\kimia.iss; if ($LASTEXITCODE) { exit $LASTEXITCODE } }
else { Write-Warning 'Inno Setup 6 is missing: no installer, but dist\Kimia works as it is.' }
Get-ChildItem dist
