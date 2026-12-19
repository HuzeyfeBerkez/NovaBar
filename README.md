# NovaBar (v2.5)

An ultra-lightweight **100% Native Rust + Direct2D / DirectComposition** Dock, Taskbar replacement, Control Center, and Quick Launcher for Windows 10 and Windows 11 (**~14 MB RAM**, **~0.03% idle CPU**, **~1 MB standalone `.exe`**, zero .NET dependencies) featuring 120 FPS animations and GPU directional motion blur.

---

## Download & Installation (No PowerShell or .NET Required)

1. Go to the **[GitHub Releases page](https://github.com/HuzeyfeBerkez/NovaBar/releases/latest)**.
2. Download **`NovaBar-v2.5.0-win-x64.exe`** *(only **~1 MB**, zero external runtimes required — runs directly on any 64-bit Windows 10/11 PC)*.
3. **Right-click** the downloaded `.exe` and select **"Run as administrator"**.
   - *Why run as administrator?* Ensures window focus/minimize, fullscreen detection, and native system tray context menus work seamlessly even with elevated games and apps.
4. **If Windows SmartScreen appears:**
   - Because NovaBar is a new unsigned open-source app, Windows may show *"Windows protected your PC"*.
   - Click **"More info"** → **"Run anyway"**.

---

## Features

- **Liquid Glass & Soft Dark Dock:** Multi-monitor support, translucent glass sheen or matte obsidian-charcoal gradient theme, drag-and-drop icon reordering, and GPU-accelerated directional motion blur.
- **English & Turkish Localization:** Starts in English by default with instant switching between English and Turkish in **Settings → General**.
- **Auto-Hide Bottom Indicator:** Collapses into a slim centered bottom bar when hidden and reveals only when the cursor reaches it, preventing accidental triggers in screen corners.
- **Live Window Previews:** Hovering a running app icon displays real-time DWM window thumbnails with one-click focus and close actions.
- **Floating Media Panel:** Dedicated media panel beside the dock with dynamic album-art ambient glow, minimal live equalizer, and playback progress bar (WinRT SMTC).
- **Quick Search / Spotlight (`Win + Alt + Space`):** Morphs upward from the bottom indicator for instant app launching, live math calculations, and system commands (Bluetooth, Wi-Fi, Dark Mode, Lock, Sleep, Shut Down, Restart). Automatically disabled during fullscreen games.
- **Control Center:** Wi-Fi & Bluetooth toggles, Dark Mode, Keep Awake, Screenshot, Lock, Task Manager, DDC/CI monitor brightness, master volume, media card, and live CPU/RAM usage.
- **Volume Panel & Per-App Mixer:** Individual volume sliders and mute controls for every active app alongside smooth collapsible Output and Input device selectors.
- **Network, Calendar & System Tray (`^`):** Ethernet/Wi-Fi details, interactive calendar with built-in Focus Timer & Stopwatch, and background tray apps with native right-click menus.
- **Genie Window Animation:** Smooth 22-strip GPU sweep animation when minimizing and restoring windows.
- **Per-Monitor Fullscreen Detection & Watchdog:** Automatically hides only on monitors running borderless or exclusive fullscreen games/videos, and automatically restores the native Windows taskbar whenever NovaBar exits.

---

## Keyboard Shortcuts

- **`Win + Alt + Space`** — Quick Search (Spotlight)
- **`Ctrl + Alt + B`** — Show / Hide NovaBar
- **`Ctrl + Alt + N`** — Open NovaBar Settings
- **`Ctrl + Alt + Shift + T`** — Exit NovaBar and restore the Windows taskbar

---

## Build from Source

```powershell
cargo build --release
```

The standalone executable is generated at `target/release/NovaBar.exe`.
