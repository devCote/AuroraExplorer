$ErrorActionPreference='Stop'
if (Get-Process aurora-explorer -ErrorAction SilentlyContinue) { throw 'Close Aurora Explorer first.' }
$dest=Join-Path $env:LOCALAPPDATA 'Programs\AuroraExplorer'
$exe=Join-Path $dest 'aurora-explorer.exe'
$key='HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\aurora-explorer.exe'
if (Test-Path $key) { if ((Get-Item $key).GetValue('') -ne $exe) { throw 'Foreign App Paths entry. No changes.' }; Remove-Item $key }
if (Test-Path $exe) { Remove-Item -LiteralPath $exe }
if (Test-Path $dest) { [IO.Directory]::Delete($dest,$false) }
$link=Join-Path ([Environment]::GetFolderPath('Programs')) 'Aurora Explorer.lnk'
if (Test-Path $link) { $s=New-Object -ComObject WScript.Shell; if ($s.CreateShortcut($link).TargetPath -eq $exe) { Remove-Item -LiteralPath $link } }
Write-Host 'Application removed. User settings and playlists retained.'
