# Hosted Windows native installer rehearsal only. No publication or signing.
[CmdletBinding()]
param(
 [Parameter(Mandatory)][string]$ArtifactDirectory,
 [Parameter(Mandatory)][string]$OutputDirectory,
 [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string]$Commit
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Only run this installer lifecycle test on a disposable hosted CI runner.' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
& "$root/scripts/ci/windows-portable.ps1" -Mode Verify -BuildProfile release -ArtifactDirectory $ArtifactDirectory -Commit $Commit
if ($LASTEXITCODE -ne 0) { throw 'Portable source verification failed.' }
$match = Select-String -Path "$root/Cargo.toml" -Pattern '^version = "(\d+)\.(\d+)\.(\d+)-alpha\.(\d+)"$'
if (@($match).Count -ne 1) { throw 'Expected one alpha workspace version.' }
$g = $match.Matches[0].Groups
$major=[int]$g[1].Value; $minor=[int]$g[2].Value; $patch=[int]$g[3].Value; $alpha=[int]$g[4].Value
if ($major -gt 255 -or $minor -gt 255 -or $alpha -lt 1 -or $alpha -gt 98 -or ($patch * 100 + $alpha) -gt 65535) { throw 'Version cannot be represented by the alpha MSI policy.' }
$version="$major.$minor.$patch-alpha.$alpha"; $msiVersion="$major.$minor.$($patch * 100 + $alpha)"
$wix = Join-Path $env:WIX 'bin'
$candle = Join-Path $wix 'candle.exe'; $light = Join-Path $wix 'light.exe'
foreach ($tool in @($candle,$light)) {
 if (-not (Test-Path -LiteralPath $tool -PathType Leaf) -or (Get-Item -LiteralPath $tool).VersionInfo.FileVersion -notmatch '^3\.14\.1\.8722') { throw 'Expected reviewed WiX 3.14.1.8722 on the hosted runner.' }
}
$install = Join-Path $env:LOCALAPPDATA 'Pira Alpha'
if (Test-Path -LiteralPath $install) { throw 'Refusing to touch an existing Pira installation.' }
if (Test-Path 'HKCU:\Software\Pira\AlphaInstaller') { throw 'Refusing to touch existing installer registration.' }
$work = Join-Path $env:RUNNER_TEMP ('pira-msi-' + [Guid]::NewGuid().ToString('N'))
$payload = Join-Path $work 'payload'; $obj = Join-Path $work 'pira.wixobj'
New-Item -ItemType Directory -Path $work | Out-Null
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
$msi = Join-Path $OutputDirectory "Pira-$version-windows-x64.msi"
$fixture = Join-Path $work 'retained.txt'; Set-Content -LiteralPath $fixture -Value 'untouched'
$fixtureHash = (Get-FileHash -LiteralPath $fixture -Algorithm SHA256).Hash
function Invoke-Msi([string[]]$Arguments) {
 $result = Start-Process msiexec.exe -ArgumentList $Arguments -Wait -PassThru
 if ($result.ExitCode -ne 0) { throw "Windows Installer failed: $($result.ExitCode)" }
}
try {
 Expand-Archive -LiteralPath (Join-Path $ArtifactDirectory 'Pira-Windows-x64-release.zip') -DestinationPath $payload
 & $candle -nologo -arch x64 "-dMsiVersion=$msiVersion" "-dDisplayVersion=$version" "-dPayloadDir=$payload" -out $obj (Join-Path $PSScriptRoot 'Pira.wxs')
 if ($LASTEXITCODE -ne 0) { throw 'WiX compile failed.' }
 & $light -nologo -out $msi $obj
 if ($LASTEXITCODE -ne 0) { throw 'WiX link/validation failed.' }
 Invoke-Msi @('/i',('"'+$msi+'"'),'/qn','/norestart')
 foreach ($file in Get-ChildItem -LiteralPath $payload -File) {
  $installed = Join-Path $install $file.Name
  if ((Get-FileHash -LiteralPath $installed -Algorithm SHA256).Hash -cne (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash) { throw "Installed payload differs: $($file.Name)" }
 }
 $reported = & (Join-Path $install 'pira.exe') --version
 if ($LASTEXITCODE -ne 0 -or $reported -cne "pira $version") { throw 'Installed CLI version differs.' }
 # Same-version repair is idempotent and exercises registration.
 Invoke-Msi @('/i',('"'+$msi+'"'),'/qn','/norestart')
 Invoke-Msi @('/x',('"'+$msi+'"'),'/qn','/norestart')
 if (Test-Path (Join-Path $install 'pira.exe')) { throw 'Uninstall left Pira executable.' }
 if ((Get-FileHash -LiteralPath $fixture -Algorithm SHA256).Hash -cne $fixtureHash) { throw 'Unrelated fixture changed.' }
 $digest = (Get-FileHash -LiteralPath $msi -Algorithm SHA256).Hash.ToLowerInvariant()
 "$digest  $(Split-Path -Leaf $msi)" | Set-Content -LiteralPath (Join-Path $OutputDirectory 'SHA256SUMS') -Encoding ascii
 Copy-Item -LiteralPath (Join-Path $ArtifactDirectory 'BUILD-INFO.json') -Destination (Join-Path $OutputDirectory 'BUILD-INFO.json')
 'Unsigned MSI install, same-version repair, exact installed CLI and uninstall passed on hosted runner. No Authenticode or standard-user certification.'
}
finally {
 # Only the disposable runner's dedicated staging directory is removed.
 Remove-Item -LiteralPath $work -Recurse -Force
}
