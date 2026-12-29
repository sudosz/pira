# Hosted Windows native installer rehearsal only. No publication or signing.
[CmdletBinding()]
param(
 [Parameter(Mandatory)][string]$PayloadDirectory,
 [Parameter(Mandatory)][string]$OutputDirectory,
 [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string]$Commit
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Only run this installer lifecycle test on a disposable hosted CI runner.' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$receipt = Get-Content -LiteralPath (Join-Path $PayloadDirectory 'INSTALLER-PROVENANCE.json') -Raw | ConvertFrom-Json
if ($receipt.schema -cne 'pira-native-wrapper-rehearsal-v1' -or $receipt.source_commit -cne 'd330c13828fecb23badfb53c9edabbecf35c2b2b' -or $receipt.packaging_commit -cne $Commit -or $receipt.target -cne 'windows-x64' -or $receipt.version -cne '0.1.0-alpha.4') { throw 'Wrong signed payload receipt.' }
$version = $receipt.version; $msiVersion = '0.1.4'
$payload = Join-Path $PayloadDirectory 'payload'
if (@(Get-ChildItem -LiteralPath $payload -File).Count -ne @($receipt.files.PSObject.Properties).Count) { throw 'Unexpected staged payload inventory.' }
foreach ($property in $receipt.files.PSObject.Properties) {
 if ((Get-FileHash -LiteralPath (Join-Path $payload $property.Name) -Algorithm SHA256).Hash.ToLowerInvariant() -cne $property.Value) { throw "Staged payload differs: $($property.Name)" }
}
$wix = Join-Path $env:WIX 'bin'
$candle = Join-Path $wix 'candle.exe'; $light = Join-Path $wix 'light.exe'
foreach ($tool in @($candle,$light)) {
 if (-not (Test-Path -LiteralPath $tool -PathType Leaf) -or (Get-Item -LiteralPath $tool).VersionInfo.FileVersion -notmatch '^3\.14\.') { throw 'Expected reviewed WiX 3.14 family on the hosted runner.' }
}
$install = Join-Path $env:LOCALAPPDATA 'Pira Alpha'
if (Test-Path -LiteralPath $install) { throw 'Refusing to touch an existing Pira installation.' }
if (Test-Path 'HKCU:\Software\Pira\AlphaInstaller') { throw 'Refusing to touch existing installer registration.' }
$work = Join-Path $env:RUNNER_TEMP ('pira-msi-' + [Guid]::NewGuid().ToString('N'))
$obj = Join-Path $work 'pira.wixobj'
$priorObj = Join-Path $work 'fixture-older.wixobj'
$priorMsi = Join-Path $work 'fixture-older-registration.msi'
$pdb = Join-Path $work 'pira.wixpdb'
$priorPdb = Join-Path $work 'fixture-older-registration.wixpdb'
New-Item -ItemType Directory -Path $work | Out-Null
if (Test-Path -LiteralPath $OutputDirectory) { throw 'Refusing pre-existing native output directory.' }
New-Item -ItemType Directory -Path $OutputDirectory | Out-Null
$msi = Join-Path $OutputDirectory "Pira-$version-windows-x64.msi"
$fixture = Join-Path $work 'retained.txt'; Set-Content -LiteralPath $fixture -Value 'untouched'
$fixtureHash = (Get-FileHash -LiteralPath $fixture -Algorithm SHA256).Hash
function Invoke-Msi([string[]]$Arguments) {
 $result = Start-Process msiexec.exe -ArgumentList $Arguments -Wait -PassThru
 if ($result.ExitCode -ne 0) { throw "Windows Installer failed: $($result.ExitCode)" }
}
try {
 Write-Host "WiX compiler version: $((Get-Item -LiteralPath $candle).VersionInfo.FileVersion)"
 & $candle -nologo -arch x64 "-dMsiVersion=$msiVersion" "-dDisplayVersion=$version" "-dPayloadDir=$payload" -out $obj (Join-Path $PSScriptRoot 'Pira.wxs')
 if ($LASTEXITCODE -ne 0) { throw 'WiX compile failed.' }
 & $light -nologo -out $msi -pdbout $pdb $obj
 if ($LASTEXITCODE -ne 0) { throw 'WiX link/validation failed.' }
 if (-not (Test-Path -LiteralPath $pdb -PathType Leaf)) { throw 'WiX debug output was not isolated as requested.' }
 Write-Host ("Isolated WiX debug output: {0} ({1} bytes)" -f (Split-Path -Leaf $pdb),(Get-Item -LiteralPath $pdb).Length)
 # Build a private older registration-version fixture using the identical verified
 # payload. This tests MSI upgrade mechanics, not alpha.3 binary migration.
 & $candle -nologo -arch x64 '-dMsiVersion=0.1.3' '-dDisplayVersion=0.1.0-alpha.3-fixture' "-dPayloadDir=$payload" -out $priorObj (Join-Path $PSScriptRoot 'Pira.wxs')
 if ($LASTEXITCODE -ne 0) { throw 'Synthetic upgrade fixture compile failed.' }
 & $light -nologo -out $priorMsi -pdbout $priorPdb $priorObj
 if ($LASTEXITCODE -ne 0) { throw 'Synthetic upgrade fixture link failed.' }
 if (-not (Test-Path -LiteralPath $priorPdb -PathType Leaf)) { throw 'Synthetic WiX debug output was not isolated as requested.' }
 Invoke-Msi @('/i',('"'+$priorMsi+'"'),'/qn','/norestart')
 if ((Get-ItemProperty -LiteralPath 'HKCU:\Software\Pira\AlphaInstaller' -Name Version).Version -cne '0.1.0-alpha.3-fixture') { throw 'Synthetic older registration missing.' }
 Invoke-Msi @('/i',('"'+$msi+'"'),'/qn','/norestart')
 if ((Get-ItemProperty -LiteralPath 'HKCU:\Software\Pira\AlphaInstaller' -Name Version).Version -cne $version) { throw 'Upgrade did not register actual version.' }
 $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Pira Alpha/Pira (Alpha).lnk'
 $shell = New-Object -ComObject WScript.Shell
 try {
  $target = $shell.CreateShortcut($shortcut).TargetPath
  if ([IO.Path]::GetFullPath($target) -ine [IO.Path]::GetFullPath((Join-Path $install 'pira-desktop.exe'))) { throw 'Start menu shortcut does not point to desktop executable.' }
 } finally { [void][Runtime.InteropServices.Marshal]::ReleaseComObject($shell) }
 $downgradeLog = Join-Path $work 'downgrade.log'
 $downgrade = Start-Process msiexec.exe -ArgumentList @('/i',('"'+$priorMsi+'"'),'/qn','/norestart','/l*v',('"'+$downgradeLog+'"')) -Wait -PassThru
 if ($downgrade.ExitCode -eq 0 -or -not (Select-String -LiteralPath $downgradeLog -SimpleMatch 'A newer Pira alpha is already installed.')) { throw 'Expected explicit downgrade refusal absent.' }
 if ((Get-ItemProperty -LiteralPath 'HKCU:\Software\Pira\AlphaInstaller' -Name Version).Version -cne $version) { throw 'Downgrade altered registration.' }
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
 Copy-Item -LiteralPath (Join-Path $PayloadDirectory 'INSTALLER-PROVENANCE.json') -Destination (Join-Path $OutputDirectory 'INSTALLER-PROVENANCE.json')
 Copy-Item -LiteralPath (Join-Path $payload 'BUILD-INFO.json') -Destination (Join-Path $OutputDirectory 'BUILD-INFO.json')
 Write-Host 'Native output inventory (name, bytes, directory):'
 Get-ChildItem -LiteralPath $OutputDirectory -Force | Sort-Object Name | ForEach-Object {
  $bytes = if ($_.PSIsContainer) { 0 } else { $_.Length }
  Write-Host ("Native output: {0} ({1} bytes, directory={2})" -f $_.Name,$bytes,$_.PSIsContainer)
 }
 'Unsigned MSI synthetic older-registration upgrade, explicit downgrade refusal, shortcut, same-version repair, exact installed CLI and uninstall passed. No old binary migration, Authenticode or standard-user certification.'
}
finally {
 # Only the disposable runner's dedicated staging directory is removed.
 Remove-Item -LiteralPath $work -Recurse -Force
}
