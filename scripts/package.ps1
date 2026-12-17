[CmdletBinding()]
param(
    [string]$Version = "0.10.0",
    # The native torrent worker, passed on to publish.ps1 (default: artifacts\torrent-worker\win-x64\inbound-torrent.exe).
    [string]$TorrentWorker,
    # Local preview only; keep both the publish tree and zip out of release paths.
    [switch]$RustDesktop,
    # CI: package the same clean staging tree compiled into Setup.
    [switch]$FromInstaller
)

$ErrorActionPreference = "Stop"
if ($Version -notmatch '\A[0-9]+(?:\.[0-9]+){2,3}\z') { throw "Invalid package version." }
$root = Split-Path -Parent $PSScriptRoot
$workerArgs = @{}
$props = [xml](Get-Content -LiteralPath (Join-Path $root "Directory.Build.props") -Raw)
$versions = $props.SelectNodes('/Project/PropertyGroup/Version')
if ($versions.Count -ne 1 -or $Version -cne $versions[0].InnerText.Trim()) {
    throw "Package version must match Directory.Build.props."
}
if ($FromInstaller -and $RustDesktop) { throw "Preview builds require their own staging area." }
if ($RustDesktop) {
    $preview = Join-Path $root "artifacts\rust-preview\package"
    $packageRoot = Join-Path $preview "Inbound-RustPreview-$Version-windows-x64"
    # publish.ps1 validates all ancestors (including package) before writing.
    # Keep its sibling extension directory outside the archive.
    $appOut = Join-Path $preview "publish\app"
    $workerArgs.Output = $appOut
    $workerArgs.RustDesktop = $true
    foreach ($target in @($packageRoot, "$packageRoot.zip")) {
        if (Test-Path -LiteralPath $target) { throw "Refusing to overwrite existing preview: $target" }
    }
} else {
    $packageRoot = Join-Path $root "artifacts\package\Inbound-$Version-windows-x64"
    $appOut = Join-Path $root "artifacts\app"
    if ($FromInstaller) {
        $appOut = Join-Path $root "artifacts\installer-app"
        $desktop = Get-Item -LiteralPath (Join-Path $appOut "DownloadManager.Desktop.WinUI.exe")
        if ($desktop.VersionInfo.ProductVersion -cne $Version -or (Test-Path (Join-Path $appOut "comparison-winui"))) { throw "Wrong installer payload." }
    } else { & (Join-Path $PSScriptRoot "build.ps1") -Configuration Release }
}
$packageFile = "$packageRoot.zip"

# Self-contained like Setup: an update replaces the whole app folder, so it must not start
# depending on a runtime that Setup never asked the PC to have.
if ($TorrentWorker) { $workerArgs.TorrentWorker = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TorrentWorker) }
if (!$FromInstaller) { & (Join-Path $PSScriptRoot "publish.ps1") -Configuration Release -SelfContained @workerArgs }

if (-not $RustDesktop -and (Test-Path $packageRoot)) { Remove-Item $packageRoot -Recurse -Force }
New-Item -ItemType Directory -Path $packageRoot -Force:(!$RustDesktop) | Out-Null
Copy-Item $appOut (Join-Path $packageRoot "app") -Recurse -Force
$installText = Get-Content (Join-Path $PSScriptRoot "install.ps1") -Raw
$versionDefault = [regex]'(?m)^(\s*\[string\]\$Version\s*=\s*")[0-9]+(?:\.[0-9]+){2,3}(",?\s*)$'
if ($versionDefault.Matches($installText).Count -ne 1) {
    throw "Expected one numeric Version default in install.ps1."
}
$installText = $versionDefault.Replace($installText, '${1}' + $Version + '${2}')
Set-Content -Path (Join-Path $packageRoot "install.ps1") -Value $installText -Encoding UTF8
Copy-Item (Join-Path $PSScriptRoot "repair.ps1") $packageRoot
Copy-Item (Join-Path $PSScriptRoot "apply-update.ps1") $packageRoot
Copy-Item (Join-Path $PSScriptRoot "uninstall.ps1") $packageRoot
Copy-Item (Join-Path $PSScriptRoot "register-native-host.ps1") $packageRoot
# repair.ps1 and uninstall.ps1 close the app through it, as Setup does.
Copy-Item (Join-Path $PSScriptRoot "stop-for-setup.ps1") $packageRoot
Copy-Item (Join-Path $root "README.md") $packageRoot
# Only the documents meant for users, by name: docs\ also holds plans, mockups, store screenshots and whatever local
# file was put there, none of which belongs in a release (audit 4 L23).
$packagedDocs = @(
    "architecture.md",
    "browser-integration.md",
    "chrome-extension-privacy.md",
    "docker.md",
    "extraction.md",
    "ipc-protocol.md"
)
New-Item -ItemType Directory -Path (Join-Path $packageRoot "docs") -Force | Out-Null
foreach ($doc in $packagedDocs) {
    $docPath = Join-Path $root "docs\$doc"
    if (-not (Test-Path -LiteralPath $docPath -PathType Leaf)) { throw "A packaged document is missing: docs\$doc" }
    Copy-Item -LiteralPath $docPath (Join-Path $packageRoot "docs")
}

if (-not $RustDesktop -and (Test-Path $packageFile)) { Remove-Item $packageFile -Force }
Compress-Archive -Path (Join-Path $packageRoot "*") -DestinationPath $packageFile -CompressionLevel Optimal
& (Join-Path $PSScriptRoot "check-windows-package.ps1") -Package $packageFile -Version $Version
Write-Host "Package: $packageFile"
