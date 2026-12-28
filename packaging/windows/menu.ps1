# Adds "Convert" to the short right-click menu of Windows 11 (or removes it with -Remove).
# The package is not signed, so Windows asks for an administrator the first time.
param([switch]$Remove, [string]$Folder = $PSScriptRoot)
$ErrorActionPreference = 'Stop'
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
# Tells the app that this menu is there, so that "Convert" does not appear twice.
$mark = "$Folder\short-menu.txt"
if ($Remove) {
    Get-AppxPackage Kimia.Menu | Remove-AppxPackage
    Remove-Item $mark -ErrorAction Ignore
    return
}
if (-not $admin) {
    Start-Process powershell -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -Folder `"$Folder`""
    return
}
Get-AppxPackage Kimia.Menu | Remove-AppxPackage
Add-AppxPackage -Path "$Folder\KimiaMenu.msix" -ExternalLocation $Folder -AllowUnsigned
Set-Content $mark '1'
Start-Process "$Folder\Kimia.exe" '--register' -Wait
# Explorer only reads the new entry when it starts. Windows opens it again by itself.
Get-Process explorer -ErrorAction Ignore | Stop-Process -Force
