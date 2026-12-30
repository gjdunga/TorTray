#requires -Version 5.1
<#
.SYNOPSIS
Signs the TorTray release artifacts in dist\ with the TorTray OpenPGP key.

.DESCRIPTION
Creates a detached, ASCII-armored signature (.asc) for TorTray.exe and the
installer, writes SHA256SUMS, and signs SHA256SUMS. Also copies the public
keys into dist\ for release upload.

The key must be in the local GnuPG keyring. Set the environment variable
GPG_PASSPHRASE when the key has a passphrase.
#>
[CmdletBinding()]
param(
    [string]$KeyId = "0AF297604006CCA7",
    [string]$Dist = ""
)

$ErrorActionPreference = "Stop"

$crateRoot = Split-Path -Parent $PSScriptRoot
if (-not $Dist) {
    $Dist = Join-Path $crateRoot "dist"
}

if (-not (Test-Path $Dist)) {
    throw "dist folder not found: $Dist. Build the release and the installer first."
}

$gpgArgs = @("--batch", "--yes")
if ($env:GPG_PASSPHRASE) {
    $gpgArgs += @("--pinentry-mode", "loopback", "--passphrase", $env:GPG_PASSPHRASE)
}

function Invoke-Gpg {
    param([string[]]$Arguments)
    & gpg @gpgArgs @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "gpg failed with exit code $LASTEXITCODE ($Arguments -join ' ')"
    }
}

$exe = Join-Path $Dist "TorTray.exe"
if (-not (Test-Path $exe)) {
    throw "dist\TorTray.exe was not found. Copy target\release\TorTray.exe to dist\ first."
}

$installers = @(Get-ChildItem -Path $Dist -Filter "TorTray-Setup-*-x64.exe")
if ($installers.Count -ne 1) {
    throw "Expected exactly one TorTray-Setup-*-x64.exe in dist\, found $($installers.Count)."
}

$artifacts = @("TorTray.exe", $installers[0].Name)

foreach ($name in $artifacts) {
    $path = Join-Path $Dist $name
    Invoke-Gpg @("--local-user", $KeyId, "--armor", "--detach-sign", "--output", "$path.asc", $path)
    Write-Host "Signed $name"
}

$sumsPath = Join-Path $Dist "SHA256SUMS"
$lines = foreach ($name in $artifacts) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::OpenRead((Join-Path $Dist $name))
    try {
        $hash = ($sha.ComputeHash($stream) | ForEach-Object { $_.ToString("x2") }) -join ""
    }
    finally {
        $stream.Dispose()
        $sha.Dispose()
    }
    "$hash  $name"
}
Set-Content -Path $sumsPath -Value $lines -Encoding ascii
Invoke-Gpg @("--local-user", $KeyId, "--armor", "--detach-sign", "--output", "$sumsPath.asc", $sumsPath)
Write-Host "Signed SHA256SUMS"

$keysDir = Join-Path (Split-Path -Parent $PSScriptRoot) "keys"
Copy-Item (Join-Path $keysDir "tortray-signing-key.asc") (Join-Path $Dist "tortray-signing-key.asc") -Force
Copy-Item (Join-Path $keysDir "gabriel-dungan-6877843761D5C6E6.asc") (Join-Path $Dist "gabriel-dungan-6877843761D5C6E6.asc") -Force

Write-Host "Done. Verify with: gpg --verify TorTray.exe.asc TorTray.exe"
