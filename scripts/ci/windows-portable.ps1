# Windows x64 portable artifact rehearsal; no native distribution signature or installer.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Pack', 'Inspect', 'Verify')][string] $Mode,
    [Parameter(Mandatory)][string] $ArtifactDirectory,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string] $Commit,
    [ValidateSet('debug', 'release')][string] $BuildProfile = 'debug',
    [string] $Binaries = ""
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$artifact = [IO.Path]::GetFullPath($ArtifactDirectory)
if (!$Binaries) { $Binaries = "target/$BuildProfile" }
$binaryDir = [IO.Path]::GetFullPath($Binaries)
$zipName = "Pira-Windows-x64-$BuildProfile.zip"
$sourceName = 'Pira-Source.tar.gz'
$sourceHelper = Join-Path $PSScriptRoot 'windows-source.py'
$infoName = 'BUILD-INFO.json'
$manifests = @($zipName, $sourceName, $infoName)
$exeNames = @('pira.exe', 'pira-desktop.exe')
$notices = [ordered]@{
    'README.md' = 'README.md'
    'CHANGELOG.md' = 'CHANGELOG.md'
    'LICENSE' = 'LICENSE'
    'LICENSE-APACHE' = 'LICENSE-APACHE'
    'MIT-legacy.txt' = 'docs/licenses/MIT-legacy.txt'
    'licensing.md' = 'docs/licensing.md'
    'Inter-OFL.txt' = 'apps/desktop/fonts/Inter-OFL.txt'
    'Vazirmatn-OFL.txt' = 'apps/desktop/fonts/Vazirmatn-OFL.txt'
    'JetBrainsMono-OFL.txt' = 'apps/desktop/fonts/JetBrainsMono-OFL.txt'
}

function Invoke-Checked([string] $Command, [string[]] $Arguments) {
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Command failed with exit code $LASTEXITCODE" }
}

function Assert-X64PE([string] $Path) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        if ($reader.BaseStream.Length -lt 64 -or $reader.ReadUInt16() -ne 0x5a4d) { throw "Not a PE file: $Path" }
        $reader.BaseStream.Position = 0x3c
        $pe = $reader.ReadUInt32()
        if ($pe -lt 64 -or ([long]$pe + 26) -gt $reader.BaseStream.Length) { throw "Invalid PE header: $Path" }
        $reader.BaseStream.Position = $pe
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) { throw "Not PE AMD64: $Path" }
        $reader.BaseStream.Position = $pe + 20
        $optionalSize = $reader.ReadUInt16()
        $characteristics = $reader.ReadUInt16()
        if ($optionalSize -lt 2 -or ($characteristics -band 2) -eq 0 -or
            ($characteristics -band 0x2000) -ne 0 -or $reader.ReadUInt16() -ne 0x20b) {
            throw "Not a PE32+ executable: $Path"
        }
    } finally { $reader.Dispose() }
}

function Get-ManifestLines([string] $Directory) {
    foreach ($name in $manifests) {
        $hash = (Get-FileHash -LiteralPath (Join-Path $Directory $name) -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $name"
    }
}

function Assert-ExactGitFile([string] $File, [string] $GitPath) {
    $expected = Invoke-Checked git @('-C', $root, 'rev-parse', "${Commit}:$GitPath")
    $actual = Invoke-Checked git @('-C', $root, 'hash-object', '--no-filters', $File)
    if ($actual -cne $expected) { throw "Does not match the exact Git commit: $GitPath" }
}

function Test-DesktopEntrypoint([string] $Executable, [string] $Fixture) {
    # This known incomplete invocation loads the desktop executable and reaches
    # its own argument parser before initializing graphics or touching files.
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.WorkingDirectory = $Fixture
    $start.UseShellExecute = $false
    $start.RedirectStandardError = $true
    $start.ArgumentList.Add('--organize')
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stderr = $process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit(10000)) {
            $process.Kill($true)
            throw 'Desktop argument probe timed out'
        }
        if ($process.ExitCode -ne 2 -or $stderr.GetAwaiter().GetResult() -notmatch
            'Usage: pira-desktop --organize FOLDER FILE\.\.\.') {
            throw "Unexpected desktop argument probe (exit $($process.ExitCode)): $($stderr.GetAwaiter().GetResult())"
        }
    } finally { $process.Dispose() }
}

if ((Invoke-Checked git @('-C', $root, 'rev-parse', 'HEAD')) -cne $Commit) {
    throw 'The checkout does not match the full requested commit'
}
if ($Mode -eq 'Pack') {
    # Stage on the same volume as the final directory, including on Windows
    # runners where the system temp and runner temp can be different drives.
    $parent = Split-Path -Parent $artifact
    $work = (New-Item -ItemType Directory -Path (Join-Path $parent ("pira-win-" + [guid]::NewGuid().ToString('N')))).FullName
} else {
    $work = [IO.Directory]::CreateTempSubdirectory('pira-win-').FullName
}
try {
    if ($Mode -eq 'Pack') {
        if (Test-Path -LiteralPath $artifact) { throw 'Use an unused artifact output directory' }
        $out = (New-Item -ItemType Directory -Path (Join-Path $work 'artifact')).FullName
        $sources = Join-Path $work 'pira-source'
        $gitTar = Join-Path $work 'git.tar'
        # Git archive can apply the host's checkout line endings even though
        # it reads a commit. Keep committed LF bytes in both Windows artifacts.
        Invoke-Checked git @('-C', $root, '-c', 'core.autocrlf=false', '-c', 'core.eol=lf', '-c', 'tar.umask=0022',
            'archive', '--format=tar', "--output=$gitTar", '--prefix=pira-source/', $Commit)
        Invoke-Checked tar @('-xf', $gitTar, '-C', $work)
        foreach ($gitPath in @($notices.Values) + @('Cargo.lock')) {
            Assert-ExactGitFile (Join-Path $sources $gitPath) $gitPath
        }
        Write-Output 'Staged notices and Cargo.lock match the exact Git commit.'
        Push-Location $sources
        try {
            if ((Test-Path '.cargo/config') -or (Test-Path '.cargo/config.toml')) { throw 'Unexpected Cargo configuration' }
            New-Item -ItemType Directory -Path '.cargo' -Force | Out-Null
            $config = Invoke-Checked cargo @('vendor', '--locked', '--versioned-dirs', 'vendor')
            [IO.File]::WriteAllLines((Join-Path $sources '.cargo/config.toml'), [string[]]@($config))
            Invoke-Checked cargo @('metadata', '--offline', '--locked', '--format-version', '1') | Out-Null
        } finally { Pop-Location }
        Invoke-Checked python @($sourceHelper, 'pack', $gitTar, $sources, (Join-Path $out $sourceName))
        $info = Join-Path $out $infoName
        [ordered]@{
            commit = $Commit
            architecture = 'x64'
            profile = $BuildProfile
            unsigned = $true
            source = $sourceName
            rust = (Invoke-Checked rustc @('--version'))
        } | ConvertTo-Json | Set-Content -LiteralPath $info -Encoding utf8
        $zip = [IO.Compression.ZipFile]::Open((Join-Path $out $zipName), [IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($name in $exeNames) {
                $path = Join-Path $binaryDir $name
                Assert-X64PE $path
                [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $path, $name) | Out-Null
            }
            foreach ($name in $notices.Keys) {
                [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $sources $notices[$name]), $name) | Out-Null
            }
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $info, $infoName) | Out-Null
        } finally { $zip.Dispose() }
        Get-ManifestLines $out | Set-Content -LiteralPath (Join-Path $out 'SHA256SUMS') -Encoding ascii
        Move-Item -LiteralPath $out -Destination $artifact
        return
    }

    $manifest = Get-Content -LiteralPath (Join-Path $artifact 'SHA256SUMS')
    if (($manifest -join "`n") -cne ((Get-ManifestLines $artifact) -join "`n")) { throw 'Artifact checksums did not match' }
    $info = Get-Content -LiteralPath (Join-Path $artifact $infoName) -Raw | ConvertFrom-Json
    if ($info.commit -cne $Commit -or $info.architecture -cne 'x64' -or $info.profile -cne $BuildProfile -or
        $info.source -cne $sourceName -or $info.unsigned -cne $true) { throw 'Unexpected build metadata' }

    # Validate the list before extraction, including duplicates and any unexpected paths.
    $extract = Join-Path $work 'extracted'
    $zip = [IO.Compression.ZipFile]::OpenRead((Join-Path $artifact $zipName))
    try {
        $expected = @($exeNames + @($notices.Keys) + @($infoName))
        $entries = @($zip.Entries | ForEach-Object FullName)
        if (($entries.Count -ne $expected.Count) -or
            (($entries | Sort-Object -CaseSensitive) -join "`n") -cne (($expected | Sort-Object -CaseSensitive) -join "`n")) {
            throw 'Windows ZIP has missing, duplicate or unexpected entries'
        }
        [IO.Compression.ZipFileExtensions]::ExtractToDirectory($zip, $extract)
    } finally { $zip.Dispose() }
    if ((Get-FileHash -LiteralPath (Join-Path $extract $infoName)).Hash -cne
        (Get-FileHash -LiteralPath (Join-Path $artifact $infoName)).Hash) { throw 'ZIP build metadata differs from the verified manifest' }
    foreach ($name in $exeNames) { Assert-X64PE (Join-Path $extract $name) }
    foreach ($name in $notices.Keys) { Assert-ExactGitFile (Join-Path $extract $name) $notices[$name] }

    Invoke-Checked python @($sourceHelper, 'verify', (Join-Path $artifact $sourceName), $Commit)
    Write-Output 'Windows archive and corresponding source passed the exact-commit and architecture checks.'

    if ($Mode -eq 'Verify') {
        if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
            throw 'The executable checks require a native Windows x64 PowerShell process'
        }
        $fixture = (New-Item -ItemType Directory -Path (Join-Path $work 'synthetic fixture')).FullName
        $sample = Join-Path $fixture 'report.txt'
        [IO.File]::WriteAllText($sample, 'fixture')
        $before = (Get-FileHash -LiteralPath $sample).Hash
        $cli = Join-Path $extract 'pira.exe'
        if ((Invoke-Checked $cli @('--version')) -notmatch '^pira \d+\.\d+\.\d+-alpha\.\d+$') { throw 'Unexpected CLI version output' }
        $scan = Invoke-Checked $cli @('scan', $fixture) | ConvertFrom-Json
        if ($scan.logical_bytes -ne 7 -or $scan.error_count -ne 0 -or $scan.truncated -or $scan.cancelled -or
            @($scan.files).Count -ne 1 -or $scan.files[0].category -cne 'document' -or
            (Get-FileHash -LiteralPath $sample).Hash -cne $before) { throw 'Unexpected scan, or the synthetic fixture changed' }
        Invoke-Checked python @('-B', (Join-Path $PSScriptRoot 'smoke-portable-cli-transfer.py'), $cli)
        Test-DesktopEntrypoint (Join-Path $extract 'pira-desktop.exe') $fixture
        Invoke-Checked python @('-B', (Join-Path $PSScriptRoot 'test-windows-transfer-menu.py'),
            (Join-Path $extract 'pira-desktop.exe'))
        Write-Output 'Packaged CLI ran and packaged desktop reached its argument parser; no installer was tested.'
        if (($env:CIRCLECI -ceq 'true' -and $env:CIRCLE_JOB -ceq 'verify-unsigned-windows-portable') -or
            ($env:GITHUB_ACTIONS -ceq 'true' -and $env:RUNNER_ENVIRONMENT -ceq 'github-hosted' -and $BuildProfile -ceq 'release')) {
            $uiFixturePath = (New-Item -ItemType Directory -Path (Join-Path $work 'synthetic desktop profile')).FullName
            $legacy = Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
            $uiProbe = [Diagnostics.ProcessStartInfo]::new($legacy)
            $uiProbe.UseShellExecute = $false
            foreach ($arg in @('-NoLogo','-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',
                (Join-Path $PSScriptRoot 'smoke-windows-desktop.ps1'),'-Executable',
                (Join-Path $extract 'pira-desktop.exe'),'-Fixture',$uiFixturePath)) {
                $uiProbe.ArgumentList.Add($arg)
            }
            $ui = [Diagnostics.Process]::Start($uiProbe)
            try {
                if (!$ui.WaitForExit(100000)) {
                    $ui.Kill($true)
                    $ui.WaitForExit(5000) | Out-Null
                    throw 'Native Windows desktop UI probe timed out.'
                }
                if ($ui.ExitCode -ne 0) { throw 'Native Windows desktop UI probe failed (see exact UI result above).' }
            } finally { $ui.Dispose() }
        } else {
            Write-Output 'Windows desktop UI: NOT TESTED (not the disposable native CI worker).'
        }
    }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
