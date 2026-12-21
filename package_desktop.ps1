# Build the Windows portable (extract-and-run) Support Docs desktop package.
# Usage: powershell -ExecutionPolicy Bypass -File .\package_desktop.ps1
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (Test-Path $cargoBin) { $env:Path = "$cargoBin;$env:Path" }

$manifestPath = Join-Path $root 'src-tauri\Cargo.toml'
& cargo build --release --features custom-protocol --manifest-path $manifestPath
if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed ($LASTEXITCODE)" }

$exe = Join-Path $root 'src-tauri\target\release\support-docs.exe'
if (-not (Test-Path -LiteralPath $exe)) { throw "missing built executable: $exe" }

$release = Join-Path $root 'release'
$stageName = 'SupportDocs-Windows-x64-portable'
$stage = Join-Path $release $stageName
$buildRoot = Join-Path $release '_desktop_build'
$buildStage = Join-Path $buildRoot $stageName
$zip = Join-Path $release "$stageName.zip"
$tmpZip = Join-Path $release "$stageName.zip.tmp"
New-Item -ItemType Directory -Path $release -Force | Out-Null

# Build under a temporary parent with the final folder name so the zip has the
# expected top-level directory while a running copy of $stage stays untouched.
if (Test-Path -LiteralPath $buildRoot) { Remove-Item -LiteralPath $buildRoot -Recurse -Force }
New-Item -ItemType Directory -Path $buildStage -Force | Out-Null

Copy-Item -LiteralPath $exe -Destination (Join-Path $buildStage 'support-docs.exe') -Force
Copy-Item -LiteralPath (Join-Path $root 'libraries.json') -Destination (Join-Path $buildStage 'libraries.json') -Force
$registry = Get-Content -LiteralPath (Join-Path $root 'libraries.json') -Raw -Encoding UTF8 | ConvertFrom-Json
New-Item -ItemType Directory -Path (Join-Path $buildStage 'libraries') -Force | Out-Null
foreach ($lib in $registry.libraries) {
  $libId = [string]$lib.id
  if (-not $libId) { continue }
  $manifestSpec = [string]$lib.manifest
  # Libraries with a remote manifest are optional on-demand downloads; do not bundle their source content.
  if ($manifestSpec -match '^https?://') {
    Write-Output "optional library registered (not bundled): $libId"
    continue
  }
  $libSrc = Join-Path $root (Join-Path 'libraries' $libId)
  if (Test-Path -LiteralPath $libSrc) {
    Copy-Item -LiteralPath $libSrc -Destination (Join-Path $buildStage (Join-Path 'libraries' $libId)) -Recurse -Force
  }
}
# Indexes are machine-local caches; omit them so the first launch builds a clean local index
# instead of comparing nanosecond file stats against mtimes rewritten by zip extraction.
Get-ChildItem -LiteralPath (Join-Path $buildStage 'libraries') -Directory | ForEach-Object {
  $db = Join-Path $_.FullName 'docs.db'
  if (Test-Path -LiteralPath $db) { Remove-Item -LiteralPath $db -Force }
}
Copy-Item -LiteralPath (Join-Path $root 'dist') -Destination (Join-Path $buildStage 'dist') -Recurse -Force
Copy-Item -LiteralPath (Join-Path $root 'src-tauri\portable-README.txt') -Destination (Join-Path $buildStage 'README.txt') -Force

if (Test-Path -LiteralPath $tmpZip) { Remove-Item -LiteralPath $tmpZip -Force }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory(
  $buildStage,
  $tmpZip,
  [System.IO.Compression.CompressionLevel]::Optimal,
  $true
)
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
Move-Item -LiteralPath $tmpZip -Destination $zip -Force

$running = Get-CimInstance Win32_Process -Filter "Name='support-docs.exe'" -ErrorAction SilentlyContinue | Where-Object {
  $_.ExecutablePath -and ([IO.Path]::GetFullPath($_.ExecutablePath)).StartsWith($stage, [StringComparison]::OrdinalIgnoreCase)
}
if ($running) {
  Remove-Item -LiteralPath $buildRoot -Recurse -Force -ErrorAction SilentlyContinue
  Write-Output "zip updated: $zip"
  Write-Output "note: support-docs.exe is currently running from $stage; extracted directory was left untouched. Close the app before rerunning to refresh it."
} else {
  if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
  Move-Item -LiteralPath $buildStage -Destination $stage
  Remove-Item -LiteralPath $buildRoot -Recurse -Force -ErrorAction SilentlyContinue
  Write-Output "extracted directory updated: $stage"
}

$zipItem = Get-Item -LiteralPath $zip
Write-Output ("portable package: {0} ({1:N0} bytes)" -f $zipItem.FullName, $zipItem.Length)