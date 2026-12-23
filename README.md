<div align="center">

<img src="docs/logo.png" width="110" alt="Rusted logo">

# Rusted

**A lightweight, macOS-style desktop and app suite for Windows 11.**<br>
Written in Rust with Win32 and Direct2D. No WebView, no Electron, one small `rusted.exe`.

[![Download](https://img.shields.io/github/v/release/Azzztar/rusted?style=for-the-badge&label=Download%20for%20Windows&color=0a84ff)](https://github.com/Azzztar/rusted/releases/latest/download/RustedSetup.exe)

![Windows 11](https://img.shields.io/badge/Windows-11-0078d4)
![Rust](https://img.shields.io/badge/Rust-2021-b7410e)

<a href="https://github.com/Azzztar/rusted/releases/download/v1.8.0/RustedDemo.mp4"><img src="docs/demo.webp" width="820" alt="Rusted demo: Dock, Search, Files, System Settings, Security, themes, on-screen keyboard and screen clock"></a>

[Download the full-quality video](https://github.com/Azzztar/rusted/releases/download/v1.8.0/RustedDemo.mp4)

</div>

## Download

1. Download **[RustedSetup.exe](https://github.com/Azzztar/rusted/releases/latest/download/RustedSetup.exe)** (always the latest version), or pick another one on the [Releases page](https://github.com/Azzztar/rusted/releases).
2. Run it. It installs for your account only and needs no administrator rights.
3. Rusted starts, and starts again each time you sign in. You can turn that off in Rusted Settings.

> [!NOTE]
> The installer is not code-signed yet, so Windows SmartScreen may show a warning.

### Updates

From version 1.4.0, Rusted looks for new versions here on GitHub once a day and installs them by itself while the computer is not in use. Each download is checked against the SHA-256 published with the release. In **Rusted Settings > Updates** you can switch to notifications only, change how often it checks, or turn it off.

### Uninstall

To remove Rusted, uninstall it like any other app. The uninstaller restores what Rusted changed.

## What you get

| | |
| --- | --- |
| **Menu bar** | Active app and its icon, tray icons, Wi-Fi, sound, battery, clock, Control Center and notifications |
| **Dock** | Magnification, auto-hide, pinned and open apps, many styles and sizes |
| **Search** | Press the Windows key to find apps, run commands, or sleep, restart and shut down |
| **Window tools** | Alt+Tab switcher, Task View, window layouts, clipboard history and an emoji panel |
| **Animations** | Windows flow into the Dock, slide aside for Show Desktop and fly into Task View; each animation can be turned off |
| **Mouse pointers** | 14 choices, including macOS-style, Neon, Gold, Pixel and your own colors |
| **System Settings** | Display, sound, Bluetooth, power, VPN, default apps, language, permissions and more on Rusted's own pages |
| **Security and updates** | Scans, threat history and the firewall of Microsoft Defender, and Windows updates installed from Rusted |
| **Screen clock** | A large clock over your wallpaper when the PC is not used; off until you turn it on under Lock Screen |
| **28 apps** | Replacements for the everyday apps and tools built into Windows |

## Screenshots

<div align="center">

<img src="docs/settings.png" width="760" alt="Rusted Settings, Appearance page">

<img src="docs/system.png" width="760" alt="System Settings in the light theme">

<img src="docs/animation.png" width="49%" alt="Animation settings"> <img src="docs/pointer.png" width="49%" alt="Pointer settings">

<img src="docs/files.png" width="49%" alt="Files"> <img src="docs/control.png" width="49%" alt="Control Panel">

<img src="docs/search.png" width="620" alt="Search with Sleep, Restart and Shut Down buttons">

<img src="docs/paint.png" width="66%" alt="Paint"> <img src="docs/calculator.png" width="26%" alt="Calculator">

<img src="docs/clock.png" width="720" alt="Clock with two running timers">

</div>

## Performance

Measured on one laptop (AMD Ryzen 5 6600H, 13.7 GB of usable memory, Windows 11 Pro build 26300) with Rusted 1.5.0. Lower is better.

### Opening an app

| App | Windows app opens in | Rusted app opens in | Windows app memory | Rusted app memory |
| --- | ---: | ---: | ---: | ---: |
| Calculator | 425 ms | **59 ms** | 31 MB | **8 MB** |
| Paint | 301 ms | **58 ms** | 78 MB | **26 MB** |
| Settings / System Settings | 412 ms | **57 ms** | 45 MB | **17 MB** |
| File Explorer / Files | 633 ms | **63 ms** | 95 MB | **22 MB** |
| Notepad / Notes | 276 ms | **77 ms** | 72 MB | **11 MB** |

### At idle

| | Without Rusted | With Rusted |
| --- | ---: | ---: |
| Memory in use, whole computer | 8,156 MB | 8,150 MB |
| Rusted itself | none | 34 MB, about 0.1% CPU |

At idle Rusted does not free memory: Explorer keeps running behind it, so Rusted adds its own 34 MB. The totals differ by less than what other open apps change by themselves. Shell mode, where Explorer is closed, was not measured.

<details>
<summary><b>How it was measured</b></summary>

- The Windows apps were measured with Rusted closed, the Rusted apps with Rusted running.
- Time: from the launch until the app's window is on screen, not until all its content has loaded. Median of 4 launches for Windows and 8 for Rusted, including the slower first one.
- Memory: private working set of the app's own process, 2 seconds after its window appears. For File Explorer it is the increase in `explorer.exe`.
- Idle: 20 seconds without input, with the same other apps open. Memory is the median of 10 readings; Rusted's CPU is its share of all cores.
- The idle table uses the run with Rusted made before the Windows apps were opened. A second run with Rusted, made after them, showed 8,531 MB in use: `explorer.exe` had grown from 66 MB to 273 MB after the File Explorer launches. Rusted itself used 34 MB in both runs.
- Results on other computers will differ.

</details>

### Minimizing a window

Version 1.6.1 draws the Genie effect on the graphics card. Measured on the same laptop at 60 Hz while plugged in, for one window going into the Dock:

| | 1.6.0 | 1.6.1 |
| --- | ---: | ---: |
| Late screen frames | 12 of 59 | **0 to 2 of about 66** |
| Longest gap between frames | 44.9 ms | **18.4 to 24.9 ms** |

After a window is minimized, Rusted uses about 40 MB more memory for about a minute while it keeps the graphics card ready.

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

- **Appearance:** theme (Dark, Light, Midnight, Graphite, Auto), accent and switch colors, font, text size and corner roundness.
- **Animation:** one switch for everything, speed, the minimize effect (Genie, Scale, Windows or None) and a switch for each animation.
- **Pointer:** style and size of the mouse pointer, for every program while Rusted runs.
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
| `rusted.exe settings [page]` | Rusted Settings (pages: general, appearance, animation, pointer, menubar, dock, search, desktop, defaultapps, files, notes, photos, calculator, updates, about) |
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
| `rusted.exe security` | Windows Security |
| `rusted.exe tasks` / `sysinfo` / `recovery` | Task Scheduler, System Information, System Configuration |
| `rusted.exe magnifier` / `keyboard` | Magnifier, On-Screen Keyboard |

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

The compiled shaders are included. After changing `assets/shaders/genie.hlsl`, run `python assets/shaders/build.py`.

Building needs Rust with the MSVC toolchain; the installer needs [NSIS](https://nsis.sourceforge.io).

The installer (`dist\RustedSetup-<version>.exe`) installs per user in `%LOCALAPPDATA%\Programs\Rusted`, replaces the earlier "Rupa" build, and its uninstaller restores everything Rusted changed.
