# Pira explicit-alpha portable installer; the filename opts into alpha. No elevation or OS trust bypass.
[CmdletBinding()]
param([switch]$Alpha=$true,[switch]$Review)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $Alpha) { throw 'Pira is an early alpha. Pass -Alpha to opt in.' }
if ($env:OS -ne 'Windows_NT' -or [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -ne 'X64') { throw 'This bootstrap supports Windows x64 only.' }
$version = '0.1.0-alpha.4'
$url = "https://github.com/sudosz/pira/releases/download/v$version/Pira-Windows-x64-release.zip"
$hash = 'e6428da4640fb4a7370225f6f31cab5809f6057b3a32d41a753656126004c115'
$expected = @('pira.exe','pira-desktop.exe','README.md','CHANGELOG.md','LICENSE','LICENSE-APACHE','MIT-legacy.txt','licensing.md','Inter-OFL.txt','JetBrainsMono-OFL.txt','Vazirmatn-OFL.txt','BUILD-INFO.json')
function Compare-AlphaVersion([string]$Installed,[string]$Target) {
    $pattern = '^(\d+)\.(\d+)\.(\d+)-alpha\.(\d+)$'
    $a=[regex]::Match($Installed,$pattern); $b=[regex]::Match($Target,$pattern)
    if (-not $a.Success -or -not $b.Success) { throw 'Unknown version; refusing uncertain upgrade or downgrade.' }
    for ($i=1;$i -le 4;$i++) {
        $x=[int]$a.Groups[$i].Value; $y=[int]$b.Groups[$i].Value
        if ($x -lt $y) { return -1 }; if ($x -gt $y) { return 1 }
    }; return 0
}
function Assert-PlainDirectory([string]$Path) {
    $item=Get-Item -LiteralPath $Path -Force
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Unexpected directory: $Path" }
}
function Assert-Payload([string]$Source,[string]$Destination) {
    Assert-PlainDirectory $Destination
    $files=@(Get-ChildItem -LiteralPath $Destination -Force)
    if ($files.Count -ne $expected.Count) { throw 'Existing version differs; refusing overwrite.' }
    foreach ($name in $expected) {
        $f=Get-Item -LiteralPath (Join-Path $Destination $name) -Force
        if ($f.PSIsContainer -or ($f.Attributes -band [IO.FileAttributes]::ReparsePoint) -or (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash -cne (Get-FileHash -LiteralPath (Join-Path $Source $name) -Algorithm SHA256).Hash) { throw "Payload differs: $name" }
    }
}
$work=Join-Path ([IO.Path]::GetTempPath()) ('pira-alpha-'+[Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($work)
try {
    $zip=Join-Path $work 'Pira.zip'
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $zip -MaximumRedirection 5 -TimeoutSec 120
    if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant() -cne $hash) { throw 'Package checksum differs.' }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive=[IO.Compression.ZipFile]::OpenRead($zip)
    try {
        if ($archive.Entries.Count -ne $expected.Count) { throw 'Unexpected ZIP inventory.' }
        $seen=@{}; $total=0L
        foreach ($entry in $archive.Entries) {
            if ($entry.FullName -cnotin $expected -or $seen.ContainsKey($entry.FullName) -or $entry.Length -le 0 -or $entry.Length -gt 134217728 -or (($entry.ExternalAttributes -shr 16) -band 0xF000) -notin @(0,0x8000)) { throw 'Unexpected ZIP entry.' }
            $seen[$entry.FullName]=$true; $total+=$entry.Length
            if ($total -gt 268435456) { throw 'ZIP expansion exceeds limit.' }
        }
    } finally { $archive.Dispose() }
    $payload=Join-Path $work 'payload'; Expand-Archive -LiteralPath $zip -DestinationPath $payload
    $info=Get-Content -LiteralPath (Join-Path $payload 'BUILD-INFO.json') -Raw | ConvertFrom-Json
    if ($info.commit -cne 'd330c13828fecb23badfb53c9edabbecf35c2b2b' -or $info.architecture -cne 'x64' -or $info.profile -cne 'release') { throw 'Package metadata differs.' }
    if ($Review) { Write-Host 'Verified immutable Windows portable package. Review only; nothing installed.'; return }
    if (-not $env:LOCALAPPDATA -or -not [IO.Path]::IsPathRooted($env:LOCALAPPDATA)) { throw 'LOCALAPPDATA unavailable.' }
    $root=Join-Path $env:LOCALAPPDATA 'Programs/Pira Alpha'
    if (Test-Path -LiteralPath $root) { Assert-PlainDirectory $root } else { [void][IO.Directory]::CreateDirectory($root) }
    $marker=Join-Path $root 'current.json'
    if (Test-Path -LiteralPath $marker) {
        $item=Get-Item -LiteralPath $marker -Force
        if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Unexpected version marker.' }
        $state=Get-Content -LiteralPath $marker -Raw | ConvertFrom-Json
        if ($state.schema -cne 'pira-portable-install-v1' -or (Compare-AlphaVersion $state.version $version) -gt 0) { throw 'Refusing downgrade or unknown installation.' }
    }
    $dest=Join-Path $root $version
    if (Test-Path -LiteralPath $dest) {
        Assert-Payload $payload $dest
        foreach ($exe in @('pira.exe','pira-desktop.exe')) {
            if ((Get-Content -LiteralPath (Join-Path $dest $exe) -Stream Zone.Identifier -Raw) -notmatch 'ZoneId=3') { throw 'Existing Internet-origin mark is missing; no security override applied.' }
        }
    }
    else {
        $stage=Join-Path $root ('.stage-'+[Guid]::NewGuid().ToString('N'))
        [void][IO.Directory]::CreateDirectory($stage)
        try {
            foreach ($name in $expected) { Copy-Item -LiteralPath (Join-Path $payload $name) -Destination (Join-Path $stage $name) }
            Assert-Payload $payload $stage
            # Preserve the Internet-origin mark on executables, never disable SmartScreen.
            foreach ($exe in @('pira.exe','pira-desktop.exe')) {
                $file=Join-Path $stage $exe
                Set-Content -LiteralPath $file -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=$url" -Encoding ascii
                if ((Get-Content -LiteralPath $file -Stream Zone.Identifier -Raw) -notmatch 'ZoneId=3') { throw 'Cannot preserve Internet-origin mark.' }
            }
            [IO.Directory]::Move($stage,$dest)
        } finally { if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force } }
    }
    $programs=[Environment]::GetFolderPath('Programs')
    if (-not $programs -or -not [IO.Path]::IsPathRooted($programs)) { throw 'Start menu directory unavailable.' }
    $link=Join-Path $programs 'Pira (Alpha).lnk'
    $shell=New-Object -ComObject WScript.Shell
    try {
        if (Test-Path -LiteralPath $link) {
            $existing=$shell.CreateShortcut($link).TargetPath
            $rootPrefix=$root+[IO.Path]::DirectorySeparatorChar
            if (-not $existing.StartsWith($rootPrefix,[StringComparison]::OrdinalIgnoreCase) -or $existing.Substring($rootPrefix.Length) -notmatch '^\d+\.\d+\.\d+-alpha\.\d+\\pira-desktop\.exe$') { throw 'Existing Start menu shortcut is not owned by this installer.' }
        }
        $shortcut=$shell.CreateShortcut($link); $shortcut.TargetPath=Join-Path $dest 'pira-desktop.exe'; $shortcut.WorkingDirectory=$dest; $shortcut.Save()
    } finally { [void][Runtime.InteropServices.Marshal]::ReleaseComObject($shell) }
    $newMarker=Join-Path $root ('.current-'+[Guid]::NewGuid().ToString('N')+'.json')
    try {
        @{schema='pira-portable-install-v1';version=$version;sha256=$hash} | ConvertTo-Json -Compress | Set-Content -LiteralPath $newMarker -Encoding ascii
        if (Test-Path -LiteralPath $marker) { [IO.File]::Replace($newMarker,$marker,$null) } else { [IO.File]::Move($newMarker,$marker) }
    } finally { if (Test-Path -LiteralPath $newMarker) { Remove-Item -LiteralPath $newMarker } }
    Write-Host "Pira $version portable files: $dest. Open Pira (Alpha) from Start. Older versions and settings were retained. Windows publisher signing is not available; follow SmartScreen."
} finally { Remove-Item -LiteralPath $work -Recurse -Force }
