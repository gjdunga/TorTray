#requires -Version 5.1
<#
.SYNOPSIS
Downloads the official Tor Expert Bundle for Windows x86_64 and replaces TorTray\vendor.

.DESCRIPTION
Fetches the pinned bundle version from dist.torproject.org, verifies its SHA-256 hash,
extracts it, and replaces the contents of TorTray\vendor with tor\, data\ and docs\.

.PARAMETER Version
Bundle version to download (default: 16.0.4, the version recorded in the spec).
#>
[CmdletBinding()]
param(
    [string]$Version = "16.0.4"
)

$ErrorActionPreference = "Stop"

# SHA-256 of tor-expert-bundle-windows-x86_64-16.0.4.tar.gz (update with Version).
$ExpectedSha256 = "a604c095282582fb7a466a47c945715f0ea148cbe8bbfe71a070970c702dbbd9"
$Url = "https://dist.torproject.org/torbrowser/$Version/tor-expert-bundle-windows-x86_64-$Version.tar.gz"

$crateRoot = Split-Path -Parent $PSScriptRoot
$vendor = Join-Path $crateRoot "vendor"
$work = Join-Path ([System.IO.Path]::GetTempPath()) ("tortray-fetch-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $work | Out-Null

try {
    $archive = Join-Path $work "tor-expert-bundle.tar.gz"
    Write-Host "Downloading $Url"
    Invoke-WebRequest -Uri $Url -OutFile $archive -UseBasicParsing

    $hash = (Get-FileHash -Path $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($hash -ne $ExpectedSha256) {
        throw "SHA-256 mismatch: expected $ExpectedSha256, got $hash. Update `$ExpectedSha256 if the bundle version changed."
    }

    $extract = Join-Path $work "extract"
    New-Item -ItemType Directory -Path $extract | Out-Null
    tar -xzf $archive -C $extract
    if ($LASTEXITCODE -ne 0) {
        throw "tar failed with exit code $LASTEXITCODE"
    }

    # The tarball has one top-level folder; use it when tor\ is not directly inside extract.
    $source = $extract
    if (-not (Test-Path (Join-Path $extract "tor"))) {
        $children = @(Get-ChildItem -Path $extract -Directory)
        if ($children.Count -eq 1) {
            $source = $children[0].FullName
        }
    }
    if (-not (Test-Path (Join-Path $source "tor\tor.exe"))) {
        throw "tor\tor.exe was not found in the downloaded bundle"
    }

    if (Test-Path $vendor) {
        Remove-Item -Path $vendor -Recurse -Force
    }
    Move-Item -Path $source -Destination $vendor
    Write-Host "Tor Expert Bundle $Version installed in $vendor"
}
finally {
    if (Test-Path $work) {
        Remove-Item -Path $work -Recurse -Force
    }
}
