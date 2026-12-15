[CmdletBinding()]
param(
    [ValidateSet("Debug", "Release")]
    [string]$Configuration = "Release",
    [string]$Output,
    # Opt-in parity builds keep the established executable name used by
    # the Host, browser, updater, shortcuts and torrent associations.
    [switch]$RustDesktop,
    # Bundle the .NET runtime and the Windows App SDK so the app runs on a PC without them.
    [switch]$SelfContained,
    # The native torrent worker (native\torrent-worker\build-windows.cmd), shipped next to the Host. Required.
    [string]$TorrentWorker,
    # PERF.11: compile a self-contained build ahead of time (ReadyToRun). Off for releases: measured 2026-11-15, it adds
    # 52 MB, starts the Host 55 ms sooner, and makes the window slower with a long list (docs/plans/perf-baseline-windows.md).
    [switch]$ReadyToRun
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($Output)) {
    $Output = if ($RustDesktop) { Join-Path $root "artifacts\rust-preview\app" } else { Join-Path $root "artifacts\app" }
}
$artifactsRoot = [IO.Path]::GetFullPath((Join-Path $root "artifacts")).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
$artifactsPrefix = $artifactsRoot + [IO.Path]::DirectorySeparatorChar
$resolvedOutputPath = [IO.Path]::GetFullPath($Output).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
if (-not $resolvedOutputPath.StartsWith($artifactsPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw "Publish output must be a strict descendant of the repository's artifacts directory: $artifactsRoot"
}
$Output = $resolvedOutputPath

# T1: the Host runs torrents through inbound-torrent.exe beside its own program (TorrentSetup.FindWorker).
# Without it torrents would quietly be unavailable, so a publish without the worker is refused before anything is built.
if ([string]::IsNullOrWhiteSpace($TorrentWorker)) {
    $TorrentWorker = Join-Path $root "artifacts\torrent-worker\win-x64\inbound-torrent.exe"
}
# Resolve once against PowerShell's current location, so the check and the copy see the same file.
$TorrentWorker = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TorrentWorker)
if (-not (Test-Path -LiteralPath $TorrentWorker -PathType Leaf)) {
    throw "The torrent worker $TorrentWorker is missing. Build it with native\torrent-worker\build-windows.cmd, or pass -TorrentWorker <path>."
}
$extension = [IO.Path]::GetFullPath((Join-Path $root "extensions\chrome\dist"))
$extensionDestination = [IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $Output) "extension"))

function Assert-NoReparsePointInPath([string]$path) {
    $fullPath = [IO.Path]::GetFullPath($path)
    $currentPath = [IO.Path]::GetPathRoot($fullPath)
    $parts = $fullPath.Substring($currentPath.Length) -split '[\\/]'
    foreach ($part in $parts) {
        if ([string]::IsNullOrEmpty($part)) { continue }
        $currentPath = Join-Path $currentPath $part
        if (Test-Path -LiteralPath $currentPath) {
            $item = Get-Item -LiteralPath $currentPath -Force
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Publish paths must not contain reparse points: $currentPath"
            }
        }
    }
}

function Resolve-RustVcRuntime {
    # Only the release x64 redistributable is eligible for app-local deployment.
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    $candidates = @(& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
        -find 'VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT\vcruntime140.dll')
    if ($LASTEXITCODE -ne 0 -or !$candidates.Count) {
        throw "Rust desktop requires Visual Studio's x64 VC Redist vcruntime140.dll."
    }
    $dll = Get-Item -LiteralPath $candidates | Sort-Object { [version]$_.Directory.Parent.Parent.Name } -Descending | Select-Object -First 1
    Assert-NoReparsePointInPath $dll.FullName
    $signature = Get-AuthenticodeSignature -LiteralPath $dll.FullName
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(^|,\s*)O=Microsoft Corporation(,|$)') {
        throw "Expected a valid Microsoft signature on $($dll.FullName)."
    }
    return Get-FileHash -LiteralPath $dll.FullName
}

function Test-PathOverlap([string]$left, [string]$right) {
    $left = [IO.Path]::GetFullPath($left).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
    $right = [IO.Path]::GetFullPath($right).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
    return $left.Equals($right, [StringComparison]::OrdinalIgnoreCase) -or
        $left.StartsWith($right + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase) -or
        $right.StartsWith($left + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)
}

if (-not $extensionDestination.StartsWith($artifactsPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw "Extension staging destination must be under the repository's artifacts directory: $extensionDestination"
}
if (Test-PathOverlap $extensionDestination $extension) {
    throw "Extension staging destination overlaps the extension source: $extensionDestination"
}
if (Test-PathOverlap $extensionDestination $Output) {
    throw "Extension staging destination overlaps the publish output: $extensionDestination"
}

# Validate every existing ancestor, including the workspace and artifacts roots,
# before any build or recursive deletion can follow a junction/symlink elsewhere.
Assert-NoReparsePointInPath $artifactsRoot
Assert-NoReparsePointInPath $Output
Assert-NoReparsePointInPath $extensionDestination
Assert-NoReparsePointInPath $extension
if ($RustDesktop) { $vcRuntime = Resolve-RustVcRuntime }

$resolvedOutput = $Output + [IO.Path]::DirectorySeparatorChar
$outputProcesses = Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object {
    $_.ExecutablePath -and $_.ExecutablePath.StartsWith($resolvedOutput, [StringComparison]::OrdinalIgnoreCase)
}
if ($outputProcesses) {
    $names = ($outputProcesses | ForEach-Object { "$($_.Name) (PID $($_.ProcessId))" }) -join ", "
    throw "Cannot publish: executable(s) under output directory are running: $names. Close them and retry."
}

if (Test-Path -LiteralPath $Output) {
    Remove-Item -LiteralPath $Output -Recurse -Force
}
New-Item -ItemType Directory -Path $Output -Force | Out-Null

function Publish-Project([string]$project, [string[]]$extraArgs = @()) {
    Write-Host "Publishing $project..."
    $runtimeArgs = if ($SelfContained) { @("-r", "win-x64", "--self-contained", "-p:WindowsAppSDKSelfContained=true") } else { @("--no-self-contained") }
    # ReadyToRun needs a runtime identifier, so only a self-contained build can have it. Every program gets it: they share
    # one folder, and a later publish would otherwise put back the plain copy of a library they share.
    if ($ReadyToRun) {
        if (-not $SelfContained) { throw "-ReadyToRun needs -SelfContained." }
        $runtimeArgs += "-p:PublishReadyToRun=true"
    }
    $argumentList = @("publish", $project, "-c", $Configuration, "-o", $Output) + $runtimeArgs + $extraArgs
    & dotnet @argumentList
    if ($LASTEXITCODE -ne 0) { throw "Publish failed: $project" }
}

Publish-Project (Join-Path $root "src\DownloadManager.Host\DownloadManager.Host.csproj")
# PERF.10: a release build compiles the native host with Native AOT: one program that answers the browser in about 30 ms
# instead of 100 (docs/plans/perf-baseline-windows.md). It needs Visual Studio's C++ tools (the GitHub runners have them);
# the AOT linker finds them through vswhere, which is not always on PATH.
$nativeHostArgs = @()
if ($SelfContained) {
    $vswhereDir = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer"
    if ((Test-Path -LiteralPath (Join-Path $vswhereDir "vswhere.exe")) -and ($env:PATH -notlike "*$vswhereDir*")) { $env:PATH = "$vswhereDir;$env:PATH" }
    # No native symbol file: it is 41 MB, and the managed .pdb files beside it stay as before.
    $nativeHostArgs = @("-p:PublishAot=true", "-p:NativeDebugSymbols=false")
}
Publish-Project (Join-Path $root "src\DownloadManager.NativeHost\DownloadManager.NativeHost.csproj") $nativeHostArgs
Publish-Project (Join-Path $root "src\DownloadManager.Cli\DownloadManager.Cli.csproj")

# The web UI bridge (DownloadManager.Server.exe, started by the Host when "Web UI" is on in Options). Its pages come
# from webui\dist, which the Server project copies into wwwroot at publish time, so build them first. Same folder as
# the other apps: every app publishes from the same SDK and runtime pack, so shared files are identical, and each exe
# keeps its own runtimeconfig/deps (the Server's InvariantGlobalization applies to the Server alone).
Push-Location (Join-Path $root "webui")
try {
    # Install when node_modules is missing or older than the lock file (npm ci records its install in .package-lock.json).
    $installStamp = "node_modules\.package-lock.json"
    if (-not (Test-Path $installStamp) -or (Get-Item "package-lock.json").LastWriteTimeUtc -gt (Get-Item $installStamp).LastWriteTimeUtc) {
        npm ci
        if ($LASTEXITCODE -ne 0) { throw "Web UI dependency installation failed (npm ci)." }
    }
    npm run build
    if ($LASTEXITCODE -ne 0) { throw "Web UI build failed." }
}
finally {
    Pop-Location
}
foreach ($page in @("index.html", "signin\index.html")) {
    if (-not (Test-Path -LiteralPath (Join-Path $root "webui\dist\$page") -PathType Leaf)) {
        throw "Web UI build did not produce webui\dist\$page"
    }
}
# The bridge cannot be self-contained inside a framework-dependent folder: its runtime files (hostfxr.dll, coreclr.dll)
# would make the other apps look for their framework next to themselves and refuse to start. A plain build therefore
# needs the ASP.NET Core 10 runtime on the PC for the web UI; release builds pass -SelfContained and need nothing.
if (-not $SelfContained) {
    Write-Warning "Plain build: the web UI bridge needs the ASP.NET Core 10 runtime installed. Use -SelfContained for a build that runs anywhere."
}
# Workstation GC and no IIS web.config: the bridge runs beside the desktop app, not in a data centre or under IIS.
Publish-Project (Join-Path $root "src\DownloadManager.Server\DownloadManager.Server.csproj") @("-p:ServerGarbageCollection=false", "-p:IsTransformWebConfigDisabled=true")

if ($RustDesktop) {
    Push-Location (Join-Path $root "src\DownloadManager.Desktop.Rust")
    try {
        $buildArgs = @("build", "--locked", "--bin", "inbound-desktop", "--message-format=json-render-diagnostics")
        if ($Configuration -eq "Release") { $buildArgs += "--release" }
        $binary = @(& cargo @buildArgs | ForEach-Object {
            $message = $_ | ConvertFrom-Json
            if ($message.reason -eq "compiler-artifact" -and $message.target.name -eq "inbound-desktop" -and $message.executable) {
                $message.executable
            }
        })
        if ($LASTEXITCODE -ne 0 -or $binary.Count -ne 1) { throw "Rust desktop build did not identify one executable." }
        $window = Join-Path $Output "DownloadManager.Desktop.WinUI.exe"
        Copy-Item -LiteralPath $binary[0] -Destination $window
        if ((Get-FileHash -LiteralPath $binary[0]).Hash -ne (Get-FileHash -LiteralPath $window).Hash) {
            throw "Rust desktop staging hash mismatch."
        }
        $stagedRuntime = Join-Path $Output "vcruntime140.dll"
        Copy-Item -LiteralPath $vcRuntime.Path -Destination $stagedRuntime -Force
        if ($vcRuntime.Hash -ne (Get-FileHash -LiteralPath $stagedRuntime).Hash) {
            throw "Rust desktop VC runtime staging hash mismatch."
        }
        Copy-Item -LiteralPath (Join-Path $root "assets\app.ico") -Destination (Join-Path $Output "app.ico") -Force
    }
    finally { Pop-Location }
} else {
# WinUI's incremental XAML resource generation can keep a stale .xbf after a
# markup change, which makes the published app fail at startup with
# "XAML parsing failed". Clean this project before publishing it.
$winuiProject = Join-Path $root "src\DownloadManager.Desktop.WinUI\DownloadManager.Desktop.WinUI.csproj"
Write-Host "Cleaning WinUI intermediates..."
$cleanArgs = @($winuiProject, "-c", $Configuration, "-p:Platform=x64")
# A self-contained build keeps its intermediates in a folder of its own.
if ($SelfContained) { $cleanArgs += @("-r", "win-x64") }
& dotnet clean @cleanArgs | Out-Null
if ($LASTEXITCODE -ne 0) { throw "WinUI clean failed." }
Publish-Project $winuiProject @("-p:Platform=x64")

# dotnet publish for this unpackaged WinUI project does not copy the generated
# resource index, but the app cannot load MainWindow.xaml without it. Copy the
# exact .pri produced by the matching build next to the published executable.
$winuiBuildRoot = Join-Path $root "src\DownloadManager.Desktop.WinUI\bin\x64\$Configuration\net10.0-windows10.0.19041.0"
$winuiPriDir = if ($SelfContained) { Join-Path $winuiBuildRoot "win-x64" } else { $winuiBuildRoot }
$winuiPri = Join-Path $winuiPriDir "DownloadManager.Desktop.WinUI.pri"
if (-not (Test-Path $winuiPri -PathType Leaf)) {
    throw "WinUI resource index was not produced at expected path: $winuiPri"
}
Copy-Item $winuiPri (Join-Path $Output "DownloadManager.Desktop.WinUI.pri") -Force

# WinUI's own strings come in about 85 languages; the app is English only. en-us is WinUI's last fallback and stays.
$winuiStrings = @("Microsoft.ui.xaml.dll.mui", "Microsoft.UI.Xaml.Phone.dll.mui")
Get-ChildItem -LiteralPath $Output -Directory | Where-Object { $_.Name -notin @("en-us", "tools", "Microsoft.UI.Xaml") } | ForEach-Object {
    foreach ($name in $winuiStrings) {
        $file = Join-Path $_.FullName $name
        if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file -Force }
    }
    if (-not (Get-ChildItem -LiteralPath $_.FullName -Force)) { Remove-Item -LiteralPath $_.FullName -Force }
}
# Only a self-contained publish carries WinUI's files; otherwise the Windows App SDK runtime provides them.
if ($SelfContained) {
    foreach ($name in $winuiStrings) {
        if (-not (Test-Path -LiteralPath (Join-Path $Output "en-us\$name") -PathType Leaf)) { throw "WinUI's English strings are missing: en-us\$name" }
    }
}

}

# The extension is built and staged beside the app for local testing (Load unpacked, Chrome for Testing). Setup and the
# update package do not ship it: users get the store listings.
Push-Location (Join-Path $root "extensions\chrome")
try {
    if (-not (Test-Path "node_modules")) {
        npm ci
        if ($LASTEXITCODE -ne 0) { throw "Extension dependency installation failed (npm ci)." }
    }
    npm run build
    if ($LASTEXITCODE -ne 0) { throw "Extension build failed." }
}
finally {
    Pop-Location
}

$resolvedExtension = [IO.Path]::GetFullPath($extension)
$resolvedOutputFull = [IO.Path]::GetFullPath($Output)
if (Test-Path -LiteralPath $extensionDestination) {
    Remove-Item -LiteralPath $extensionDestination -Recurse -Force
}
New-Item -ItemType Directory -Path $extensionDestination -Force | Out-Null
Copy-Item (Join-Path $extension "*") $extensionDestination -Recurse -Force

$sourceFiles = Get-ChildItem $extension -File -Recurse
$destinationFiles = Get-ChildItem $extensionDestination -File -Recurse
$sourceRelativePaths = @($sourceFiles | ForEach-Object { $_.FullName.Substring($resolvedExtension.TrimEnd([IO.Path]::DirectorySeparatorChar).Length + 1) } | Sort-Object)
$destinationRelativePaths = @($destinationFiles | ForEach-Object { $_.FullName.Substring($extensionDestination.TrimEnd([IO.Path]::DirectorySeparatorChar).Length + 1) } | Sort-Object)
if (($sourceRelativePaths -join "`n") -cne ($destinationRelativePaths -join "`n")) {
    throw "Extension staging file layout does not match source at $extensionDestination"
}
foreach ($relativePath in $sourceRelativePaths) {
    $sourceHash = (Get-FileHash (Join-Path $extension $relativePath) -Algorithm SHA256).Hash
    $destinationHash = (Get-FileHash (Join-Path $extensionDestination $relativePath) -Algorithm SHA256).Hash
    if ($sourceHash -ne $destinationHash) {
        throw "Extension staging hash mismatch: $relativePath"
    }
}
if (Test-Path (Join-Path $extensionDestination "dist")) {
    throw "Extension staging unexpectedly contains a nested dist directory."
}

# The torrent worker was checked at the start.
Copy-Item -LiteralPath $TorrentWorker (Join-Path $Output "inbound-torrent.exe") -Force

# SITES.9: what others made that ships here, next to the programs (Help > About links it).
Copy-Item -LiteralPath (Join-Path $PSScriptRoot "..\THIRD-PARTY-NOTICES.md") (Join-Path $Output "THIRD-PARTY-NOTICES.md") -Force
if ($RustDesktop) {
    & (Join-Path $PSScriptRoot "rust-desktop-notices.ps1") -Output $Output
}

$required = @(
    "THIRD-PARTY-NOTICES.md",
    "DownloadManager.Host.exe",
    "inbound-torrent.exe",
    "DownloadManager.Desktop.WinUI.exe",
    "app.ico",
    "DownloadManager.NativeHost.exe",
    "DownloadManager.Cli.exe",
    "DownloadManager.Server.exe",
    "wwwroot\index.html",
    "wwwroot\signin\index.html",
    "tools\7-Zip\7z.exe",
    "tools\7-Zip\7z.dll",
    "tools\7-Zip\License.txt"
)
if ($RustDesktop) { $required += @("vcruntime140.dll", "RUST-DESKTOP-NOTICES.md") }
else { $required += "DownloadManager.Desktop.WinUI.pri" }
foreach ($file in $required) {
    if (-not (Test-Path (Join-Path $Output $file))) {
        throw "Published output is missing $file"
    }
}

Write-Host "Published to $Output"
