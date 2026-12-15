# Run after the locked Rust build has populated the Cargo cache.
param([Parameter(Mandatory)][string]$Output)
$ErrorActionPreference = 'Stop'
$target = 'x86_64-pc-windows-msvc'
$utf8 = [Text.UTF8Encoding]::new($false, $true)

Push-Location (Join-Path $PSScriptRoot '..\src\DownloadManager.Desktop.Rust')
try {
    $json = & cargo metadata --format-version 1 --locked --offline --filter-platform $target
    if ($LASTEXITCODE) { throw 'Cannot read locked Rust desktop metadata.' }
    $metadata = $json | ConvertFrom-Json
    # Metadata alone includes dev-only features. Ask Cargo for the actual normal edges.
    $tree = & cargo tree --locked --offline --target $target --edges normal --prefix none --format '{p}' --color never
    if ($LASTEXITCODE) { throw 'Cannot resolve Rust desktop dependencies.' }
}
finally { Pop-Location }

$packages = @{}
foreach ($p in $metadata.packages) {
    $key = "$($p.name) v$($p.version)"
    if ($packages.ContainsKey($key)) { throw "Ambiguous Cargo sources for $key" }
    $packages[$key] = $p
}
$keys = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
foreach ($line in $tree) {
    if ($line -notmatch '^(\S+ v\S+)' -or !$packages.ContainsKey($Matches[1])) {
        throw "Unexpected cargo tree entry: $line"
    }
    if ($packages[$Matches[1]].id -ne $metadata.resolve.root) {
        [void]$keys.Add($Matches[1])
    }
}
if (!$keys.Count) { throw 'Empty Rust dependency tree.' }

function Read-Notice([string]$path) {
    $text = [IO.File]::ReadAllText($path, $utf8).Replace("`r`n", "`n").TrimEnd()
    if (!$text) { throw "Empty notice: $path" }
    return $text
}

# AccessKit's crates omit the workspace license files. Use the Apache option
# (the same standard text shipped by winit) and retain the Chromium attribution.
$apache = Read-Notice (Join-Path (Split-Path $packages['winit v0.30.13'].manifest_path) 'LICENSE')
if (!$apache.Contains('END OF TERMS AND CONDITIONS')) { throw 'Missing Apache 2.0 text.' }
$accessKit = @('accesskit v0.25.2', 'accesskit_consumer v0.39.3',
               'accesskit_windows v0.35.3', 'accesskit_winit v0.34.2')
$revision = 'fef9724b0b7b31621f789a162bdfc298f40fc078'
$toolkit = "git+https://github.com/Kaan88/markdown-shared-rs.git?rev=$revision#$revision"

$lines = [Collections.Generic.List[string]]::new()
$lines.Add('# Inbound Rust desktop dependency notices')
$lines.Add("`nWindows production dependencies ($target). Numbers refer to the texts below.`n")
$texts = [Collections.Generic.List[string]]::new()
foreach ($key in $keys) {
    $p = $packages[$key]
    $dir = Split-Path $p.manifest_path
    $files = [ordered]@{}
    if ($p.source -ceq $toolkit -and $p.name -in 'mdshared-app','mdshared-text','mdshared-ui' -and
        !$p.license -and !$p.license_file) {
        $lines.Add("- $key : owner-supplied markdown-shared-rs ($revision); no license declared.")
        continue
    }
    if (!$p.license -or $p.source -notlike 'registry+*') { throw "Review license/source for $key" }
    if ($key -in $accessKit) {
        $header = Read-Notice (Join-Path $dir 'src\lib.rs')
        if ($header -notmatch '^// (Copyright .+)' -or !$header.Contains('LICENSE-APACHE')) {
            throw "Review AccessKit header for $key"
        }
        $files['Apache-2.0'] = $apache
        $files['Copyright'] = $Matches[1]
        if ($p.name -eq 'accesskit') {
            $files['Chromium BSD'] = Read-Notice (Join-Path $PSScriptRoot 'rust-desktop-notices.chromium.txt')
        }
    } else {
        [string[]]$names = @(Get-ChildItem -LiteralPath $dir -File -Force |
            Where-Object Name -Match '^(LICENSE|LICENCE|COPYING|UNLICENSE|NOTICES?)([-._]|$)' |
            ForEach-Object Name)
        [Array]::Sort($names, [StringComparer]::Ordinal)
        foreach ($name in $names) { $files[$name] = Read-Notice (Join-Path $dir $name) }
        if (!$files.Count) { throw "No license text for $key" }
        if ($p.name -eq 'tracing-core') {
            $files['src/spin/LICENSE'] = Read-Notice (Join-Path $dir 'src\spin\LICENSE')
        }
    }
    $refs = foreach ($name in $files.Keys) {
        $text = $files[$name]
        if (!$texts.Contains($text)) { $texts.Add($text) }
        "$name ($($texts.IndexOf($text) + 1))"
    }
    $lines.Add("- $key : $($p.license); $($refs -join ', ')")
}
for ($i = 0; $i -lt $texts.Count; $i++) {
    $lines.Add("`n## Text $($i + 1)`n")
    $lines.Add('~~~~')
    $lines.Add($texts[$i])
    $lines.Add('~~~~')
}
$path = Join-Path (Resolve-Path -LiteralPath $Output).Path 'RUST-DESKTOP-NOTICES.md'
[IO.File]::WriteAllText($path, ($lines -join "`n") + "`n", $utf8)
Write-Host "Wrote $path ($($keys.Count) dependencies, $($texts.Count) distinct texts)."
