[CmdletBinding()]
param([switch]$BuildFromSource)
$ErrorActionPreference='Stop'
if (Get-Process aurora-explorer -ErrorAction SilentlyContinue) { throw 'Close Aurora Explorer first.' }
$dest=Join-Path $env:LOCALAPPDATA 'Programs\AuroraExplorer'
$exe=Join-Path $dest 'aurora-explorer.exe'
$appKey='HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\aurora-explorer.exe'
if (Test-Path $appKey) { if ((Get-Item $appKey).GetValue('') -ne $exe) { throw 'Another App Paths entry exists. Left unchanged.' } }
if (Test-Path $dest) { throw "Existing installation: $dest. Uninstall it first; settings are preserved." }
if ($BuildFromSource -or !(Test-Path "$PSScriptRoot\payload\aurora-explorer.exe")) {
    if (!(Test-Path "$PSScriptRoot\source\Cargo.toml")) { throw 'Source or release payload missing.' }
    $old=$env:RUSTFLAGS; $oldTarget=$env:CARGO_TARGET_DIR
    Push-Location "$PSScriptRoot\source"
    try {
        $env:RUSTFLAGS='-D warnings'; $env:CARGO_TARGET_DIR=Join-Path $PWD.ProviderPath 'target'
        & cargo.exe build --locked --release --target x86_64-pc-windows-msvc
        if ($LASTEXITCODE -ne 0) { throw 'Release compilation failed.' }
        $candidate=Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc\release\aurora-explorer.exe'
    } finally { $env:RUSTFLAGS=$old; $env:CARGO_TARGET_DIR=$oldTarget; Pop-Location }
} else {
    $candidate=Join-Path $PSScriptRoot 'payload\aurora-explorer.exe'
    $expected=(Get-Content "$PSScriptRoot\payload\SHA256.txt" -Raw).Trim()
    if ((Get-FileHash $candidate).Hash -ne $expected) { throw 'Release checksum mismatch.' }
}
if (!(Test-Path $candidate -PathType Leaf)) { throw 'Executable missing.' }
New-Item -ItemType Directory -Path $dest | Out-Null
Copy-Item -LiteralPath $candidate -Destination $exe
if ((Get-FileHash $candidate).Hash -ne (Get-FileHash $exe).Hash) { throw 'Installed checksum mismatch.' }
New-Item -Path $appKey -Force | Out-Null
Set-Item -Path $appKey -Value $exe
$settings=Join-Path $env:LOCALAPPDATA 'AuroraExplorer'
New-Item -ItemType Directory -Path $settings -Force | Out-Null
$radio=Join-Path $settings 'radio-stations-v1.txt'
if (!(Test-Path $radio)) { Copy-Item "$PSScriptRoot\radio-stations-v1.txt" $radio }
$shortcut=Join-Path ([Environment]::GetFolderPath('Programs')) 'Aurora Explorer.lnk'
$shell=New-Object -ComObject WScript.Shell
$link=$shell.CreateShortcut($shortcut); $link.TargetPath=$exe; $link.WorkingDirectory=$dest; $link.Save()
Write-Host "Installed: $exe" -ForegroundColor Green
Start-Process -FilePath $exe
