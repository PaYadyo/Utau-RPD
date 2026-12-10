param(
    [string]$ProcessName = "pake-utau",
    [int]$IntervalMs = 1500
)

$ErrorActionPreference = "SilentlyContinue"
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$OutputEncoding = New-Object System.Text.UTF8Encoding($false)

Add-Type -AssemblyName System.Runtime.WindowsRuntime

Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;

public static class UtauWin32 {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")]
    public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    public static string GetTitleByPid(int targetPid) {
        string found = "";
        EnumWindows((hWnd, lParam) => {
            uint pid;
            GetWindowThreadProcessId(hWnd, out pid);
            if ((int)pid == targetPid) {
                var sb = new StringBuilder(512);
                GetWindowText(hWnd, sb, 512);
                string title = sb.ToString().Trim();
                if (!string.IsNullOrEmpty(title)) {
                    if (IsWindowVisible(hWnd) || string.IsNullOrEmpty(found)) {
                        found = title;
                    }
                    if (IsWindowVisible(hWnd)) return false;
                }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
"@ -ErrorAction SilentlyContinue

$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and
    $_.GetParameters().Count -eq 1 -and
    $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
})[0]

function Await-WinRt {
    param($WinRtTask, [Type]$ResultType)
    $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(3000) | Out-Null
    if (-not $netTask.IsCompleted) { return $null }
    return $netTask.Result
}

[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime] | Out-Null

$sessionManager = $null
function Get-SessionManager {
    if ($null -eq $script:sessionManager) {
        try {
            $script:sessionManager = Await-WinRt ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]::RequestAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager])
        } catch {
            $script:sessionManager = $null
        }
    }
    return $script:sessionManager
}

function Read-SessionMedia {
    param($session)
    try {
        $pb = $session.GetPlaybackInfo()
        $tl = $session.GetTimelineProperties()
        $props = Await-WinRt ($session.TryGetMediaPropertiesAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties])
        if ($null -eq $props) { return $null }

        $title = if ($props.Title) { $props.Title.Trim() } else { "" }
        $artist = if ($props.Artist) { $props.Artist.Trim() } else { "" }
        $album = if ($props.AlbumTitle) { $props.AlbumTitle.Trim() } else { "" }

        $lastUpdatedMs = 0
        try {
            $lastUpdatedMs = $tl.LastUpdatedTime.ToUnixTimeMilliseconds()
        } catch {
            $lastUpdatedMs = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        }

        return [ordered]@{
            app           = [string]$session.SourceAppUserModelId
            status        = [string]$pb.PlaybackStatus
            title         = $title
            artist        = $artist
            album         = $album
            positionSec   = [Math]::Round($tl.Position.TotalSeconds, 3)
            durationSec   = [Math]::Round($tl.EndTime.TotalSeconds, 3)
            startSec      = [Math]::Round($tl.StartTime.TotalSeconds, 3)
            lastUpdatedMs = $lastUpdatedMs
        }
    } catch {
        return $null
    }
}

while ($true) {
    $procs = @(Get-Process -Name $ProcessName -ErrorAction SilentlyContinue)
    $running = ($procs.Count -gt 0)
    $procPid = $null
    $procStartMs = $null
    $windowTitle = ""
    $media = $null

    if ($running) {
        $mainProc = $procs | Sort-Object StartTime | Select-Object -First 1
        $procPid = [int]$mainProc.Id
        try {
            $procStartMs = ([DateTimeOffset]$mainProc.StartTime).ToUnixTimeMilliseconds()
        } catch {
            $procStartMs = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        }

        try {
            $windowTitle = [string]$mainProc.MainWindowTitle
            if ([string]::IsNullOrWhiteSpace($windowTitle)) {
                $windowTitle = [UtauWin32]::GetTitleByPid($procPid)
            }
        } catch {
            $windowTitle = ""
        }

        $sm = Get-SessionManager
        if ($null -ne $sm) {
            try {
                $allSessions = $sm.GetSessions()
                $currentSession = $sm.GetCurrentSession()
                $currentApp = if ($null -ne $currentSession) { [string]$currentSession.SourceAppUserModelId } else { "" }

                $candidates = @()
                foreach ($s in $allSessions) {
                    $appId = [string]$s.SourceAppUserModelId
                    if ($appId -match "msedgewebview2|pake-utau|utau") {
                        $info = Read-SessionMedia $s
                        if ($null -ne $info -and -not [string]::IsNullOrWhiteSpace($info.title)) {
                            $score = 0
                            if ($info.status -eq "Playing") { $score += 100 }
                            elseif ($info.status -eq "Paused") { $score += 50 }
                            if ($appId -match "utau") { $score += 30 }
                            if ($appId -eq $currentApp) { $score += 10 }
                            $candidates += [PSCustomObject]@{ Score = $score; Info = $info }
                        }
                    }
                }

                if ($candidates.Count -gt 0) {
                    $media = ($candidates | Sort-Object Score -Descending | Select-Object -First 1).Info
                }
            } catch {
                $script:sessionManager = $null
            }
        }
    }

    $payload = [ordered]@{
        running        = $running
        pid            = $procPid
        processStartMs = $procStartMs
        windowTitle    = $windowTitle
        media          = $media
        timestampMs    = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    }

    $json = $payload | ConvertTo-Json -Compress -Depth 5
    [Console]::Out.WriteLine($json)
    [Console]::Out.Flush()

    Start-Sleep -Milliseconds $IntervalMs
}
