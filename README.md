# Aurora Explorer — 0.7.1

Native Rust file manager for Windows x64 with tabs, split panes, archive browsing, gallery, music player, WASAPI playback, EQ, SMTC and internet radio. Independent of Aurora WM and Zen Browser.

## Features

- Tabs, split panes, adjustable columns, saved folders and workspace state.
- ZIP/7z browsing and extraction, drag and drop, image gallery and media preview.
- Local playback with WASAPI Shared/Exclusive, EQ, spectrum and SMTC.
- Online radio with station selection, current-song metadata when available, and separate local playlists.
- Optional additional station presets via `radio-stations-v1.txt`.
- Keyboard shortcuts: `Ctrl+M` inline player, `Ctrl+Alt+M` full player, `Ctrl+P` preview, `Alt+G` gallery, `Ctrl+I` radio menu, `Ctrl+R` refresh.

## Windows 11 x64: binary release

Extract the release ZIP, verify its published SHA-256 and run in ordinary Windows PowerShell:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\Install.ps1
```

No Rust compiler or test suite is required for the binary release. The app is installed per-user under `%LOCALAPPDATA%\Programs\AuroraExplorer`, registered in App Paths as `aurora-explorer.exe`, and added to Start. Aurora WM's Alt+E binding uses that registration. Existing user settings and playlists in `%LOCALAPPDATA%\AuroraExplorer` are retained. On first install the three Radio Relax presets are added via the radio station configuration file. The standard Windows 11 media components are required; Windows N editions may need the Media Feature Pack. Windows Explorer remains independent.

## Source build

Install Rust, MSVC x64 Build Tools and the Windows SDK. From this repository run `Install.ps1 -BuildFromSource`. The locked release build runs without automatic tests. Original test code and available fixture files are retained for optional development validation.

## Uninstall

Close Aurora Explorer and run `Uninstall.ps1`. User settings and playlists remain on disk.

## Publication

This source is a snapshot, and the binary release is copied from the installed version. Windows 11 installation is not yet validated. Review the local export report before publishing. No license for the original Explorer code has been selected by the owner; decide its license and review rights to included fixtures before making the repository public. No personal playlists, music files, session history, credentials or private signing keys are included.
