#requires -Version 5.1
<#
.SYNOPSIS
Builds the TorTray Windows installer with NSIS.

.DESCRIPTION
Reads the version from Cargo.toml, gets the Tor Expert Bundle when it is missing,
and writes dist\TorTray-Setup-<version>-x64.exe.

Prerequisites:
  cargo build --release --locked
  NSIS installed (makensis on PATH or in Program Files (x86)\NSIS)
#>
[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"

$crateRoot = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $crateRoot "target\release\TorTray.exe"
$vendorTor = Join-Path $crateRoot "vendor\tor\tor.exe"

if (-not (Test-Path $exe)) {
    throw "target\release\TorTray.exe was not found. Run: cargo build --release --locked"
}

if (-not (Test-Path $vendorTor)) {
    Write-Host "Tor Expert Bundle is missing. Running fetch-tor.ps1..."
    & (Join-Path $PSScriptRoot "fetch-tor.ps1")
    if ($LASTEXITCODE -ne 0) {
        throw "fetch-tor.ps1 failed with exit code $LASTEXITCODE"
    }
}

$meta = & cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) {
    throw "cargo metadata failed with exit code $LASTEXITCODE"
}
$package = $meta.packages | Where-Object { $_.name -eq "tortray" } | Select-Object -First 1
if (-not $package -or -not $package.version) {
    throw "Could not read the tortray version from cargo metadata"
}
$version = $package.version
$versionNum = "$version.0"

$makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $makensis) {
    $candidates = @(
        "${env:ProgramFiles(x86)}\NSIS\makensis.exe",
        "$env:ProgramFiles\NSIS\makensis.exe"
    )
    $makensis = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $makensis) {
    throw "makensis was not found. Install NSIS or add it to PATH."
}

New-Item -ItemType Directory -Force -Path (Join-Path $crateRoot "dist") | Out-Null

Push-Location (Join-Path $crateRoot "installer")
try {
    & $makensis "/DVERSION=$version" "/DVERSION_NUM=$versionNum" "TorTray.nsi"
    if ($LASTEXITCODE -ne 0) {
        throw "makensis failed with exit code $LASTEXITCODE"
    }
}
finally {
    Pop-Location
}

$installer = Join-Path $crateRoot "dist\TorTray-Setup-$version-x64.exe"
Write-Host "Installer written to $installer"
