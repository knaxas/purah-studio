# Holt die Lizenztexte von allen Rust-Paketen, die wir benutzen. Die müssen bei der exe dabei sein.
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$json = & cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
$packages = ($json | Out-String | ConvertFrom-Json).packages | Where-Object { $_.source } | Sort-Object name, version
$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('Purah Studio uses these Rust packages. Thank you!')
foreach ($p in $packages) {
    $lines.Add('')
    $lines.Add('=' * 70)
    $lines.Add("$($p.name) $($p.version)  ($($p.license))  $($p.repository)")
    $folder = Split-Path $p.manifest_path
    $files = Get-ChildItem $folder -Recurse -File | Where-Object {
        $_.Name -match '^(licen[sc]e|copying|copyright|notice|ofl|ufl)' -and $_.Extension -notin '.rs', '.png'
    }
    foreach ($f in $files) {
        $lines.Add("--- $($f.Name)")
        $lines.Add([IO.File]::ReadAllText($f.FullName))
    }
}
[IO.File]::WriteAllLines([IO.Path]::GetFullPath((Join-Path (Get-Location) $Out)), $lines)
Write-Host "$($packages.Count) packages"
