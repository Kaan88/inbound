# Run the same package checks for an unsigned build and before release signing.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Package,
    [Parameter(Mandatory)][string]$Version
)
$ErrorActionPreference = "Stop"
$package = (Resolve-Path -LiteralPath $Package).Path
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [System.IO.Compression.ZipFile]::OpenRead($package)
try {
    $entries = @{}
    foreach ($entry in $archive.Entries) {
        $name = $entry.FullName.Replace('\', '/')
        if ($entries.ContainsKey($name)) { throw "Duplicate ZIP entry '$name'." }
        $entries[$name] = $entry
    }
    foreach ($requiredEntry in @(
        "app/DownloadManager.Host.exe",
        "app/DownloadManager.Cli.exe",
        "app/DownloadManager.NativeHost.exe",
        "app/DownloadManager.Server.exe",
        "app/inbound-torrent.exe",
        "app/tools/7-Zip/7z.exe",
        "register-native-host.ps1",
        "app/DownloadManager.Desktop.WinUI.exe",
        # The bundled runtimes: without them the update only runs on a PC that happens to have them.
        "app/hostfxr.dll",
        "app/coreclr.dll",
        "app/vcruntime140.dll",
        "app/RUST-DESKTOP-NOTICES.md",
        "app/THIRD-PARTY-NOTICES.md",
        "app/app.ico",
        "install.ps1",
        "apply-update.ps1"
    )) {
        if (!$entries.ContainsKey($requiredEntry) -or $entries[$requiredEntry].Length -eq 0 -or
            $entries[$requiredEntry].FullName.Replace('\', '/') -cne $requiredEntry) {
            throw "Update ZIP is missing required entry '$requiredEntry'."
        }
    }

    if ($entries.Keys -match '^app/(comparison-winui/|DownloadManager\.Desktop\.WinUI\.(pri|dll)$|Microsoft\.UI\.Xaml\.dll$)') {
        throw "The update ZIP includes the retired WinUI frontend."
    }
    $installEntry = $entries["install.ps1"]
    $reader = [IO.StreamReader]::new($installEntry.Open())
    try { $installScript = $reader.ReadToEnd() }
    finally { $reader.Dispose() }
    $versionPattern = '(?m)^\s*\[string\]\s*\$Version\s*=\s*"' + [regex]::Escape($Version) + '",?\s*$'
    if ($installScript -notmatch $versionPattern) {
        throw "The packaged install.ps1 does not declare version $Version."
    }
}
finally {
    $archive.Dispose()
}
