[CmdletBinding()]
param(
    [string]$Version = "0.10.2",
    [string]$Iscc,
    # A Setup without the Firefox add-on, for local test builds. A release Setup carries it (EXT.S4).
    [switch]$NoFirefoxXpi,
    # The native torrent worker, passed on to publish.ps1 (default: artifacts\torrent-worker\win-x64\inbound-torrent.exe).
    [string]$TorrentWorker,
    # Local preview only. Setup still uses the production AppId and install directory.
    [switch]$RustDesktop,
    # Private dual frontend installer, excluded from release outputs.
    [switch]$Comparison
)

# Builds artifacts\installer\InboundSetup-<Version>.exe: a per-user Inno Setup installer
# with the Rust desktop, app-local VC runtime and self-contained .NET services.
$ErrorActionPreference = "Stop"
$versionPattern = '^\d+(?:\.\d+){2,3}$'
if ($Version -notmatch $versionPattern) {
    throw "Version must contain exactly 3 or 4 numeric components (for example, 1.2.3 or 1.2.3.4)."
}
$root = Split-Path -Parent $PSScriptRoot
$versionPropsPath = Join-Path $root "Directory.Build.props"
if (-not (Test-Path -LiteralPath $versionPropsPath -PathType Leaf)) {
    throw "Project version source was not found: $versionPropsPath"
}
$versionProps = [xml](Get-Content -LiteralPath $versionPropsPath -Raw)
$versionNodes = $versionProps.SelectNodes('/Project/PropertyGroup/Version')
if ($versionNodes.Count -ne 1) {
    throw "Expected exactly one Version in Directory.Build.props; found $($versionNodes.Count)."
}
$sourceVersion = $versionNodes[0].InnerText.Trim()
if ($Version -cne $sourceVersion) {
    throw "Installer version $Version must match the project version $sourceVersion in Directory.Build.props."
}

$artifactsRoot = [IO.Path]::GetFullPath((Join-Path $root "artifacts")).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
if ($Comparison -and ($RustDesktop -or $NoFirefoxXpi)) { throw "Use Comparison alone with the signed Firefox payload." }
$sourceRoot = if ($Comparison) { Join-Path $artifactsRoot "comparison" } elseif ($RustDesktop) { Join-Path $artifactsRoot "rust-preview" } else { $artifactsRoot }
$appOut = Join-Path $sourceRoot "installer-app"
$setupName = if ($Comparison) { "InboundSetup-Comparison-$Version" } elseif ($RustDesktop) { "InboundSetup-RustPreview-$Version" } else { "InboundSetup-$Version" }
$setup = Join-Path $sourceRoot "installer\$setupName.exe"
$artifactsPrefix = $artifactsRoot + [IO.Path]::DirectorySeparatorChar
foreach ($target in @($appOut)) {
    $canonicalTarget = [IO.Path]::GetFullPath($target).TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
    if (-not $canonicalTarget.StartsWith($artifactsPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Installer staging paths must be strict descendants of artifacts: $canonicalTarget"
    }
}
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
                throw "Installer staging paths must not contain reparse points: $currentPath"
            }
        }
    }
}
Assert-NoReparsePointInPath $artifactsRoot
Assert-NoReparsePointInPath $appOut
if ($RustDesktop -or $Comparison) {
    Assert-NoReparsePointInPath $setup
    if (Test-Path -LiteralPath $setup) { throw "Refusing to overwrite existing preview: $setup" }
}

if (-not $Iscc) {
    $Iscc = @(
        (Join-Path $env:ProgramFiles "Inno Setup 7\ISCC.exe"),
        (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe"),
        (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $Iscc) { throw "Inno Setup (ISCC.exe) not found; pass -Iscc <path>." }

$workerArgs = @{}
if ($RustDesktop) { $workerArgs.RustDesktop = $true }
if ($TorrentWorker) { $workerArgs.TorrentWorker = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TorrentWorker) }
& (Join-Path $PSScriptRoot "publish.ps1") -Configuration Release -Output ([IO.Path]::GetFullPath($appOut)) -SelfContained @workerArgs
if ($LASTEXITCODE -ne 0) { throw "Publish failed." }

if ($Comparison) {
    # Keep the legacy XAML resource index and the Windows App SDK out of the Rust/Host directory.
    $legacy = Join-Path $appOut "comparison-winui"
    if (Test-Path -LiteralPath $legacy) { throw "Unexpected comparison directory in standard payload." }
    $project = Join-Path $root "src\DownloadManager.Desktop.WinUI\DownloadManager.Desktop.WinUI.csproj"
    & dotnet publish $project -c Release -r win-x64 --self-contained -p:Platform=x64 -p:WindowsAppSDKSelfContained=true -p:InboundComparison=true -o $legacy
    if ($LASTEXITCODE) { throw "Comparison WinUI publish failed." }
    $pri = Join-Path (Split-Path $project) "bin\x64\Release\net10.0-windows10.0.19041.0\win-x64\DownloadManager.Desktop.WinUI.pri"
    Copy-Item -LiteralPath $pri -Destination $legacy -Force
    foreach ($name in @("DownloadManager.Desktop.WinUI.exe", "DownloadManager.Desktop.WinUI.pri", "Microsoft.UI.Xaml.dll")) {
        if (!(Test-Path -LiteralPath (Join-Path $legacy $name) -PathType Leaf)) { throw "Missing comparison component: $name" }
    }
    Copy-Item (Join-Path $appOut "THIRD-PARTY-NOTICES.md") $legacy
    [IO.File]::WriteAllText((Join-Path $legacy "inbound-comparison.flag"), $Version)
}

# EXT.S4: the signed Firefox add-on (scripts\sign-extension-firefox.ps1) for the extension version being built.
$isccArgs = @("/DAppVersion=$Version", "/DSourceRoot=$sourceRoot")
if ($RustDesktop -or $Comparison) { $isccArgs += "/F$setupName" }
if (-not $NoFirefoxXpi) {
    $extensionVersion = ([IO.File]::ReadAllText((Join-Path $root "extensions\chrome\package.json")) | ConvertFrom-Json).version
    $xpi = Join-Path $root "artifacts\firefox-addon\inbound-bridge-$extensionVersion-firefox.xpi"
    if (-not (Test-Path -LiteralPath $xpi -PathType Leaf)) {
        throw "The signed Firefox add-on $xpi is missing. Run scripts\sign-extension-firefox.ps1 first, or pass -NoFirefoxXpi for a test build."
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $xpiZip = [IO.Compression.ZipFile]::OpenRead($xpi)
    try { $signed = @($xpiZip.Entries | Where-Object { $_.FullName -in 'META-INF/mozilla.rsa', 'META-INF/cose.sig' }).Count -gt 0 }
    finally { $xpiZip.Dispose() }
    if (-not $signed) { throw "$xpi is not signed by addons.mozilla.org." }
    $isccArgs += "/DFirefoxXpi=$xpi"
}
& $Iscc @isccArgs (Join-Path $root "installer\DownloadManager.iss")
if ($LASTEXITCODE -ne 0) { throw "Inno Setup compile failed." }

# The repository root carries an explicit Low mandatory label (agent sandbox), which files built here
# inherit. Windows starts a Low-labelled exe at Low integrity, and Inno Setup then cannot create its
# %TEMP%\is-*.tmp folder ("Error 5: Access is denied") unless run as admin. Give the setup an explicit
# Medium label so a local build behaves like one downloaded from the release page.
& icacls $setup /setintegritylevel M | Out-Null
if ($LASTEXITCODE -ne 0) { throw "Could not set Medium integrity on $setup." }
Write-Host ("Installer: {0} ({1:N1} MB)" -f $setup, ((Get-Item $setup).Length / 1MB))
