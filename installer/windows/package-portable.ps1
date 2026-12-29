param(
    [string]$Version = "0.1.0",
    [string]$BinaryPath = "target\release\corallum.exe",
    [string]$OutDir = "dist",
    [string]$ReleaseBaseUrl = "https://github.com/corallum/corallum/releases/download/v$Version"
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $BinaryPath)) {
    throw "Binary not found at $BinaryPath. Build it first with 'cargo build --release --bin corallum'."
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$stageDir = Join-Path $OutDir "stage-windows-portable"
if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

Copy-Item $BinaryPath (Join-Path $stageDir "corallum.exe")
foreach ($doc in @("LICENSE", "README.md")) {
    if (Test-Path $doc) {
        Copy-Item $doc (Join-Path $stageDir $doc)
    }
}

$zipName = "corallum-$Version-x86_64-windows-portable.zip"
$zipPath = Join-Path $OutDir $zipName
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
Compress-Archive -Path (Join-Path $stageDir "*") -DestinationPath $zipPath
Remove-Item -Recurse -Force $stageDir

$hash = (Get-FileHash -Algorithm SHA256 -Path $zipPath).Hash.ToLowerInvariant()
$sumsPath = Join-Path $OutDir "SHA256SUMS.txt"
"$hash  $zipName" | Set-Content -Path $sumsPath -Encoding utf8

$manifest = @{
    schema_version = 1
    stable = @{
        version = $Version
        published_at = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
        notes = "Corallum $Version release"
        assets = @{
            "x86_64-pc-windows-msvc" = @{
                url = "$ReleaseBaseUrl/$zipName"
                sha256 = $hash
            }
        }
    }
} | ConvertTo-Json -Depth 6

$manifestPath = Join-Path $OutDir "latest.json"
$manifest | Set-Content -Path $manifestPath -Encoding utf8

Write-Output "Packaged: $zipPath"
Write-Output "SHA256:   $hash"
Write-Output "Manifest: $manifestPath"
