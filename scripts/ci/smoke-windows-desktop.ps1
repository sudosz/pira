# Real UIA smoke of the exact disposable Windows portable desktop artifact.
# No user session, user files, registry writes, installers or copy execution.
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

# Start a separate full workspace in the same private disposable profile, not
# the dedicated Transfer window. Check only the bounded registry provider.
$settings = Join-Path $profile 'roaming/pira'
[IO.Directory]::CreateDirectory($settings) | Out-Null
[IO.File]::WriteAllText((Join-Path $settings 'skip-intro'), '')
$start.Arguments = ''
$process = [Diagnostics.Process]::Start($start)
$stdout = $process.StandardOutput.ReadToEndAsync()
$stderr = $process.StandardError.ReadToEndAsync()
function Invoke-Button([System.Windows.Automation.AutomationElement] $Window, [string] $Name) {
    $button = Wait-Button $Window $Name
    $pattern = $null
    if (!$button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
        throw "Named native Windows button did not expose Invoke: $Name"
    }
    $pattern.Invoke()
}
function Find-AppsCount([System.Windows.Automation.AutomationElement] $Window) {
    # The program view virtualizes rows. Inspect accessibility names only
    # inside the exact process window and do not emit individual program data.
    $nodes = $Window.FindAll([System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.Condition]::TrueCondition)
    if ($nodes.Count -gt 2048) { throw 'Unexpectedly large Windows UI tree.' }
    foreach ($node in $nodes) {
        if ($node.Current.Name -match '^([0-9]+) observed program records \u00B7 ([0-9]+) skipped$') {
            return [int]$Matches[1]
        }
    }
    return -1
}
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(12)
    do {
        if ($process.HasExited) { throw 'Full Windows workspace exited before mapping.' }
        $process.Refresh()
        $handle = $process.MainWindowHandle
        if ($handle -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($handle -eq [IntPtr]::Zero) { throw 'Full Windows workspace did not map.' }
    $window = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
    if ($window.Current.ProcessId -ne $process.Id) { throw 'Unexpected workspace process.' }
    Invoke-Button $window 'Tools'
    $null = Wait-Button $window 'List installed programs'
    if ((Find-AppsCount $window) -ne -1 -or (Find-Button $window 'Refresh app list')) {
        throw 'Program inventory was populated without explicit request.'
    }
    Invoke-Button $window 'List installed programs'
    $deadline = [DateTime]::UtcNow.AddSeconds(12)
    do {
        if ($process.HasExited) { throw 'Workspace exited while reading program metadata.' }
        $count = Find-AppsCount $window
        if ($count -ge 0) { break }
        Start-Sleep -Milliseconds 150
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($count -le 0) { throw 'Positive installed program count was not exposed by native UI.' }
    $null = Wait-Button $window 'Refresh app list'
    Invoke-Button $window 'Overview'
    Invoke-Button $window 'Tools'
    $null = Wait-Button $window 'List installed programs'
    if ((Find-AppsCount $window) -ne -1 -or (Find-Button $window 'Refresh app list')) {
        throw 'Program metadata persisted after leaving Tools.'
    }
    Write-Output "Windows desktop Apps UI: PASS (explicit request produced $count observed records; leave/reopen reset; no program names logged)."
} finally {
    if (!$process.HasExited) {
        if (!$process.CloseMainWindow() -or !$process.WaitForExit(3000)) {
            $process.Kill()
            $process.WaitForExit(3000) | Out-Null
        }
    }
    $process.Dispose()
}
