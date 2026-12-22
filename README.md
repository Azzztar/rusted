<div align="center">

<img src="docs/logo.png" width="110" alt="Rusted logo">

# Rusted

**A lightweight, macOS-style desktop and app suite for Windows 11.**<br>
Written in Rust with Win32 and Direct2D. No WebView, no Electron, one small `rusted.exe`.

[![Download](https://img.shields.io/badge/Download_for_Windows-1.3.4-0a84ff?style=for-the-badge)](https://github.com/Azzztar/rusted/releases/download/v1.3.4/RustedSetup-1.3.4.exe)

[![Release](https://img.shields.io/github/v/release/Azzztar/rusted?label=release)](https://github.com/Azzztar/rusted/releases/latest)
![Windows 11](https://img.shields.io/badge/Windows-11-0078d4)
![Rust](https://img.shields.io/badge/Rust-2021-b7410e)

<img src="docs/settings.png" width="820" alt="Rusted Settings, Appearance page">

</div>

## Download

1. Download **[RustedSetup-1.3.4.exe](https://github.com/Azzztar/rusted/releases/download/v1.3.4/RustedSetup-1.3.4.exe)** (1.2 MB), or pick a version on the [Releases page](https://github.com/Azzztar/rusted/releases).
2. Run it. It installs for your account only and needs no administrator rights.
3. Rusted starts, and starts again each time you sign in. You can turn that off in Rusted Settings.

> [!NOTE]
> The installer is not code-signed yet, so Windows SmartScreen may show a warning.

To remove Rusted, uninstall it like any other app. The uninstaller restores what Rusted changed.

## What you get

| | |
| --- | --- |
| **Menu bar** | Active app and its icon, tray icons, Wi-Fi, sound, battery, clock, Control Center and notifications |
| **Dock** | Magnification, auto-hide, pinned and open apps, many styles and sizes |
| **Search** | Press the Windows key to find apps, run commands, or sleep, restart and shut down |
| **Window tools** | Alt+Tab switcher, Task View, window layouts, clipboard history and an emoji panel |
| **22 apps** | Replacements for the everyday apps and tools built into Windows |

## Screenshots

<div align="center">

<img src="docs/search.png" width="620" alt="Search with Sleep, Restart and Shut Down buttons">

<img src="docs/paint.png" width="62%" alt="Paint"> <img src="docs/calculator.png" width="26%" alt="Calculator">

<img src="docs/clock.png" width="720" alt="Clock with two running timers">

</div>

## Shortcuts

| Keys | Action |
| --- | --- |
| `Win` or `Alt+Space` | Search |
| `Alt+Tab` / `Win+Tab` | Switch windows / Task View |
| `Win+A` / `Win+N` | Control Center / Notifications |
| `Win+V` / `Win+.` | Clipboard history / Emoji |
| `Win+Z` | Window layouts |
| `Win+Shift+S` or `Print Screen` | Screenshot |
| `Win+E` / `Win+R` | Files / Run |
| `Ctrl+Alt+Shift+E` | Emergency: close Rusted and return to Explorer |

## Customization

All settings live in Rusted Settings and are stored in `%APPDATA%\Rusted\settings.ini` (Dock contents in `dock.txt`). Changes apply immediately to every open Rusted window.

- **Appearance:** theme (Dark, Light, Midnight, Graphite, Auto), accent and switch colors, font, text size, corner roundness and animation speed.
- **Menu bar:** visibility, height, opacity, style, floating mode, logo, status items and clock format.
- **Dock:** position (bottom, left or right), icon size, magnification, auto-hide, background style and opacity, corner radius, spacing, edge distance, indicators, labels, open apps, Launchpad, Recycle Bin and the pinned apps.
- **Search:** width, number of results, position, screen dimming and the Run row.
- **Desktop:** Windows wallpaper, a picture, a solid color or an accent gradient, with fit options.
- **Apps:** options for Files, Notes, Photos and Calculator.

## Works with Windows

- The Windows taskbar is hidden while the Dock is shown and restored when Rusted closes.
- **Vane:** while Rusted runs, Vane closes its own Dock and leaves the taskbar alone; the Vane notch keeps working.
- **File Explorer:** folders, drives, Win+E and the File Explorer shortcut open Rusted Files. The Recycle Bin and ZIP files open in Files too.
- **Built-in apps** (Notepad, Calculator, Photos, Paint, Snipping Tool, Terminal and more): while Rusted runs, these apps are replaced by the Rusted apps as they start (Notepad's file is passed along).
- **Notifications and panels:** Rusted shows its own notification banners, Search, Control Center and notification list; the Windows ones stay closed. Everything is given back when Rusted closes.
- Notes and Photos appear in "Open with", and Rusted is listed in Windows Default apps.

## Apps and commands

Every app is part of the same program. Open them from Search or the Dock, or start them directly:

<details>
<summary><b>Show all commands</b></summary>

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

</details>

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
