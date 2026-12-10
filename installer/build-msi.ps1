$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$cargoToml = Get-Content "$root\native\Cargo.toml" -Raw
$version = if ($cargoToml -match 'version\s*=\s*"([^"]+)"') { $Matches[1] } else { "2.1.0" }

$wixDll = Get-ChildItem -Path "$root\.build-tools\wix5" -Recurse -Filter "wix.dll" -ErrorAction SilentlyContinue | Select-Object -First 1

if (-not $wixDll) {
    Write-Host "Downloading WiX Toolset v5..."
    $wixDir = "$root\.build-tools\wix5"
    New-Item -ItemType Directory -Force -Path $wixDir | Out-Null
    $zip = "$wixDir\wix.zip"
    Invoke-WebRequest -Uri "https://api.nuget.org/v3-flatcontainer/wix/5.0.2/wix.5.0.2.nupkg" -OutFile $zip -UseBasicParsing
    Expand-Archive -Path $zip -DestinationPath $wixDir -Force
    Remove-Item $zip -Force
    $wixDll = Get-ChildItem -Path $wixDir -Recurse -Filter "wix.dll" | Select-Object -First 1
}

Write-Host "[1/2] Compiling native ultra-low-RAM Rust binary (v$version)..."
Push-Location "$root\native"
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed with exit code $LASTEXITCODE" }
} finally {
    Pop-Location
}

Write-Host "[2/2] Building standalone MSI with WiX v5..."
New-Item -ItemType Directory -Force -Path "$root\dist" | Out-Null
$outMsi = "$root\dist\UtauDiscordRPC-v$version.msi"
Push-Location "$root\installer"
try {
    dotnet "$($wixDll.FullName)" build "UtauDiscordRPC.wxs" -arch x64 -o "$outMsi"
    if ($LASTEXITCODE -ne 0) { throw "WiX build failed with exit code $LASTEXITCODE" }
} finally {
    Pop-Location
}

$exeInfo = Get-Item "$root\native\target\release\UtauDiscordRPC.exe"
$msiInfo = Get-Item $outMsi
Write-Host ""
Write-Host "Build succeeded!"
Write-Host "Version: v$version"
Write-Host "EXE: $($exeInfo.FullName) ($([Math]::Round($exeInfo.Length / 1KB, 1)) KB)"
Write-Host "MSI: $($msiInfo.FullName) ($([Math]::Round($msiInfo.Length / 1KB, 1)) KB)"
