# Make the Windows release files from a finished release build:
#   scripts/package-windows.ps1 [-Target x86_64-pc-windows-msvc] [-Out target\dist]
# writes, in Out, lighted-VERSION-ARCH-windows.msi (the installer, see
# assets\windows\lighted.wxs) and lighted-VERSION-ARCH-windows.zip
# (lighted.exe and its licences, for those who want nothing installed),
# each with its .sha256. The build is target\TARGET\release\lighted.exe,
# or target\release\lighted.exe without -Target. Needs WiX 5
# (dotnet tool install --global wix --version 5.0.2).
param(
    [string]$Target = "",
    [string]$Out = "target\dist"
)
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$triple = if ($Target) { $Target } else { (rustc -vV | Select-String '^host: (.*)').Matches[0].Groups[1].Value }
$arch = $triple.Split("-")[0]
$wixArch = @{ "x86_64" = "x64"; "aarch64" = "arm64" }[$arch]
if (-not $wixArch) { throw "no installer for $triple" }
$exe = if ($Target) { "target\$Target\release\lighted.exe" } else { "target\release\lighted.exe" }
$exe = (Resolve-Path $exe).Path
$name = "lighted-$version-$arch-windows"
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

function Write-Checksum([string]$file) {
    $hash = (Get-FileHash -Algorithm SHA256 $file).Hash.ToLower()
    # (As sha256sum writes it, so `sha256sum -c` checks it.)
    [System.IO.File]::WriteAllText("$file.sha256", "$hash  $(Split-Path -Leaf $file)`n")
}

# The zip: a folder with lighted.exe and the licences.
$stage = Join-Path $Out $name
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory $stage | Out-Null
Copy-Item $exe $stage
Copy-Item LICENSE (Join-Path $stage "LICENSE.txt")
Copy-Item assets\fonts\LICENSE-FiraCode.txt, assets\fonts\LICENSE-SymbolsNerdFont.txt, README.md, CHANGELOG.md $stage
New-Item -ItemType Directory -Force (Join-Path $stage "docs") | Out-Null
Copy-Item docs\GUIDE.md (Join-Path $stage "docs")
$zip = Join-Path $Out "$name.zip"
Remove-Item -Force $zip -ErrorAction SilentlyContinue
Compress-Archive -Path $stage -DestinationPath $zip
Remove-Item -Recurse -Force $stage
Write-Checksum $zip

# The installer.
$msi = Join-Path $Out "$name.msi"
wix build assets\windows\lighted.wxs -arch $wixArch -d "Version=$version" -d "Exe=$exe" -o $msi
if ($LASTEXITCODE -ne 0) { throw "wix build failed" }
Remove-Item -Force (Join-Path $Out "$name.wixpdb") -ErrorAction SilentlyContinue
Write-Checksum $msi

$zip
$msi
