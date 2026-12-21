# CircleCI-only handoff for the existing unsigned portable artifact contract.
param([Parameter(Mandatory)][ValidateSet('Pack', 'Verify')][string] $Mode)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Test-PowerShellCore([string] $Path) {
    if (!$Path) { return $false }
    # Perform these checks in that executable, not in Windows PowerShell 5.1.
    $probe = @'
if (!$IsWindows -or $PSVersionTable.PSVersion -lt [version]'7.4' -or
    [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64' -or
    !$([IO.Directory].GetMethod('CreateTempSubdirectory', [type[]]@([string]))) -or
    !$([Diagnostics.ProcessStartInfo].GetProperty('ArgumentList'))) { exit 1 }
exit 0
'@
    # Legacy Windows PowerShell's native argument quoting does not preserve
    # embedded quotes reliably; an encoded command crosses that boundary exactly.
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($probe))
    & $Path -NoLogo -NoProfile -NonInteractive -EncodedCommand $encoded | Out-Null
    return $LASTEXITCODE -eq 0
}

$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
Push-Location $root
$scratch = $null
try {
    if ($env:CIRCLECI -ne 'true' -or $env:OS -ne 'Windows_NT' -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
        throw 'The portable acceptance lane requires the disposable native x64 CircleCI executor.'
    }
    $commit = & git rev-parse HEAD
    if ($LASTEXITCODE -ne 0 -or $commit -cnotmatch '^[0-9a-f]{40}$' -or $commit -cne $env:CIRCLE_SHA1) {
        throw 'The checkout does not match the pipeline commit.'
    }
    $artifact = Join-Path $root 'pira-win-out'
    $runtime = Get-Command pwsh.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    $pwsh = if ($runtime) { $runtime.Path }
    if (!(Test-PowerShellCore $pwsh)) {
        # Source and SHA-256: https://github.com/PowerShell/PowerShell/releases/tag/v7.4.22
        # Do not install software or alter the runner's PATH for PowerShell.
        $scratch = (New-Item -ItemType Directory -Path (
            Join-Path $env:TEMP ('pira-pwsh-' + [guid]::NewGuid().ToString('N'))
        )).FullName
        $zip = Join-Path $scratch 'PowerShell-7.4.22-win-x64.zip'
        Invoke-WebRequest -UseBasicParsing -TimeoutSec 180 -Uri (
            'https://github.com/PowerShell/PowerShell/releases/download/v7.4.22/PowerShell-7.4.22-win-x64.zip'
        ) -OutFile $zip
        $expected = '5f89f51860a1a3b07937945663afd7cbd44387361ff9985f5758939cb9bd6359'
        if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ine $expected) {
            throw 'PowerShell bootstrap checksum mismatch.'
        }
        $extract = Join-Path $scratch 'extract'
        Expand-Archive -LiteralPath $zip -DestinationPath $extract
        $pwsh = Join-Path $extract 'pwsh.exe'
        if (!(Test-PowerShellCore $pwsh)) { throw 'The portable PowerShell 7 runtime check failed.' }
    }

    if ($Mode -eq 'Pack') {
        & (Join-Path $PSScriptRoot 'circle-native-copy.ps1') -ProvisionOnly
        $channel = (Select-String -Path rust-toolchain.toml -Pattern '^channel = "([0-9]+\.[0-9]+\.[0-9]+)"$').Matches[0].Groups[1].Value
        $env:RUSTUP_TOOLCHAIN = "${channel}-x86_64-pc-windows-msvc"
        $env:CARGO_TARGET_DIR = Join-Path $root 'target'
        $env:CARGO_INCREMENTAL = '0'
        & cargo build --locked -p pira-cli -p pira-desktop
        if ($LASTEXITCODE -ne 0) { throw 'Windows portable build failed.' }
    } else {
        $files = @(Get-ChildItem -LiteralPath $artifact -Force | Sort-Object Name)
        $expected = @('BUILD-INFO.json', 'Pira-Source.tar.gz', 'Pira-Windows-x64-debug.zip', 'SHA256SUMS')
        if (($files.Name -join '|') -cne ($expected -join '|') -or
            @($files | Where-Object { $_.PSIsContainer -or ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) }).Count) {
            throw 'Unexpected files in the Windows workspace handoff.'
        }
    }

    $package = Join-Path $PSScriptRoot 'windows-portable.ps1'
    & $pwsh -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $package -Mode $Mode -ArtifactDirectory $artifact -Commit $commit
    if ($LASTEXITCODE -ne 0) { throw "Windows portable $Mode failed." }
    if ($Mode -eq 'Verify') {
        # CircleCI can collect artifacts after a failed run step. Publish only
        # a distinct path that does not exist until verification has passed.
        $verified = Join-Path $root 'pira-win-verified'
        if (Test-Path -LiteralPath $verified) { throw 'The verified artifact output must not already exist.' }
        Move-Item -LiteralPath $artifact -Destination $verified
    }
} finally {
    Pop-Location
    if ($scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
