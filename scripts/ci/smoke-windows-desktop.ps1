# Real UIA smoke of the exact disposable Windows portable desktop artifact.
# No user session, user files, registry writes, installers or copy execution.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $Fixture
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($env:OS -cne 'Windows_NT' -or !(
    ($env:CIRCLECI -ceq 'true' -and $env:CIRCLE_JOB -ceq 'verify-unsigned-windows-portable') -or
    ($env:GITHUB_ACTIONS -ceq 'true' -and $env:RUNNER_ENVIRONMENT -ceq 'github-hosted'))) {
    throw 'This probe runs only on a disposable hosted Windows package worker.'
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
    $end = [DateTime]::UtcNow.AddSeconds(12)
    do {
        if ($process.HasExited) { throw 'Pira exited during native Windows UI probe.' }
        # Reacquire the exact process window after AccessKit provider updates.
        # Never search the desktop or a different process for a matching name.
        $process.Refresh()
        $currentHandle = $process.MainWindowHandle
        if ($currentHandle -ne [IntPtr]::Zero) {
            try {
                $current = [System.Windows.Automation.AutomationElement]::FromHandle($currentHandle)
                if ($current.Current.ProcessId -ne $process.Id) { throw 'Unexpected UIA process.' }
                $found = Find-Button $current $Name
                if ($found) { return $found }
            } catch [System.Windows.Automation.ElementNotAvailableException] {
                # The native provider is rebuilding; retry the same process.
            }
        }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $end)
    try {
        $windowRect = $current.Current.BoundingRectangle
        Write-Output "UIA diagnostic window size: $($windowRect.Width)x$($windowRect.Height)"
        $nodes = $current.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition)
        # Print known workspace controls only, never installed program names.
        $known = @('Workspace sections','Overview','Files','Cleanup','Duplicates','Compare','Health','Space history','Catalog','Backups','Remote','Organizer','Tools','Open command palette (Ctrl+K)','List installed programs','Refresh app list','Sort by MODIFIED: not sorted')
        foreach ($node in $nodes) {
            if ($known -ccontains $node.Current.Name) {
                Write-Output "UIA diagnostic control: $($node.Current.Name) | $($node.Current.ControlType.ProgrammaticName) | offscreen=$($node.Current.IsOffscreen)"
            }
        }
    } catch {
        Write-Output 'UIA diagnostic tree was unavailable.'
    }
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
    $process.Refresh()
    $handle = $process.MainWindowHandle
    if ($handle -eq [IntPtr]::Zero) { return -1 }
    try {
        $current = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
        if ($current.Current.ProcessId -ne $process.Id) { throw 'Unexpected Apps UIA process.' }
        $nodes = $current.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition)
        if ($nodes.Count -gt 2048) { throw 'Unexpectedly large Windows UI tree.' }
        foreach ($node in $nodes) {
            if ($node.Current.Name -match '^([0-9]+) observed program records \u00B7 ([0-9]+) skipped$') {
                return [int]$Matches[1]
            }
        }
    } catch [System.Windows.Automation.ElementNotAvailableException] {
        # Rebuilt AccessKit tree; caller retries the exact process.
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
    # The Tools probe is about app inventory; on a small hosted desktop the
    # scrollable sidebar may initially clip Tools. Use the native window's
    # standard maximize facility if needed (never touch another window).
    if (!(Find-Button $window 'Tools')) {
        $windowPattern = $null
        if ($window.TryGetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern, [ref]$windowPattern) -and
            $windowPattern.Current.CanMaximize) {
            $windowPattern.SetWindowVisualState([System.Windows.Automation.WindowVisualState]::Maximized)
            Write-Output 'Workspace resized through native UIA WindowPattern to reach the sidebar.'
        }
    }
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
    if ($count -le 0) {
        try {
            $process.Refresh()
            $current = [System.Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
            if ($current.Current.ProcessId -ne $process.Id) { throw 'Unexpected Apps diagnostic process.' }
            $nodes = $current.FindAll([System.Windows.Automation.TreeScope]::Descendants,
                [System.Windows.Automation.Condition]::TrueCondition)
            if ($nodes.Count -le 2048) {
                $known = @('List installed programs','Refresh app list','Stop reading apps',
                    'Reading program metadata','Could not finish reading program metadata. Try again.',
                    'No named program records were observed. Check the source status below.')
                foreach ($node in $nodes) {
                    $name = $node.Current.Name
                    if ($known -ccontains $name -or $name -match '^Reading program metadata.?$') {
                        Write-Output "Apps UIA diagnostic: $name | $($node.Current.ControlType.ProgrammaticName) | offscreen=$($node.Current.IsOffscreen)"
                    }
                }
            }
        } catch { Write-Output 'Apps UIA diagnostic unavailable.' }
        throw "Positive installed program count was not exposed by native UI (observed count: $count)."
    }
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

# A separate positional-root workspace over two synthetic files. This checks
# native Windows UIA sort controls without any personal path or content.
$source = Join-Path $profile 'sort-fixture'
if (Test-Path -LiteralPath $source) { throw 'Sort fixture already exists.' }
[IO.Directory]::CreateDirectory($source) | Out-Null
$large = Join-Path $source 'larger.txt'
$small = Join-Path $source 'smaller.txt'
[IO.File]::WriteAllBytes($large, [byte[]](1..16))
[IO.File]::WriteAllBytes($small, [byte[]]@(42))
$older = [DateTime]::SpecifyKind([DateTime]'2020-01-02T03:04:00', [DateTimeKind]::Utc)
$newer = [DateTime]::SpecifyKind([DateTime]'2023-11-14T22:13:00', [DateTimeKind]::Utc)
[IO.File]::SetLastWriteTimeUtc($large, $older)
[IO.File]::SetLastWriteTimeUtc($small, $newer)
# The desktop CLR's intentionally restricted module environment may omit
# Get-FileHash. Compare every byte of these two tiny private fixtures via .NET.
$largeBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($large))
$smallBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($small))
$start.Arguments = '"' + $source + '"'
$process = [Diagnostics.Process]::Start($start)
$stdout = $process.StandardOutput.ReadToEndAsync()
$stderr = $process.StandardError.ReadToEndAsync()
function Find-SortOrder([System.Windows.Automation.AutomationElement] $Window) {
    $nodes = $Window.FindAll([System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.Condition]::TrueCondition)
    if ($nodes.Count -gt 2048) { throw 'Unexpectedly large sort UI tree.' }
    foreach ($node in $nodes) {
        if ($node.Current.ControlType -ne [System.Windows.Automation.ControlType]::Button) { continue }
        $name = $node.Current.Name -replace '[\u2066\u2069]', ''
        if ($name -ceq 'Select larger.txt' -or $name -ceq 'Select smaller.txt') {
            $name.Substring(7)
        }
    }
}
function Wait-SortOrder([System.Windows.Automation.AutomationElement] $Window, [string] $Expected) {
    $end = [DateTime]::UtcNow.AddSeconds(10)
    do {
        if ($process.HasExited) { throw 'Pira exited during Windows sort UI.' }
        if ((@(Find-SortOrder $Window) -join '|') -ceq $Expected) { return }
        Start-Sleep -Milliseconds 150
    } while ([DateTime]::UtcNow -lt $end)
    throw 'Actual synthetic file row order did not match the selected sort.'
}
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(12)
    do {
        if ($process.HasExited) { throw 'Sort workspace exited before mapping.' }
        $process.Refresh()
        $handle = $process.MainWindowHandle
        if ($handle -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 150
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($handle -eq [IntPtr]::Zero) { throw 'Sort workspace did not map.' }
    $window = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
    if ($window.Current.ProcessId -ne $process.Id) { throw 'Unexpected sort workspace process.' }
    Invoke-Button $window 'Files'
    $null = Wait-Button $window 'Sort by LOGICAL SIZE: descending'
    Wait-SortOrder $window 'larger.txt|smaller.txt'
    Invoke-Button $window 'Sort by LOGICAL SIZE: descending'
    $null = Wait-Button $window 'Sort by LOGICAL SIZE: ascending'
    Wait-SortOrder $window 'smaller.txt|larger.txt'
    Write-Output 'Windows desktop file sorting UI: PASS (actual two-file size order via named UIA Invoke).'
    $null = Wait-Button $window 'Sort by MODIFIED: not sorted'
    Invoke-Button $window 'Sort by MODIFIED: not sorted'
    $null = Wait-Button $window 'Sort by MODIFIED: descending'
    Wait-SortOrder $window 'smaller.txt|larger.txt'
    Invoke-Button $window 'Sort by MODIFIED: descending'
    $null = Wait-Button $window 'Sort by MODIFIED: ascending'
    Wait-SortOrder $window 'larger.txt|smaller.txt'
    Write-Output 'Windows desktop modified sorting: PASS (actual indexed timestamp order via UIA).'
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($large)) -cne $largeBytes -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($small)) -cne $smallBytes -or
        [IO.File]::GetLastWriteTimeUtc($large) -ne $older -or
        [IO.File]::GetLastWriteTimeUtc($small) -ne $newer) {
        throw 'Sorting changed synthetic file content or modification time.'
    }
} finally {
    if (!$process.HasExited) {
        if (!$process.CloseMainWindow() -or !$process.WaitForExit(3000)) {
            $process.Kill()
            $process.WaitForExit(3000) | Out-Null
        }
    }
    $process.Dispose()
}
