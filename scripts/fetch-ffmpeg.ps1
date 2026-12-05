# Downloads the FFmpeg sidecar used by Glint and places it where Tauri expects an externalBin:
#   src-tauri/binaries/ffmpeg-x86_64-pc-windows-msvc.exe
#
# Source: BtbN/FFmpeg-Builds, static GPL build of the FFmpeg 8.1 release branch.
# Why 8.1 and not 9.x: BtbN compiles 8.0/8.1 against nv-codec-headers sdk/13.0
# (NVENC works on NVIDIA driver 570+), while 9.x uses newer headers that need
# driver 610+. Older drivers would silently lose hardware encoding.
#
# Usage:  powershell -ExecutionPolicy Bypass -File scripts/fetch-ffmpeg.ps1 [-WorkDir <empty temp dir>]
param(
  [string]$WorkDir = (Join-Path ([System.IO.Path]::GetTempPath()) ("glint-ffmpeg-" + [guid]::NewGuid().ToString("N"))),
  [string]$Branch = '8.1'
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$root    = Split-Path -Parent $PSScriptRoot
$destDir = Join-Path $root 'src-tauri\binaries'
$dest    = Join-Path $destDir 'ffmpeg-x86_64-pc-windows-msvc.exe'
$ua      = @{ 'User-Agent' = 'glint-build-script' }

New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
New-Item -ItemType Directory -Force -Path $destDir | Out-Null

$rel = Invoke-RestMethod -Uri 'https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/latest' -Headers $ua
$assetName = "ffmpeg-n$Branch-latest-win64-gpl-$Branch.zip"
$asset = $rel.assets | Where-Object { $_.name -eq $assetName } | Select-Object -First 1
if (-not $asset) { throw "Asset $assetName not found in BtbN latest release" }
$sums = $rel.assets | Where-Object { $_.name -eq 'checksums.sha256' } | Select-Object -First 1

$zip = Join-Path $WorkDir $assetName
Write-Host "Downloading $assetName ($([math]::Round($asset.size/1MB,1)) MB) ..."
Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zip -UseBasicParsing -Headers $ua
if ($sums) {
  $sumText = (Invoke-WebRequest -Uri $sums.browser_download_url -UseBasicParsing -Headers $ua).Content
  if ($sumText -is [byte[]]) { $sumText = [Text.Encoding]::ASCII.GetString($sumText) }
  $line = ($sumText -split "`n") | Where-Object { $_ -match [regex]::Escape($assetName) } | Select-Object -First 1
  if (-not $line) { throw "No checksum listed for $assetName" }
  $expected = ($line.Trim() -split '\s+')[0].ToLower()
  $actual = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
  if ($expected -ne $actual) { throw "SHA-256 mismatch: expected $expected, got $actual" }
  Write-Host "SHA-256 verified: $actual"
} else {
  Write-Warning 'checksums.sha256 not published in this release; skipping verification'
}

$extract = Join-Path $WorkDir 'x'
Expand-Archive -Path $zip -DestinationPath $extract -Force
$exe = Get-ChildItem -Path $extract -Recurse -Filter 'ffmpeg.exe' | Select-Object -First 1
if (-not $exe) { throw 'ffmpeg.exe not found in archive' }
Copy-Item $exe.FullName $dest -Force
$lic = Get-ChildItem -Path $extract -Recurse -Filter 'LICENSE*' | Select-Object -First 1
if ($lic) { Copy-Item $lic.FullName (Join-Path $destDir 'FFMPEG-LICENSE.txt') -Force }

Write-Host "FFmpeg sidecar ready: $dest ($([math]::Round((Get-Item $dest).Length/1MB,1)) MB)"
Remove-Item -Recurse -Force $WorkDir
