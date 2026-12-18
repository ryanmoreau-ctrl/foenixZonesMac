# foenixZonesMac

Zone-based window snapping for macOS, written in Rust. A native macOS port of foenixZones (FI-0014, Linux/X11),
which brings the PowerToys FancyZones workflow to the Mac. It runs as a menu-bar app.

## Install

```bash
make install     # builds foenixZones.app and copies it to /Applications
open /Applications/foenixZones.app
```

On first launch macOS asks for **Accessibility** access (System Settings → Privacy & Security → Accessibility).
Turn it on for foenixZones. If it does not appear, add the app with **+**. The app starts working within a couple of
seconds, without a restart. Enable *Start foenixZones when you log in* in the settings to start it at login.

### Installers for other Macs

`make installers` builds two installers in `dist/`:

* `foenixZones-<version>.dmg`: drag the app onto the Applications link
* `foenixZones-<version>.pkg`: a standard macOS Installer package that installs to /Applications

The app is a **self-contained native binary** linking only Apple system frameworks, so it runs on any Mac with
**macOS 11 Big Sur or later** with nothing else installed. (macOS 11 is the floor because the app uses SF Symbols and
window subtitles.)

When both `aarch64-apple-darwin` and `x86_64-apple-darwin` Rust targets are installed (e.g. via
`rustup target add aarch64-apple-darwin x86_64-apple-darwin`), `make app` and `make installers` automatically produce
a **universal (Apple Silicon + Intel)** binary; set `UNIVERSAL=1` to require both targets. The build stages the bundle
in `$TMPDIR/foenixzones-build` because Dropbox/iCloud folders add file attributes that break code signing.

Signing: without a Developer ID the app is ad-hoc signed, and other Macs show a Gatekeeper warning on first open
(right-click → Open, or System Settings → Privacy & Security → Open Anyway). For warning-free distribution:

```bash
SIGN_IDENTITY="Developer ID Application: Name (TEAMID)" \
INSTALLER_IDENTITY="Developer ID Installer: Name (TEAMID)" \
NOTARY_PROFILE=foenix make installers   # profile from: xcrun notarytool store-credentials foenix ...
```

Run from source without building a bundle: `make run`, `make editor`, `make settings`.
When run from a terminal, the terminal app needs the Accessibility permission instead.

Requirements: macOS 11 or later. Building from source needs Rust (`cargo`) and Xcode command line tools.

## Using it

| Action | How |
|---|---|
| Snap a window | Drag it by its title bar while holding **Shift**, drop on a zone |
| Snap across several zones | Hold **Control** as well while dragging (or middle-click if enabled) |
| Switch layout while dragging | Press the layout's number key |
| Toggle zones without Shift | Right-click while dragging (setting: non-primary mouse button) |
| Open the layout editor | **⌃⌥⌘`** (configurable), menu-bar icon |
| Quick layout switch | **⌃⌥⌘0…9** (assign numbers to custom layouts in the editor) |
| Move window to next/previous zone | **⌃⌥← / ⌃⌥→** (enable *Keyboard snapping*) |
| Move by relative position | **⌃⌥ + arrows** (with "Relative position" selected) |
| Fill the screen / restore / minimize | **⌃⌥↑ / ⌃⌥↓** (zone-index mode) |
| Extend window across zones | **⌃⌥⌘ + arrows** |
| Cycle windows sharing a zone | **⌃⌥Page Up / ⌃⌥Page Down** (fn+↑/↓ on a laptop keyboard) |

The zone editors: **Esc** cancels, **Return** or **⌘S** saves. In the canvas editor **⌘+arrows** resize the
selected zone; the Linux build used Ctrl here, but on macOS ⌃+arrows switch Spaces.

## What differs from the Linux version

* **Native macOS Rust implementation** using `objc2` bindings to the Accessibility API (move/resize), a Quartz event
  tap (drag tracking and global hotkeys), AppKit overlays, and a menu-bar item. The editor and settings are native
  AppKit windows. The layout geometry and config/JSON format are unchanged.
* **Default shortcuts** use ⌃⌥ / ⌃⌥⌘ because ⌘+arrows are text-navigation keys on macOS. The *Activation key*
  setting adds **Command**. *Option* is the Linux "Alt".
* **Workspaces → Spaces.** Layouts are per display *and* per Mission Control Space. Macs have no public API for
  Spaces, so this uses the same private CoreGraphics calls as yabai/Amethyst (loaded dynamically via `dlopen`/`dlsym`)
  and falls back to a single layout per display if they fail.
* **macOS tiling.** While running, foenixZones turns off macOS 15's "drag windows to screen edges to tile" (restored
  on quit; setting under *Window behavior*). If the app is killed ungracefully, run
  `cargo run -- --restore-macos` (or `/Applications/foenixZones.app/Contents/MacOS/foenixZones --restore-macos`).
* **Removed (no macOS equivalent):** making the dragged window transparent (other apps' windows can't be made
  transparent), hiding Shift from GNOME, and GNOME shortcut conflict detection.
* **Zone memory is per session.** X11 kept zone assignments as window properties; on macOS they are kept in memory, so
  a restart of foenixZones forgets which windows are snapped. *Move newly created windows to their last known zone*
  (saved to disk) still works across restarts.
* Configuration lives in `~/Library/Application Support/foenixZones/` (override with `FOENIXZONES_CONFIG_DIR`). You can
  copy `custom-layouts.json` from a Linux machine, or use *Import* in the editor.

## Development

```bash
make test      # unit tests for layouts, config, and keys
make run       # run the daemon with debug logging
make editor    # launch the layout editor
make settings  # launch the settings window
```

Layout: `src/layouts.rs` (geometry), `src/config.rs` (JSON storage), `src/daemon.rs` (drag/keyboard logic),
`src/wm.rs` (Accessibility API), `src/input_monitor.rs` (event tap + hotkeys), `src/monitors.rs`, `src/spaces.rs`,
`src/overlay.rs`, `src/draw.rs` (CoreGraphics drawing), `src/ui.rs` (AppKit helpers), `src/editor/`,
`src/settings_window.rs`, `src/macos.rs` (tiling, login item), `xtask/src/main.rs` (app bundle, DMG & PKG bundler).
