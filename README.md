# Rusted

A lightweight macOS-style desktop and app suite for Windows, written in Rust (Win32 + Direct2D, no WebView). Everything ships as a single `rusted.exe`.

## Commands

| Command | Opens |
| --- | --- |
| `rusted.exe` | The shell: menu bar, Dock, Search (Alt+Space) and, in shell mode, the desktop |
| `rusted.exe settings [page]` | Rusted Settings (pages: general, appearance, menubar, dock, search, desktop, defaultapps, files, notes, photos, calculator, about) |
| `rusted.exe files [folder]` | Files, the File Explorer replacement |
| `rusted.exe notes [file]` | Notes, the Notepad replacement |
| `rusted.exe photos [file]` | Photos, the image viewer |
| `rusted.exe calculator` | Calculator |
| `rusted.exe tweaks` | Windows Tweaks: privacy, services, built-in apps and startup apps |
| `rusted.exe system` | System Settings |
| `rusted.exe control` | Control Panel |
| `rusted.exe taskmgr` | Task Manager |
| `rusted.exe devices` | Device Manager |
| `rusted.exe media [file]` | Media Player |
| `rusted.exe screenshot [full\|window]` | Screenshot |
| `rusted.exe clock` | World clock, alarms, timers and stopwatch |
| `rusted.exe paint [file]` | Paint |
| `rusted.exe stickies` | Sticky Notes |
| `rusted.exe recorder` | Sound Recorder |
| `rusted.exe camera` | Camera |
| `rusted.exe terminal [folder]` | Terminal with tabs |
| `rusted.exe services` / `events` / `registry` / `disks` | Services, Event Viewer, Registry Editor, Disk Management |

## Customization

All settings live in Rusted Settings and are stored in `%APPDATA%\Rusted\settings.ini` (Dock contents in `dock.txt`). Changes apply immediately to every open Rusted window.

- **Appearance:** theme (Dark, Light, Midnight, Graphite, Auto), accent and switch colors, font, text size, corner roundness and animation speed.
- **Menu bar:** visibility, height, opacity, style, floating mode, logo, status items and clock format.
- **Dock:** position (bottom, left or right), icon size, magnification, auto-hide, background style and opacity, corner radius, spacing, edge distance, indicators, labels, open apps, Launchpad, Recycle Bin and the pinned apps.
- **Search:** width, number of results, position, screen dimming and the Run row.
- **Desktop:** Windows wallpaper, a picture, a solid color or an accent gradient, with fit options.
- **Apps:** options for Files, Notes, Photos and Calculator.

## Windows integration

- The Windows taskbar is hidden while the Dock is shown and restored when Rusted closes.
- **Vane:** while Rusted runs, Vane closes its own Dock and leaves the taskbar alone; the Vane notch keeps working.
- **File Explorer:** folders, drives, Win+E and the File Explorer shortcut open Rusted Files. The Recycle Bin and ZIP files open in Files too.
- **Built-in apps** (Notepad, Calculator, Photos, Paint, Snipping Tool, Terminal and more): while Rusted runs, these apps are replaced by the Rusted apps as they start (Notepad's file is passed along).
- **Notifications and panels:** Rusted shows its own notification banners, Search, Control Center and notification list; the Windows ones stay closed. Everything is given back when Rusted closes.
- Notes and Photos appear in "Open with", and Rusted is listed in Windows Default apps.

## Shell mode

- `rusted.exe --shell`: closes Explorer and runs Rusted as the shell until you choose Return to Explorer.
- `rusted.exe --install-shell` / `--remove-shell`: use Rusted as this account's shell at sign-in, or go back to Explorer. Also available in Rusted Settings > General.

Emergency: Ctrl+Alt+Shift+E closes Rusted and starts Explorer again. If Rusted stops responding, press Ctrl+Shift+Esc > Run new task > `explorer.exe`.

## Build

```
cargo build --release
mkdir dist
copy target\release\rusted.exe dist\
makensis assets\installer.nsi
```

Building needs Rust with the MSVC toolchain; the installer needs [NSIS](https://nsis.sourceforge.io).

The installer (`dist\RustedSetup-<version>.exe`) installs per user in `%LOCALAPPDATA%\Programs\Rusted`, replaces the earlier "Rupa" build, and its uninstaller restores everything Rusted changed.
