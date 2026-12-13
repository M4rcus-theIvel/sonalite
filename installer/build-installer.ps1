param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$CargoTomlPath = Join-Path $RepoRoot "Cargo.toml"
$IssPath = Join-Path $PSScriptRoot "sonalite.iss"

if (-not (Test-Path -LiteralPath $CargoTomlPath -PathType Leaf)) {
    throw "Cargo.toml not found at $CargoTomlPath"
}

$version = $null
$inPackage = $false
foreach ($line in Get-Content -LiteralPath $CargoTomlPath -Encoding UTF8) {
    if ($line -match '^\s*\[([^\]]+)\]') {
        $inPackage = ($matches[1].Trim() -eq "package")
        continue
    }
    if ($inPackage -and $line -match '^\s*version\s*=\s*"([^"]+)"') {
        $version = $matches[1].Trim()
        break
    }
}

if ([string]::IsNullOrWhiteSpace($version)) {
    throw "Could not parse [package] version from $CargoTomlPath"
}

Write-Host "SonaLite version: $version"

if (-not $SkipBuild) {
    Write-Host "Building release binary..."
    Push-Location $RepoRoot
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

$ExePath = Join-Path $RepoRoot "target\release\ytmusic-lite.exe"
if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "Release binary not found at $ExePath. Run without -SkipBuild first."
}

function Find-Iscc {
    $cmd = Get-Command "iscc" -ErrorAction SilentlyContinue
    if ($null -ne $cmd) {
        return $cmd.Source
    }
    $candidates = @(
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    )
    foreach ($cand in $candidates) {
        if ($cand -and (Test-Path -LiteralPath $cand -PathType Leaf)) {
            return $cand
        }
    }
    return $null
}

$iscc = Find-Iscc
if ([string]::IsNullOrWhiteSpace($iscc)) {
    throw "Inno Setup 6 compiler (ISCC.exe) not found. Install it via: winget install JRSoftware.InnoSetup"
}

Write-Host "Compiling installer with $iscc..."
& $iscc "/DMyAppVersion=$version" $IssPath
if ($LASTEXITCODE -ne 0) {
    throw "ISCC.exe failed with exit code $LASTEXITCODE"
}

$OutputExe = Join-Path $RepoRoot "dist\SonaLite-Setup-$version.exe"
if (-not (Test-Path -LiteralPath $OutputExe -PathType Leaf)) {
    throw "Expected installer output not found at $OutputExe"
}

$sizeMB = [Math]::Round((Get-Item -LiteralPath $OutputExe).Length / 1MB, 2)
Write-Host "Installer created: $OutputExe ($sizeMB MB)"
