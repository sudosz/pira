# Experimental local Windows bootstrap. Run from a trusted helper checkout.
# No network response is treated as PowerShell code. Review is the default.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+(?:-alpha\.[0-9]+)?$')][string]$Version,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$Commit,
    [switch]$AllowAlpha,
    [switch]$Apply
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($Version.Contains('-alpha.') -and -not $AllowAlpha) { throw 'Alpha releases require -AllowAlpha.' }
if ($env:OS -ne 'Windows_NT' -or [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -ne 'X64') { throw 'This bootstrap requires Windows x64.' }
$helper = Join-Path $PSScriptRoot 'install-portable.py'
if (-not (Test-Path -LiteralPath $helper -PathType Leaf)) { throw 'Use the complete trusted Pira helper checkout.' }
$python = Get-Command python -CommandType Application -ErrorAction Stop
$prefix = "https://github.com/sudosz/pira/releases/download/v$Version/"
$work = Join-Path ([System.IO.Path]::GetTempPath()) ('pira-signed-review-' + [Guid]::NewGuid().ToString('N'))
[void][System.IO.Directory]::CreateDirectory($work)
try {
    # Confirm the exact immutable release before downloading the named assets.
    $metadata = Invoke-RestMethod -Uri "https://api.github.com/repos/sudosz/pira/releases/tags/v$Version" -Headers @{'User-Agent'='Pira-signed-install/1'} -TimeoutSec 30
    if ($metadata.draft -or -not $metadata.immutable -or $metadata.tag_name -cne "v$Version" -or $metadata.target_commitish -cne $Commit -or $metadata.prerelease -ne $Version.Contains('-alpha.')) {
        throw 'The selected release is not the exact immutable version and commit.'
    }
    $names = @('release-manifest.json','release-manifest.sig','pira-release-ed25519.der','Pira-Windows-x64-release.zip')
    $limits = @(65536,64,44,268435456)
    for ($i = 0; $i -lt $names.Count; $i++) {
        $name = $names[$i]
        $rows = @($metadata.assets | Where-Object { $_.name -ceq $name })
        if ($rows.Count -ne 1 -or $rows[0].browser_download_url -cne ($prefix + $name) -or $rows[0].state -cne 'uploaded' -or $rows[0].size -le 0 -or $rows[0].size -gt $limits[$i]) { throw "Invalid release asset: $name" }
        $path = Join-Path $work $name
        Invoke-WebRequest -Uri ($prefix + $name) -OutFile $path -UseBasicParsing -MaximumRedirection 5 -TimeoutSec 90
        if ((Get-Item -LiteralPath $path).Length -ne $rows[0].size -or ('sha256:' + (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()) -cne $rows[0].digest) { throw "Download digest mismatch: $name" }
    }
    $argsList = @($helper,'--version',$Version,'--commit',$Commit,'--target','windows-x64','--bundle',$work)
    if ($AllowAlpha) { $argsList += '--allow-alpha' }
    if ($Apply) { $argsList += '--apply' }
    & $python.Source @argsList
    if ($LASTEXITCODE -ne 0) { throw 'Signed portable verification or native trust check failed.' }
}
finally {
    # This path was generated and created by this invocation only.
    Remove-Item -LiteralPath $work -Recurse -Force
}
