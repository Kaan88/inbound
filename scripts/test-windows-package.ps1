# Synthetic archives only. No installed files, signing key or network needed.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
Add-Type -AssemblyName System.IO.Compression
$check = Join-Path $PSScriptRoot 'check-windows-package.ps1'
function Test-PackageCase([string]$case, [string]$expected) {
    $path = [IO.Path]::GetTempFileName()
    try {
        $zip = [IO.Compression.ZipFile]::Open($path, [IO.Compression.ZipArchiveMode]::Update)
        try {
            $files = @('app/DownloadManager.Host.exe','app/DownloadManager.Desktop.WinUI.exe',
                'app/DownloadManager.Cli.exe','app/DownloadManager.NativeHost.exe','app/DownloadManager.Server.exe',
                'app/inbound-torrent.exe','app/tools/7-Zip/7z.exe','register-native-host.ps1',
                'app/hostfxr.dll','app/coreclr.dll','app/app.ico','app/vcruntime140.dll',
                'app/RUST-DESKTOP-NOTICES.md','app/THIRD-PARTY-NOTICES.md','apply-update.ps1','install.ps1')
            if ($case -eq 'dual') { $files += 'app/comparison-winui/inbound-comparison.flag' }
            if ($case -eq 'xaml') { $files += 'app/Microsoft.UI.Xaml.dll' }
            if ($case -eq 'legacy') { $files += 'app/DownloadManager.Desktop.WinUI.pri' }
            if ($case -eq 'duplicate') { $files += 'APP\VCRUNTIME140.DLL' }
            foreach ($name in $files) {
                if ($case -eq 'missing' -and $name -eq 'app/RUST-DESKTOP-NOTICES.md') { continue }
                $entry = $zip.CreateEntry($name)
                if ($case -eq 'empty' -and $name -eq 'app/vcruntime140.dll') { continue }
                $writer = [IO.StreamWriter]::new($entry.Open())
                try {
                    if ($name -ne 'install.ps1') { $writer.Write('test') }
                    elseif ($case -eq 'version') { $writer.WriteLine('# [string]$Version = "2.3.4"') }
                    else { $writer.WriteLine('    [string]$Version = "2.3.4",') }
                } finally { $writer.Dispose() }
            }
        } finally { $zip.Dispose() }
        $failure = ''
        try { & $check -Package $path -Version '2.3.4' }
        catch { $failure = $_.Exception.Message }
        if ((!$expected -and $failure) -or ($expected -and !$failure.Contains($expected))) {
            throw "Unexpected result for ${case}: $failure"
        }
        Write-Host "Passed: $case"
    } finally { [IO.File]::Delete($path) }
}
Test-PackageCase 'valid' ''
Test-PackageCase 'missing' 'RUST-DESKTOP-NOTICES.md'
Test-PackageCase 'empty' 'vcruntime140.dll'
Test-PackageCase 'dual' 'retired WinUI'
Test-PackageCase 'xaml' 'retired WinUI'
Test-PackageCase 'legacy' 'retired WinUI'
Test-PackageCase 'duplicate' 'Duplicate ZIP entry'
Test-PackageCase 'version' 'does not declare version'
