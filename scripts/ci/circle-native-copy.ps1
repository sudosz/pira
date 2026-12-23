param([switch]$ProvisionOnly)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Push-Location (Join-Path $PSScriptRoot "../..")
try {
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Expected native AMD64 Windows.' }
    $line = Select-String -Path rust-toolchain.toml -Pattern '^channel = "([0-9]+\.[0-9]+\.[0-9]+)"$'
    if (@($line).Count -ne 1) { throw 'Expected one pinned Rust version.' }
    $toolchain = $line.Matches[0].Groups[1].Value
    $bin = Join-Path $env:USERPROFILE '.cargo\bin'
    $env:Path = $bin + ';' + $env:Path
    if (!(Get-Command rustup -ErrorAction SilentlyContinue)) {
        $scratch = Join-Path $env:TEMP ('pira-rustup-' + [Guid]::NewGuid().ToString('N'))
        [void](New-Item -ItemType Directory -Path $scratch)
        $installer = Join-Path $scratch 'rustup-init.exe'
        try {
            $uri = 'https://static.rust-lang.org/rustup/archive/1.29.0/x86_64-pc-windows-msvc/rustup-init.exe'
            Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $installer -TimeoutSec 180
            $expected = '86478e53f769379d7f0ebfa7c9aa97cb76ca92233f79aa2cc0dbee2efaac73c7'
            if ((Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash -ine $expected) {
                throw 'Rust bootstrap checksum mismatch.'
            }
            & $installer -y --no-modify-path --default-toolchain none --default-host x86_64-pc-windows-msvc
            if ($LASTEXITCODE -ne 0) { throw 'Rust bootstrap failed.' }
        } finally {
            if (Test-Path -LiteralPath $installer) { Remove-Item -LiteralPath $installer }
            Remove-Item -LiteralPath $scratch
        }
    }
    $target = "${toolchain}-x86_64-pc-windows-msvc"
    & rustup run $target rustc --version
    if ($LASTEXITCODE -ne 0) {
        & rustup toolchain install $target --profile minimal
        if ($LASTEXITCODE -ne 0) { throw 'Failed to install pinned MSVC Rust toolchain.' }
    }
    if (!$ProvisionOnly) {
        & rustup run $target rustc --version --verbose
        if ($LASTEXITCODE -ne 0) { throw 'Could not identify the Windows compiler.' }
        & rustup run $target cargo test --locked -p pira-core -p pira-cli -p pira-windows-apps -p pira-windows-directory -- --test-threads=1
        if ($LASTEXITCODE -ne 0) { throw 'Native Windows tests failed.' }
        & rustup run $target cargo test --locked -p pira-windows-apps tests::native_inventory_disposable_ci -- --ignored --exact --nocapture
        if ($LASTEXITCODE -ne 0) { throw 'Native Windows installed-program inventory smoke failed.' }
        & rustup run $target cargo build --locked -p pira-cli --bin pira
        if ($LASTEXITCODE -ne 0) { throw 'Native Windows CLI build failed.' }
        & python scripts/ci/smoke-portable-cli-transfer.py target/debug/pira.exe
        if ($LASTEXITCODE -ne 0) { throw 'Native Windows CLI transfer smoke failed.' }
        & python scripts/ci/smoke-windows-volume-root.py target/debug/pira.exe --disposable-ci
        if ($LASTEXITCODE -ne 0) { throw 'Native Windows volume-root metadata smoke failed.' }
    }
} finally { Pop-Location }
