param(
    [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedHash,
    [ValidateRange(3,60)][int]$Seconds = 10
)
# Run inside an isolated Windows QA guest. Thread switches are a scheduling
# proxy, not a count of timer expirations or physical CPU wake-ups.
$ErrorActionPreference = 'Stop'
$apps = @(Get-Process -Name DownloadManager.Desktop.WinUI)
if ($apps.Count -ne 1 -or (Get-FileHash $apps[0].Path).Hash -ne $ExpectedHash) {
    throw 'Expected one matching preview'
}
$ui = $apps[0]
$window = $ui.MainWindowHandle
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class IdleWindow {
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, IntPtr unused);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h,int cmd);
}
'@
if (!$window -or ![IdleWindow]::IsWindowVisible($window) -or [IdleWindow]::IsIconic($window)) {
    throw 'Start with the preview visible'
}
$threadId = [IdleWindow]::GetWindowThreadProcessId($window,[IntPtr]::Zero)
function Snapshot([bool]$minimized) {
    $rows = @(Get-CimInstance Win32_PerfRawData_PerfProc_Thread -Filter "IDProcess=$($ui.Id)")
    $ui.Refresh()
    if ($ui.HasExited -or ![IdleWindow]::IsWindowVisible($window) -or
        [IdleWindow]::IsIconic($window) -ne $minimized) { throw 'Unexpected window state' }
    $all = @{}
    foreach ($r in $rows) {
        if ($null -eq $r.ContextSwitchesPersec) { throw "Missing thread counter" }
        $all[[string]$r.IDThread] = [long]$r.ContextSwitchesPersec
    }
    $rows = @($rows | Where-Object IDThread -eq $threadId)
    if ($rows.Count -ne 1 -or $null -eq $rows[0].ContextSwitchesPersec -or
        [IdleWindow]::GetWindowThreadProcessId($window,[IntPtr]::Zero) -ne $threadId) { throw 'Missing UI thread' }
    return @{ Threads=$all; Switches=[long]$rows[0].ContextSwitchesPersec; Cpu=$ui.TotalProcessorTime.TotalMilliseconds; Time=$rows[0].Timestamp_Sys100NS }
}
try {
    foreach ($minimized in $false,$true) {
        if ($minimized) { $null = [IdleWindow]::ShowWindowAsync($window,6) }
        Start-Sleep -Seconds 4
        $prev = Snapshot $minimized
        foreach ($i in 1..3) {
            Start-Sleep -Seconds $Seconds
            $next = Snapshot $minimized
            $elapsed = ($next.Time - $prev.Time) / 1e7
            $delta = $next.Switches - $prev.Switches
            if ($elapsed -le 0 -or $delta -lt 0) { throw 'Counter reset' }
            # Only threads present at both endpoints can contribute a delta.
            $total = 0L
            $stable = 0
            foreach ($key in $prev.Threads.Keys) {
                if (!$next.Threads.ContainsKey($key)) { continue }
                $change = $next.Threads[$key] - $prev.Threads[$key]
                if ($change -lt 0) { throw 'Thread counter reset' }
                $total += $change
                $stable++
            }
            'min={0} trial={1} uiTid={2} sec={3:F2} switches={4} perSec={5:F3} processCpuMs={6:F2} stable={7} new={8} gone={9} stableSwitches={10}' -f
                $minimized,$i,$threadId,$elapsed,$delta,($delta/$elapsed),($next.Cpu-$prev.Cpu),`
                $stable,($next.Threads.Count-$stable),($prev.Threads.Count-$stable),$total
            $prev = $next
        }
    }
} finally {
    if (!$ui.HasExited) { $null = [IdleWindow]::ShowWindowAsync($window,9) }
}
