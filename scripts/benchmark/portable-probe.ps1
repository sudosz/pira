# The comparator is supplied only through the dedicated benchmark project.
# Nothing from this job is published except an encrypted synthetic report.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$base = $null
$rng = $null
function Required-Value([string]$name) {
    $value = $settings.PSObject.Properties[$name].Value
    if ([string]::IsNullOrWhiteSpace($value)) { throw "Probe configuration missing: $name" }
    return $value
}
function Require-Path([string]$base, [string]$relative) {
    if ($relative -notmatch '^[A-Za-z0-9._-]+(?:/[A-Za-z0-9._-]+)*$' -or ($relative -split '/') -contains '..') {
        throw 'Probe path is outside the permitted shape.'
    }
    return [IO.Path]::Combine($base, $relative.Replace('/', '\'))
}
function Protect-Report($report, [string]$path, [string]$modulus) {
    $csp = [System.Security.Cryptography.RSACryptoServiceProvider]::new(3072)
    try {
        $csp.PersistKeyInCsp = $false
        $parameters = New-Object System.Security.Cryptography.RSAParameters
        $parameters.Modulus = [Convert]::FromBase64String($modulus)
        $parameters.Exponent = [byte[]](1, 0, 1)
        if ($parameters.Modulus.Length -ne 384) { throw 'Report public key has the wrong length.' }
        $csp.ImportParameters($parameters)
        $inputBytes = [Text.Encoding]::UTF8.GetBytes(($report | ConvertTo-Json -Compress))
        $encoded = @()
        for ($i = 0; $i -lt $inputBytes.Length; $i += 300) {
            $count = [Math]::Min(300, $inputBytes.Length - $i)
            $chunk = New-Object byte[] $count
            [Array]::Copy($inputBytes, $i, $chunk, 0, $count)
            $encoded += [Convert]::ToBase64String($csp.Encrypt($chunk, $true))
        }
        [IO.File]::WriteAllLines($path, [string[]]$encoded, [Text.Encoding]::ASCII)
    } finally { $csp.Dispose() }
}
function Read-PortableWindows($process) {
    $items = @()
    try {
        Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
        $root = [System.Windows.Automation.AutomationElement]::RootElement
        $match = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ProcessIdProperty, [int]$process.Id)
        $windows = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $match)
        foreach ($window in ($windows | Select-Object -First 4)) {
            $items += @{ Type='Window'; Name=([string]$window.Current.Name | Select-Object -First 1) }
            $nodes = $window.FindAll(
                [System.Windows.Automation.TreeScope]::Descendants,
                [System.Windows.Automation.Condition]::TrueCondition)
            foreach ($node in ($nodes | Select-Object -First 24)) {
                $name = [string]$node.Current.Name
                if ($name) {
                    $items += @{
                        Type = $node.Current.ControlType.ProgrammaticName
                        Name = $name.Substring(0,[Math]::Min(110,$name.Length))
                    }
                }
            }
        }
        return $items
    } catch { return @() }
}
function Start-PortableFixture($path, $workdir, $lab, $source, $destination) {
    if ($source.Contains('"') -or $destination.Contains('"')) { throw 'Unexpected fixture quote.' }
    $profile = Join-Path $lab 'child-profile'
    $temp = Join-Path $profile 'temp'
    $local = Join-Path $profile 'local'
    $roaming = Join-Path $profile 'roaming'
    [void](New-Item -ItemType Directory -Path $profile,$temp,$local,$roaming)
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $path
    $info.WorkingDirectory = $workdir
    $info.Arguments = ('Copy "{0}" "{1}" /SkipAll /Close' -f $source,$destination)
    $info.UseShellExecute = $false
    $info.EnvironmentVariables.Clear()
    $info.EnvironmentVariables['SystemRoot'] = $env:SystemRoot
    $info.EnvironmentVariables['WINDIR'] = $env:SystemRoot
    $info.EnvironmentVariables['SystemDrive'] = $env:SystemDrive
    $info.EnvironmentVariables['Path'] = (Join-Path $env:SystemRoot 'System32')
    $info.EnvironmentVariables['TEMP'] = $temp
    $info.EnvironmentVariables['TMP'] = $temp
    $info.EnvironmentVariables['USERPROFILE'] = $profile
    $info.EnvironmentVariables['LOCALAPPDATA'] = $local
    $info.EnvironmentVariables['APPDATA'] = $roaming
    return [Diagnostics.Process]::Start($info)
}
$stage = 'validate-settings'
$diag = @{
    SessionInteractive=[Environment]::UserInteractive
    RunnerSessionId=[Diagnostics.Process]::GetCurrentProcess().SessionId
}
try {
    $payload = [Environment]::GetEnvironmentVariable('BENCH_PROBE_CONFIG', 'Process')
    if ([string]::IsNullOrWhiteSpace($payload) -or $payload.Length -gt 3000) { throw 'Missing probe config.' }
    $settings = ConvertFrom-Json $payload
    $uri = [Uri](Required-Value 'BENCH_PACKAGE_URI')
    if ($uri.Scheme -ne 'https' -or !$uri.IsDefaultPort -or $uri.UserInfo) { throw 'Expected HTTPS.' }
    $digest = Required-Value 'BENCH_PACKAGE_SHA256'
    if ($digest -notmatch '^[0-9a-fA-F]{64}$') { throw 'Invalid package digest.' }
    $expectedSubject = Required-Value 'BENCH_PUBLISHER_NAME'
    $entry = Required-Value 'BENCH_EXECUTABLE'
    $marker = Required-Value 'BENCH_PORTABLE_MARKER'
    $modulus = Required-Value 'BENCH_REPORT_MODULUS'
    if (Test-Path -LiteralPath 'benchmark-report.encrypted') { throw 'Existing report.' }

    $base = Join-Path ([IO.Path]::GetTempPath()) ('pira-transfer-probe-' + [Guid]::NewGuid().ToString('N'))
    [void](New-Item -ItemType Directory -Path $base)
    $archive = Join-Path $base 'portable.zip'
    $stage = 'download-and-verify'
    [void](Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $archive -MaximumRedirection 0 -TimeoutSec 60)
    if ((Get-Item -LiteralPath $archive).Length -gt 40MB -or
        (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ine $digest) {
        throw 'Package did not match the reviewed bytes.'
    }
    $stage = 'portable-signature'
    Expand-Archive -LiteralPath $archive -DestinationPath $base
    $exe = Require-Path $base $entry
    $portable = Require-Path $base $marker
    if (!(Test-Path -LiteralPath $portable -PathType Leaf)) { throw 'No portable marker.' }
    $signature = Get-AuthenticodeSignature -LiteralPath $exe
    $signer = $signature.SignerCertificate.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false)
    if ($signature.Status -ne 'Valid' -or $signer -ine $expectedSubject) {
        throw 'Executable publisher was not verified.'
    }
    # Keep comparison output private. No MSI, browser download, integration or registration.
    $stage = 'synthetic-fixture'
    $from = Join-Path $base 'source'; $to = Join-Path $base 'target'
    [void](New-Item -ItemType Directory -Path $from,$to)
    $source = Join-Path $from 'probe.bin'
    $bytes = New-Object byte[] 65536
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    $rng.GetBytes($bytes)
    [IO.File]::WriteAllBytes($source, $bytes)
    $fileHash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
    $stage = 'wait-for-portable-copy'
    # First isolate the single-path CLI from the list parser. Never time a
    # run whose completion is still tied to an open process or dialog.
    $p = Start-PortableFixture $exe (Split-Path -Parent $exe) $base $source $to
    try { $diag.ChildSessionId = $p.SessionId } catch { $diag.ChildSessionId = -1 }
    if (!$p.WaitForExit(35000)) {
        $p.Refresh()
        $diag.ChildAnOpenWindow = ($p.MainWindowHandle -ne [IntPtr]::Zero)
        $candidate = Join-Path $to 'probe.bin'
        $diag.DestinationExists = Test-Path -LiteralPath $candidate -PathType Leaf
        $diag.DestinationHashMatched = ($diag.DestinationExists -and
            (Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash -eq $fileHash)
        $diag.Windows = @(Read-PortableWindows $p)
        Stop-Process -Id $p.Id -ErrorAction SilentlyContinue
        throw 'Portable process did not close.'
    }
    $stage = 'assert-destination-bytes'
    $copied = Join-Path $to 'probe.bin'
    if (@(Get-ChildItem -LiteralPath $to -Force).Count -ne 1 -or
        !(Test-Path -LiteralPath $copied -PathType Leaf) -or
        (Get-FileHash -LiteralPath $copied -Algorithm SHA256).Hash -ne $fileHash -or
        (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -ne $fileHash) {
        throw 'A completed independent byte check was not available.'
    }
    $stage = 'protect-result'
    $report = @{
        Result='portable-smoke-pass'
        ComparatorVersion=[Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion
        ComparatorSHA256=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
        PackageSHA256=$digest
        ComparatorExitCode=$p.ExitCode
        NativeVerificationObserved=$false
    }
    Protect-Report $report (Join-Path $PWD 'benchmark-report.encrypted') $modulus
    Write-Output 'Synthetic portable smoke passed; encrypted evidence stored.'
} catch {
    # Never echo package paths, metadata or competitor results into CI logs.
    $diag.Stage = $stage
    $diag.ErrorKind = $_.Exception.GetType().Name
    try {
        if ($modulus) { Protect-Report $diag (Join-Path $PWD 'benchmark-report.encrypted') $modulus }
    } catch { Write-Output 'Encrypted diagnostics were not produced.' }
    Write-Output "Portable smoke did not pass at stage: $stage"
    exit 1
} finally {
    if ($rng) { $rng.Dispose() }
    # The disposable runner reclaims its scratch. No recursive cleanup jobs.
}
