$ErrorActionPreference = "SilentlyContinue"

function Test-MpvInstalled {
    if (Get-Command "mpv.exe" -ErrorAction SilentlyContinue) {
        return $true
    }
    $wingetLink = Join-Path $env:LOCALAPPDATA "Microsoft\WinGet\Links\mpv.exe"
    if (Test-Path -LiteralPath $wingetLink -PathType Leaf) {
        return $true
    }
    $pkgsDir = Join-Path $env:LOCALAPPDATA "Microsoft\WinGet\Packages"
    if (Test-Path -LiteralPath $pkgsDir -PathType Container) {
        $pkgDirs = Get-ChildItem -LiteralPath $pkgsDir -Directory -Filter "shinchiro.mpv*" -ErrorAction SilentlyContinue
        foreach ($dir in $pkgDirs) {
            $found = Get-ChildItem -LiteralPath $dir.FullName -Filter "mpv.exe" -File -Recurse -Depth 3 -ErrorAction SilentlyContinue | Select-Object -First 1
            if ($null -ne $found) {
                return $true
            }
        }
    }
    if ($env:ProgramFiles -and (Test-Path -LiteralPath (Join-Path $env:ProgramFiles "mpv\mpv.exe") -PathType Leaf)) {
        return $true
    }
    $pf86 = ${env:ProgramFiles(x86)}
    if ($pf86 -and (Test-Path -LiteralPath (Join-Path $pf86 "mpv\mpv.exe") -PathType Leaf)) {
        return $true
    }
    return $false
}

function Test-YtDlpInstalled {
    if (Get-Command "yt-dlp.exe" -ErrorAction SilentlyContinue) {
        return $true
    }
    $wingetLink = Join-Path $env:LOCALAPPDATA "Microsoft\WinGet\Links\yt-dlp.exe"
    if (Test-Path -LiteralPath $wingetLink -PathType Leaf) {
        return $true
    }
    return $false
}

$needMpv = -not (Test-MpvInstalled)
$needYtDlp = -not (Test-YtDlpInstalled)

if (-not $needMpv -and -not $needYtDlp) {
    exit 0
}

$winget = Get-Command "winget.exe" -ErrorAction SilentlyContinue
if ($null -eq $winget) {
    exit 0
}

$commonArgs = @(
    "--exact",
    "--source", "winget",
    "--accept-package-agreements",
    "--accept-source-agreements",
    "--disable-interactivity",
    "--silent"
)

if ($needMpv) {
    try {
        & $winget.Source install --id "shinchiro.mpv" @commonArgs | Out-Null
    } catch {
    }
}

if ($needYtDlp) {
    try {
        & $winget.Source install --id "yt-dlp.yt-dlp" @commonArgs | Out-Null
    } catch {
    }
}

exit 0
