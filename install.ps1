# Pira alpha one-command installer for Windows x64.
# No elevation, no downloaded script execution, no package manager, and no OS trust bypass.
[CmdletBinding()]
param([switch]$Alpha,[switch]$Review,[switch]$Rollback)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($env:OS -ne 'Windows_NT') { throw 'This installer supports Windows only; use install.sh on Linux or macOS.' }
if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -ne 'X64') {
    throw 'Pira 0.1.0-alpha.4 supports Windows x64 only. ARM64 and x86 builds are not published.'
}

$version = '0.1.0-alpha.4'
$commit = 'd330c13828fecb23badfb53c9edabbecf35c2b2b'
$releaseBase = "https://github.com/sudosz/pira/releases/download/v$version"
$releaseManifestHash = '78bf0875af9791e443c5ad89df61faf541c9bbbdcb68fb196f60c9618ae54adf'
$url = "$releaseBase/Pira-Windows-x64-release.zip"
$hash = 'e6428da4640fb4a7370225f6f31cab5809f6057b3a32d41a753656126004c115'
$assetSize = 11877208
$expected = @('pira.exe','pira-desktop.exe','README.md','CHANGELOG.md','LICENSE','LICENSE-APACHE','MIT-legacy.txt','licensing.md','Inter-OFL.txt','JetBrainsMono-OFL.txt','Vazirmatn-OFL.txt','BUILD-INFO.json')
$markerName = '.pira-install.json'

function Compare-AlphaVersion([string]$Installed,[string]$Target) {
    $pattern = '^(\d+)\.(\d+)\.(\d+)-alpha\.(\d+)$'
    $a = [regex]::Match($Installed, $pattern)
    $b = [regex]::Match($Target, $pattern)
    if (-not $a.Success -or -not $b.Success) { throw 'Unknown version; refusing uncertain upgrade or downgrade.' }
    for ($i = 1; $i -le 4; $i++) {
        $x = [int]$a.Groups[$i].Value
        $y = [int]$b.Groups[$i].Value
        if ($x -lt $y) { return -1 }
        if ($x -gt $y) { return 1 }
    }
    return 0
}

function Assert-PlainDirectory([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected directory: $Path"
    }
}

function Get-OptionalProperty($Object, [string]$Name) {
    $property = $Object.PSObject.Properties[$Name]
    if ($null -eq $property) { return $null }
    return $property.Value
}

function Get-PayloadHashes([string]$Directory) {
    $hashes = [ordered]@{}
    foreach ($name in $expected) {
        $item = Get-Item -LiteralPath (Join-Path $Directory $name) -Force
        if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Unexpected payload entry: $name"
        }
        $hashes[$name] = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    return $hashes
}

function Assert-Payload([string]$Source, [string]$Destination) {
    Assert-PlainDirectory $Destination
    $files = @(Get-ChildItem -LiteralPath $Destination -Force)
    $payloadFiles = @($files | Where-Object { $_.Name -cne $markerName })
    if ($payloadFiles.Count -ne $expected.Count) { throw 'Existing version differs; refusing overwrite.' }
    foreach ($name in $expected) {
        $f = Get-Item -LiteralPath (Join-Path $Destination $name) -Force
        if ($f.PSIsContainer -or ($f.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash -cne
            (Get-FileHash -LiteralPath (Join-Path $Source $name) -Algorithm SHA256).Hash) {
            throw "Payload differs: $name"
        }
    }
    $marker = Join-Path $Destination $markerName
    if (Test-Path -LiteralPath $marker) {
        $item = Get-Item -LiteralPath $marker -Force
        if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Unexpected payload marker.'
        }
    }
}

function Write-VersionMarker([string]$Directory, [string]$MarkerVersion, [string]$MarkerCommit, [string]$MarkerSha256) {
    $hashes = Get-PayloadHashes $Directory
    $marker = [ordered]@{
        schema = 'pira-portable-version-v2'
        version = $MarkerVersion
        commit = $MarkerCommit
        asset = 'Pira-Windows-x64-release.zip'
        trust = 'pinned-release-manifest-v1'
        releaseManifestSha256 = $releaseManifestHash
        sha256 = $MarkerSha256
        files = $hashes
    }
    $path = Join-Path $Directory $markerName
    $tmp = Join-Path $Directory ('.marker-' + [Guid]::NewGuid().ToString('N') + '.json')
    try {
        $marker | ConvertTo-Json -Compress -Depth 5 | Set-Content -LiteralPath $tmp -Encoding ASCII
        if (Test-Path -LiteralPath $path) { [IO.File]::Replace($tmp, $path, $null) } else { [IO.File]::Move($tmp, $path) }
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
    }
}

function Assert-VersionMarker([string]$Directory, [string]$ExpectedVersion, [string]$ExpectedSha256) {
    Assert-PlainDirectory $Directory
    $path = Join-Path $Directory $markerName
    if (-not (Test-Path -LiteralPath $path)) {
        throw "Legacy or markerless Pira version cannot be verified; refusing to use $Directory."
    }
    $item = Get-Item -LiteralPath $path -Force
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Unexpected version marker.' }
    $marker = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
    if (($marker.schema -cne 'pira-portable-version-v2') -or ($marker.version -cne $ExpectedVersion) -or
        ($marker.commit -cne $commit) -or
        ($marker.asset -cne 'Pira-Windows-x64-release.zip') -or
        ($marker.trust -cne 'pinned-release-manifest-v1') -or
        ($marker.releaseManifestSha256 -cne $releaseManifestHash) -or
        ($marker.sha256 -cnotmatch '^[0-9a-f]{64}$') -or
        ($ExpectedSha256 -and ($marker.sha256 -cne $ExpectedSha256))) {
        throw 'Version marker differs from pinned release provenance.'
    }
    $entries = @(Get-ChildItem -LiteralPath $Directory -Force)
    $payloadEntries = @($entries | Where-Object { $_.Name -cne $markerName })
    if ($payloadEntries.Count -ne $expected.Count) { throw "Version payload inventory differs: $Directory" }
    $currentHashes = Get-PayloadHashes $Directory
    foreach ($name in $expected) {
        $property = $marker.files.PSObject.Properties[$name]
        if ($null -eq $property -or $property.Value -cne $currentHashes[$name]) {
            throw "Version payload differs: $name"
        }
    }
}

function Download-Verified([string]$Uri, [string]$OutFile) {
    if (-not $Uri.StartsWith('https://', [StringComparison]::Ordinal)) { throw 'Only HTTPS downloads are allowed.' }
    if ($PSVersionTable.PSVersion.Major -ge 6) {
        Invoke-WebRequest -Uri $Uri -OutFile $OutFile -MaximumRedirection 5 -TimeoutSec 120
    } else {
        Invoke-WebRequest -UseBasicParsing -Uri $Uri -OutFile $OutFile -MaximumRedirection 5 -TimeoutSec 120
    }
}

function Set-ShortcutTarget([string]$LinkPath, [string]$TargetPath, [string]$Root) {
    $programs = [Environment]::GetFolderPath('Programs')
    if (-not $programs -or -not [IO.Path]::IsPathRooted($programs)) { throw 'Start menu directory unavailable.' }
    $link = Join-Path $programs $LinkPath
    $shell = New-Object -ComObject WScript.Shell
    try {
        $previous = $null
        if (Test-Path -LiteralPath $link) {
            $existing = $shell.CreateShortcut($link).TargetPath
            $rootPrefix = $Root + [IO.Path]::DirectorySeparatorChar
            if (-not $existing.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase) -or
                $existing.Substring($rootPrefix.Length) -notmatch '^\d+\.\d+\.\d+-alpha\.\d+\\pira-desktop\.exe$') {
                throw 'Existing Start menu shortcut is not owned by this installer.'
            }
            $previous = $existing
        }
        $shortcut = $shell.CreateShortcut($link)
        $shortcut.TargetPath = $TargetPath
        $shortcut.WorkingDirectory = Split-Path -Parent $TargetPath
        $shortcut.Save()
        return $previous
    } finally {
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($shell)
    }
}

function Restore-ShortcutTarget([string]$LinkPath, $PreviousTarget) {
    $programs = [Environment]::GetFolderPath('Programs')
    $link = Join-Path $programs $LinkPath
    if ($null -eq $PreviousTarget) {
        if (Test-Path -LiteralPath $link) { Remove-Item -LiteralPath $link -Force }
        return
    }
    $shell = New-Object -ComObject WScript.Shell
    try {
        $shortcut = $shell.CreateShortcut($link)
        $shortcut.TargetPath = $PreviousTarget
        $shortcut.WorkingDirectory = Split-Path -Parent $PreviousTarget
        $shortcut.Save()
    } finally {
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($shell)
    }
}

function Write-RootMarker([string]$MarkerPath, $State) {
    $tmp = Join-Path (Split-Path -Parent $MarkerPath) ('.current-' + [Guid]::NewGuid().ToString('N') + '.json')
    try {
        $State | ConvertTo-Json -Compress | Set-Content -LiteralPath $tmp -Encoding ASCII
        if (Test-Path -LiteralPath $MarkerPath) { [IO.File]::Replace($tmp, $MarkerPath, $null) } else { [IO.File]::Move($tmp, $MarkerPath) }
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
    }
}

if (-not $env:LOCALAPPDATA -or -not [IO.Path]::IsPathRooted($env:LOCALAPPDATA)) { throw 'LOCALAPPDATA unavailable.' }
$localAppData = [IO.Path]::GetFullPath($env:LOCALAPPDATA)
if ([IO.Path]::GetPathRoot($localAppData) -eq $localAppData) { throw 'Refusing filesystem root as LOCALAPPDATA.' }
$root = [IO.Path]::GetFullPath((Join-Path $localAppData 'Programs/Pira Alpha'))
if ([IO.Path]::GetPathRoot($root) -eq $root -or -not $root.StartsWith($localAppData + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Refusing unsafe install root.'
}
$marker = Join-Path $root 'current.json'
$state = $null
$installedVersion = $null
$installedSha = $null
$previousVersion = $null
$previousSha = $null

if (Test-Path -LiteralPath $root) {
    Assert-PlainDirectory $root
    if (Test-Path -LiteralPath $marker) {
        $markerItem = Get-Item -LiteralPath $marker -Force
        if ($markerItem.PSIsContainer -or ($markerItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Unexpected version marker.' }
        $state = Get-Content -LiteralPath $marker -Raw | ConvertFrom-Json
        if ($state.schema -cne 'pira-portable-install-v1') { throw 'Unknown installation state.' }
        $installedVersion = [string]$state.version
        $installedSha = [string]$state.sha256
        $previousVersion = Get-OptionalProperty $state 'previous'
        $previousSha = Get-OptionalProperty $state 'previousSha256'
        $cmpInstalled = Compare-AlphaVersion $installedVersion $version
        if ($cmpInstalled -gt 0) { throw "Installed Pira $installedVersion is newer than pinned $version; refusing downgrade." }
    } else {
        $entries = @(Get-ChildItem -LiteralPath $root -Force)
        if ($entries.Count -ne 0) { throw 'Existing Pira directory is not managed by this installer; refusing overwrite.' }
    }
}

if ($Rollback) {
    if (-not $previousVersion -or -not $previousSha) { throw 'No previous Pira version is recorded.' }
    if ($previousVersion -notmatch '^\d+\.\d+\.\d+-alpha\.\d+$' -or $previousSha -cnotmatch '^[0-9a-f]{64}$') { throw 'Previous version state is invalid.' }
    $previousDir = Join-Path $root $previousVersion
    Assert-VersionMarker $previousDir $previousVersion $previousSha
    $oldShortcut = Set-ShortcutTarget 'Pira (Alpha).lnk' (Join-Path $previousDir 'pira-desktop.exe') $root
    try {
        $swap = [ordered]@{
            schema = 'pira-portable-install-v1'
            version = $previousVersion
            sha256 = $previousSha
            previous = $installedVersion
            previousSha256 = $installedSha
        }
        Write-RootMarker $marker $swap
    } catch {
        Restore-ShortcutTarget 'Pira (Alpha).lnk' $oldShortcut
        throw
    }
    Write-Host "Rolled back Pira to $previousVersion. Version $installedVersion and settings were retained."
    return
}

if (-not $Review -and $installedVersion -and $installedVersion -ceq $version -and $installedSha -ceq $hash) {
    $currentDir = Join-Path $root $installedVersion
    Assert-VersionMarker $currentDir $installedVersion $hash
    Write-Host "Pira $version is already installed in $currentDir."
    return
}

$work = Join-Path ([IO.Path]::GetTempPath()) ('pira-alpha-' + [Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($work)
$createdPayload = $false
$dest = $null
$shortcutChanged = $false
$oldShortcutTarget = $null
try {
    $manifestFile = Join-Path $work 'release-manifest.json'
    Download-Verified "$releaseBase/release-manifest.json" $manifestFile
    if ((Get-FileHash -LiteralPath $manifestFile -Algorithm SHA256).Hash.ToLowerInvariant() -cne $releaseManifestHash) {
        throw 'Release manifest checksum differs.'
    }
    $releaseManifest = Get-Content -LiteralPath $manifestFile -Raw | ConvertFrom-Json
    if (($releaseManifest.version -cne $version) -or ($releaseManifest.commit -cne $commit)) {
        throw 'Release manifest identity differs.'
    }
    $targets = @($releaseManifest.targets | Where-Object { $_.target -ceq 'windows-x64' })
    if ($targets.Count -ne 1) { throw 'Release manifest has no unique Windows x64 target.' }
    $entries = @($targets[0].files | Where-Object { $_.release_asset -ceq 'Pira-Windows-x64-release.zip' })
    if ($entries.Count -ne 1 -or $entries[0].sha256 -cne $hash -or [int64]$entries[0].size_bytes -ne $assetSize) {
        throw 'Release manifest asset differs.'
    }

    $zip = Join-Path $work 'Pira.zip'
    Download-Verified $url $zip
    if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant() -cne $hash) { throw 'Package checksum differs.' }
    if ((Get-Item -LiteralPath $zip -Force).Length -ne $assetSize) { throw 'Package size differs.' }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        if ($archive.Entries.Count -ne $expected.Count) { throw 'Unexpected ZIP inventory.' }
        $seen = @{}
        $total = 0L
        foreach ($entry in $archive.Entries) {
            if ($entry.FullName -cnotin $expected -or $seen.ContainsKey($entry.FullName) -or $entry.Length -le 0 -or
                $entry.Length -gt 134217728 -or
                (($entry.ExternalAttributes -shr 16) -band 0xF000) -notin @(0,0x8000)) {
                throw 'Unexpected ZIP entry.'
            }
            $seen[$entry.FullName] = $true
            $total += $entry.Length
            if ($total -gt 268435456) { throw 'ZIP expansion exceeds limit.' }
        }
    } finally { $archive.Dispose() }

    $payload = Join-Path $work 'payload'
    Expand-Archive -LiteralPath $zip -DestinationPath $payload
    $info = Get-Content -LiteralPath (Join-Path $payload 'BUILD-INFO.json') -Raw | ConvertFrom-Json
    if ($info.commit -cne $commit -or $info.architecture -cne 'x64' -or $info.profile -cne 'release' -or
        $info.unsigned -ne $true -or $info.source -cne 'Pira-Source.tar.gz') {
        throw 'Package metadata differs.'
    }
    if ($Review) {
        Write-Host 'Verified immutable Windows x64 portable package and signed inventory digest. Review only; nothing installed.'
        Write-Host 'Windows Authenticode signing is not available; this installer does not bypass SmartScreen.'
        return
    }

    if (-not (Test-Path -LiteralPath $root)) { [void][IO.Directory]::CreateDirectory($root) }
    Assert-PlainDirectory $root
    $dest = Join-Path $root $version
    if (Test-Path -LiteralPath $dest) {
        Assert-Payload $payload $dest
        foreach ($exe in @('pira.exe','pira-desktop.exe')) {
            if ((Get-Content -LiteralPath (Join-Path $dest $exe) -Stream Zone.Identifier -Raw) -notmatch 'ZoneId=3') {
                throw 'Existing Internet-origin mark is missing; no security override applied.'
            }
        }
        Assert-VersionMarker $dest $version $hash
    } else {
        $stage = Join-Path $root ('.stage-' + [Guid]::NewGuid().ToString('N'))
        [void][IO.Directory]::CreateDirectory($stage)
        try {
            foreach ($name in $expected) {
                Copy-Item -LiteralPath (Join-Path $payload $name) -Destination (Join-Path $stage $name)
            }
            Assert-Payload $payload $stage
            Write-VersionMarker $stage $version $commit $hash
            # Preserve the Internet-origin mark on executables, never disable SmartScreen.
            foreach ($exe in @('pira.exe','pira-desktop.exe')) {
                $file = Join-Path $stage $exe
                Set-Content -LiteralPath $file -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=$url" -Encoding ascii
                if ((Get-Content -LiteralPath $file -Stream Zone.Identifier -Raw) -notmatch 'ZoneId=3') {
                    throw 'Cannot preserve Internet-origin mark.'
                }
            }
            [IO.Directory]::Move($stage, $dest)
            $createdPayload = $true
        } finally {
            if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
        }
    }

    if ($installedVersion -and $installedVersion -cne $version) {
        $oldDir = Join-Path $root $installedVersion
        if (Test-Path -LiteralPath $oldDir) {
            Assert-VersionMarker $oldDir $installedVersion $installedSha
        }
    }

    $newTarget = Join-Path $dest 'pira-desktop.exe'
    $oldShortcutTarget = Set-ShortcutTarget 'Pira (Alpha).lnk' $newTarget $root
    $shortcutChanged = $true
    $newState = [ordered]@{
        schema = 'pira-portable-install-v1'
        version = $version
        sha256 = $hash
        previous = $installedVersion
        previousSha256 = $installedSha
    }
    Write-RootMarker $marker $newState
    $shortcutChanged = $false
    Write-Host "Pira $version portable files: $dest. Open Pira (Alpha) from Start. Older versions and settings were retained; -Rollback switches versions."
    Write-Host 'Windows Authenticode signing is not available; follow SmartScreen. No elevation or security bypass was used.'
} catch {
    $failure = $_
    if ($shortcutChanged) {
        try { Restore-ShortcutTarget 'Pira (Alpha).lnk' $oldShortcutTarget } catch { }
    }
    if ($createdPayload -and $dest -and (Test-Path -LiteralPath $dest)) {
        try { Remove-Item -LiteralPath $dest -Recurse -Force } catch { }
    }
    throw $failure
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
