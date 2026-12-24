param(
    [string]$Target = 'x86_64-pc-windows-msvc',
    [string]$Version,
    [string]$OutputDir = 'dist'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    if (-not $Version) {
        $metadata = cargo metadata --no-deps --format-version 1 --locked | ConvertFrom-Json
        $Version = ($metadata.packages | Where-Object { $_.name -eq 'rbu-gui' }).version
    }
    if (-not $Version) {
        throw 'Could not determine the workspace version.'
    }

    $targetDir = Join-Path $root "target\$Target\release"
    if (-not (Test-Path (Join-Path $targetDir 'rbu-gui.exe'))) {
        $targetDir = Join-Path $root 'target\release'
    }
    $gui = Join-Path $targetDir 'rbu-gui.exe'
    $cli = Join-Path $targetDir 'rbu.exe'
    foreach ($binary in @($gui, $cli)) {
        if (-not (Test-Path $binary)) {
            throw "Missing release binary: $binary"
        }
    }

    $out = if ([System.IO.Path]::IsPathRooted($OutputDir)) {
        $OutputDir
    } else {
        Join-Path $root $OutputDir
    }
    New-Item -ItemType Directory -Force -Path $out | Out-Null

    $name = "rbu-$Version-$Target"
    $stage = Join-Path $out $name
    if (Test-Path $stage) {
        Remove-Item -Recurse -Force $stage
    }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null

    $files = @(
        @{ Source = $gui; Name = 'rbu-gui.exe' },
        @{ Source = $cli; Name = 'rbu.exe' },
        @{ Source = (Join-Path $root 'README.md'); Name = 'README.md' },
        @{ Source = (Join-Path $root 'LICENSE-MIT'); Name = 'LICENSE-MIT' },
        @{ Source = (Join-Path $root 'LICENSE-APACHE'); Name = 'LICENSE-APACHE' }
    )
    foreach ($file in $files) {
        if (-not (Test-Path $file.Source)) {
            throw "Missing package file: $($file.Source)"
        }
        Copy-Item -LiteralPath $file.Source -Destination (Join-Path $stage $file.Name)
    }

    $checksums = foreach ($file in $files) {
        $path = Join-Path $stage $file.Name
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $($file.Name)"
    }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText(
        (Join-Path $stage 'SHA256SUMS.txt'),
        (($checksums -join "`n") + "`n"),
        $utf8
    )

    $zip = Join-Path $out "$name.zip"
    if (Test-Path $zip) {
        Remove-Item -Force $zip
    }
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal
    Remove-Item -Recurse -Force $stage
    Write-Host "Wrote $zip"
} finally {
    Pop-Location
}
