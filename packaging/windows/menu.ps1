# Adds "Convert" to the short right-click menu of Windows 11 (or removes it with -Remove).
# The package is not signed, so Windows asks for an administrator the first time.
param([switch]$Remove, [string]$Folder = $PSScriptRoot)
$ErrorActionPreference = 'Stop'
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')
if ($Remove) { Get-AppxPackage Kimia.Menu | Remove-AppxPackage; return }
if (-not $admin) {
    Start-Process powershell -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -Folder `"$Folder`""
    return
}
Get-AppxPackage Kimia.Menu | Remove-AppxPackage
Add-AppxPackage -Path "$Folder\KimiaMenu.msix" -ExternalLocation $Folder -AllowUnsigned
