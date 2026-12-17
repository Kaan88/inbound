param(
    [string] $App = 'artifacts/package/Inbound-0.10.0-windows-x64/app',
    [string] $Probe = 'tools/TorrentWorkerProbe/bin/Release/net10.0',
    [string] $WorkerBinary,
    [switch] $CheckRepair
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$appSource = (Resolve-Path $App).Path
$probeSource = (Resolve-Path $Probe).Path
$rust = (Resolve-Path 'src/DownloadManager.Desktop.Rust').Path
$instance = 'sol-swarm-' + [guid]::NewGuid().ToString('N')
$run = Join-Path $root "artifacts/$instance"
$null = New-Item -ItemType Directory -Path $run
Write-Host "Evidence: $run"

# Use Cargo's default build locations. A tiny manifest gives the probe a real
# main thread (the window toolkit cannot run on a libtest worker thread).
$tomlRust = $rust.Replace('\', '/')
$build = Join-Path $root 'artifacts/sol-swarm-build'
$null = New-Item -ItemType Directory -Force -Path $build
$toolkit = Get-Content "$rust/Cargo.toml" |
    Where-Object { $_ -match '^mdshared-(ui|text) = ' }
@"
[package]
name = "live-swarm"
version = "0.0.0"
edition = "2024"

[[bin]]
name = "live-swarm"
path = "$tomlRust/tests/live_swarm.rs"

[dependencies]
inbound-desktop = { path = "$tomlRust" }
$($toolkit -join "`n")
serde_json = "1"
sha2 = "0.10"
png = "0.18"

[profile.dev]
debug = 0
"@ | Set-Content "$build/Cargo.toml"
Copy-Item "$rust/Cargo.lock" "$build/Cargo.lock"
$messages = cargo build --offline --manifest-path "$build/Cargo.toml" --message-format=json
$messages | Set-Content "$run/build.jsonl"
if ($LASTEXITCODE) { throw "Could not build the Rust UI probe. See $run/build.jsonl." }
$built = $messages | ForEach-Object { $_ | ConvertFrom-Json -AsHashtable } |
    Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'live-swarm' }
Copy-Item $built.executable "$run/live-swarm.exe"

# No install markers, updater, native messaging host, desktop or server binary.
$hostApp = New-Item -ItemType Directory -Path "$run/app"
Get-ChildItem $appSource -File | Where-Object {
    $_.Extension -eq '.dll' -or $_.Name -in @(
        'DownloadManager.Host.exe', 'DownloadManager.Host.deps.json',
        'DownloadManager.Host.runtimeconfig.json', 'inbound-torrent.exe', 'app.ico'
    )
} | Copy-Item -Destination $hostApp.FullName
Copy-Item $probeSource "$run/probe" -Recurse
$worker = "$run/app/inbound-torrent.exe"
if ($WorkerBinary) { Copy-Item (Resolve-Path $WorkerBinary).Path $worker -Force }
$null = Get-Item "$run/app/DownloadManager.Host.exe", $worker, "$run/probe/TorrentWorkerProbe.dll"
Get-FileHash "$run/app/DownloadManager.Host.dll", $worker, "$run/probe/TorrentWorkerProbe.dll", "$run/live-swarm.exe" |
    Format-Table -AutoSize | Out-String -Width 512 | Set-Content "$run/binaries.txt"

$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$listener.Start()
$port = $listener.LocalEndpoint.Port
$listener.Stop()
$download = (New-Item -ItemType Directory -Path "$run/download").FullName
$data = (New-Item -ItemType Directory -Path "$run/data").FullName
$null = New-Item -ItemType Directory -Path "$run/seed"
@{
    defaultDownloadDirectory = $download
    useTorrentCategoryFolders = $false
    torrentsEnabled = $true
    torrentSeedAfterDownload = $false
    autoCheckUpdates = $false
    launchAtStartup = $false
    clipboardMonitoring = $false
    notifyOnCompletion = $false
    showCompletionDialog = $false
    playCompletionSound = $false
    preventSleepWhileDownloading = $false
} | ConvertTo-Json | Set-Content "$data/settings.json"
$overrides = @{
    DOWNLOADMANAGER_INSTANCE = $instance
    DOWNLOADMANAGER_DATA = $data
    INBOUND_TORRENT_TEST_LISTEN = "$port"
    INBOUND_TORRENT_LOOPBACK_ONLY = '1'
    INBOUND_TORRENT_WORKER = $worker
    SOL_SWARM_RUN = $run
    SOL_SWARM_RECHECK = $(if ($CheckRepair) { '1' } else { $null })
}
$previous = @{}
$children = @()
try {
    foreach ($key in $overrides.Keys) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $overrides[$key])
    }
    "instance=$instance`nloopbackHostPort=$port" | Set-Content "$run/isolation.txt"
    $children += Start-Process "$run/app/DownloadManager.Host.exe" -ArgumentList '--background' -WorkingDirectory "$run/app" -PassThru
    $seeder = Start-Process dotnet -ArgumentList "`"$run/probe/TorrentWorkerProbe.dll`" seed `"$worker`" `"$run/seed`" $port 6" `
        -WorkingDirectory $run -WindowStyle Hidden -RedirectStandardOutput "$run/seed.log" -RedirectStandardError "$run/seed-error.log" -PassThru
    $children += $seeder
    # Give the magnet a direct loopback peer, as the integration fixture does.
    # This avoids relying on the seeder's reconnect backoff after metadata.
    $seedPort = $null
    $seedDeadline = (Get-Date).AddSeconds(30)
    while (!$seedPort -and (Get-Date) -lt $seedDeadline -and !$seeder.HasExited) {
        $seedWorker = Get-CimInstance Win32_Process -Filter "ParentProcessId = $($seeder.Id) AND Name = 'inbound-torrent.exe'" |
            Where-Object { $_.ExecutablePath -eq $worker.Replace('/', '\') } | Select-Object -First 1
        if ($seedWorker) {
            $listener = Get-NetTCPConnection -State Listen -LocalAddress 127.0.0.1 -OwningProcess $seedWorker.ProcessId -ErrorAction SilentlyContinue |
                Select-Object -First 1
            if ($listener) { $seedPort = $listener.LocalPort }
        }
        if (!$seedPort) { Start-Sleep -Milliseconds 300 }
    }
    if (!$seedPort) { throw "The fixture's seed worker did not listen on loopback: $run" }
    "$seedPort" | Set-Content "$run/seed-port.txt"
    "loopbackSeederPort=$seedPort" | Add-Content "$run/isolation.txt"
    $ui = Start-Process "$run/live-swarm.exe" -WorkingDirectory $run -NoNewWindow `
        -RedirectStandardOutput "$run/ui.log" -RedirectStandardError "$run/ui-error.log" -PassThru
    $children += $ui
    if (!$ui.WaitForExit(330000)) { throw "Rust probe exceeded its 330 second deadline: $run" }
    Get-Content "$run/ui.log" | Where-Object { $_ -match '^(verified |UI (?!reply)|PASS:|completion accounting|observed |seeding pieces|peers at recheck)' }
    if ($ui.ExitCode -ne 0) {
        Get-Content "$run/ui-error.log"
        throw "Rust probe exited $($ui.ExitCode): $run"
    }
}
finally {
    foreach ($child in $children) {
        if (!$child.HasExited) {
            try { $child.Kill($true); $child.WaitForExit() }
            catch { Write-Warning $_ }
        }
    }
    # The worker is copied to a unique path, including for the probe's seed.
    # Catch it even if its parent exited before Kill(entireProcessTree).
    $remaining = Get-CimInstance Win32_Process -Filter "Name = 'inbound-torrent.exe'" |
        Where-Object { $_.ExecutablePath -eq $worker.Replace('/', '\') }
    foreach ($process in $remaining) {
        Stop-Process -Id $process.ProcessId -ErrorAction SilentlyContinue
    }
    foreach ($key in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($key, $previous[$key])
    }
    "Owned process cleanup ran." | Add-Content "$run/isolation.txt"
}
