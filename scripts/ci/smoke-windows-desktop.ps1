# Real UIA smoke of the exact disposable Windows portable desktop artifact.
# No user session, files, registry writes, installers or copy execution.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $Fixture
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($env:CIRCLECI -cne 'true' -or $env:CIRCLE_JOB -cne 'verify-unsigned-windows-portable' -or
    $env:OS -cne 'Windows_NT') {
    throw 'This probe runs only on the disposable Windows portable CircleCI worker.'
}
$session = (Get-Process -Id $PID).SessionId
if (![Environment]::UserInteractive -or $session -eq 0) {
    Write-Output 'Windows desktop UI: NOT TESTED (noninteractive hosted Windows session).'
    exit 0
}
# UIAutomation assemblies belong to Windows PowerShell's desktop CLR.
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$exe = (Resolve-Path -LiteralPath $Executable).Path
$profile = (Resolve-Path -LiteralPath $Fixture).Path
if ((Get-Item -LiteralPath $exe).Name -cne 'pira-desktop.exe' -or
    ((Get-Item -LiteralPath $profile).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Expected exact packaged desktop and non-reparse synthetic profile.'
}
foreach ($name in @('home','roaming','local','temp')) {
    $dir = Join-Path $profile $name
    if (Test-Path -LiteralPath $dir) { throw 'Synthetic UI profile must be fresh.' }
    [IO.Directory]::CreateDirectory($dir) | Out-Null
}
$start = [Diagnostics.ProcessStartInfo]::new($exe)
$start.Arguments = '--transfer'
$start.WorkingDirectory = $profile
$start.UseShellExecute = $false
$start.RedirectStandardError = $true
$start.RedirectStandardOutput = $true
foreach ($item in @(@('HOME','home'),@('USERPROFILE','home'),@('APPDATA','roaming'),
    @('LOCALAPPDATA','local'),@('TEMP','temp'),@('TMP','temp'))) {
    $start.EnvironmentVariables[$item[0]] = Join-Path $profile $item[1]
}
$process = [Diagnostics.Process]::Start($start)
$stdout = $process.StandardOutput.ReadToEndAsync()
$stderr = $process.StandardError.ReadToEndAsync()
function Find-Button([System.Windows.Automation.AutomationElement] $Window, [string] $Name) {
    $nameCondition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $typeCondition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Button)
    $condition = [System.Windows.Automation.AndCondition]::new(
        [System.Windows.Automation.Condition[]]@($nameCondition, $typeCondition))
    $Window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}
function Wait-Button([System.Windows.Automation.AutomationElement] $Window, [string] $Name) {
    $end = [DateTime]::UtcNow.AddSeconds(8)
    do {
        if ($process.HasExited) { throw 'Pira exited during native Windows UI probe.' }
        $found = Find-Button $Window $Name
        if ($found) { return $found }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $end)
    throw "Named native Windows UI control was not found: $Name"
}
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(12)
    do {
        if ($process.HasExited) { throw "Packaged desktop exited before its window (code $($process.ExitCode))." }
        $process.Refresh()
        $handle = $process.MainWindowHandle
        if ($handle -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 150
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($handle -eq [IntPtr]::Zero) { throw 'Interactive worker: Pira did not map a native desktop window.' }
    $window = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
    if ($window.Current.ProcessId -ne $process.Id) { throw 'Window belongs to an unexpected process.' }
    $verify = Wait-Button $window 'Verify only'
    $pattern = $null
    if (!$verify.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
        throw 'Verify-only button did not expose the native Invoke accessibility pattern.'
    }
    $pattern.Invoke()
    $null = Wait-Button $window 'Choose first file'
    $null = Wait-Button $window 'Choose second file'
    Write-Output 'Windows desktop UI: PASS (packaged native Transfer window, UIA Verify-only activation, distinct file pickers; no selection or copy).'
} finally {
    if (!$process.HasExited) {
        if (!$process.CloseMainWindow() -or !$process.WaitForExit(3000)) {
            $process.Kill()
            $process.WaitForExit(3000) | Out-Null
        }
    }
    $process.Dispose()
}
