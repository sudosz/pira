# Compatibility entry point for the legacy explicit-alpha URL.
# It forwards to the same reviewed installer as install.ps1.
[CmdletBinding()]
param([switch]$Alpha = $true,[switch]$Review,[switch]$Rollback)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$url = 'https://raw.githubusercontent.com/sudosz/pira/install/install.ps1'
if ($PSVersionTable.PSVersion.Major -ge 6) {
    $source = (Invoke-WebRequest -Uri $url -TimeoutSec 120).Content
} else {
    $source = (Invoke-WebRequest -UseBasicParsing -Uri $url -TimeoutSec 120).Content
}
if ([string]::IsNullOrWhiteSpace($source)) { throw 'Empty installer response.' }
$forward = @{}
if ($Review) { $forward['Review'] = $true }
if ($Rollback) { $forward['Rollback'] = $true }
& ([scriptblock]::Create($source)) @forward
