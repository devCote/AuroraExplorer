# Aurora Explorer 0.8.1

## What's new in 0.8.1

- Passing a directory to AuroraExplorer opens a new tab in an existing window. If no instance is running, it opens the directory in a new window.
- Use `--new-window PATH` to explicitly open a separate window. Startup without arguments is unchanged.
- Native Windows IPC uses the existing UI timer and adds no new dependencies or background services.

### Open directories from PowerShell

```powershell
& "$env:LOCALAPPDATA\Programs\AuroraExplorer\aurora-explorer.exe" (Get-Location).Path
```

For a short `ae` command, add this function to your PowerShell profile (`$PROFILE`):

```powershell
function ae {
    param([string]$Path = ".")
    $Target = (Resolve-Path -LiteralPath $Path -ErrorAction Stop).Path
    & "$env:LOCALAPPDATA\Programs\AuroraExplorer\aurora-explorer.exe" $Target
}
```

Examples: `ae .`, `ae ..`, `ae D:\VIDEOS`.

The handoff uses the first matching main window if several exist. A busy, older, or higher-integrity instance may reject the handoff; no duplicate fallback window is opened. The existing 64-tab limit remains.


## What's new in 0.8.0

- Responsive asynchronous folder navigation and live folder notifications.
- Masonry and grid gallery, Small default size, media scrubbing and disk-backed thumbnail/frame cache (384 MiB target).
- Dark file dialogs, conflict handling, background copy/move/ZIP queue and interactive scrollbars.
- Recursive search with name, extension, type and size filters; results stream during traversal.
- Media Properties with video/audio metadata, basic EXIF and uncompressed ComfyUI PNG metadata.
- Independent background radio, gallery file operations and resource-management improvements.

### Additional shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+G / Alt+G | Gallery |
| Ctrl+Enter | Properties |
| Ctrl+Shift+F | Recursive search |
| Ctrl+F | Current-folder filter |
| Ctrl+Shift+J | File operations queue |
| gg | Scroll to top in supported views |

FFmpeg and FFprobe on PATH are optional for video scrubbing and extended media inspection. Recursive search is not indexed and is capped at 5000 results. ZIP cancellation is supported; ZIP pause is not. Copy ETA is for the current file. Long-duration resource retention testing is deferred; short idle and active-use checks were completed on the developer's PC.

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
