<div align="center">

<img src="icons/icon.png" alt="" width="84">

# GlassTopBar

**A glass top bar for Windows, with your music in the middle of it.**

[![Release](https://img.shields.io/github/v/release/John1z212/GlassTopBar?label=release&color=38bdf8)](../../releases/latest)
![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-a78bfa)
[![GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-f472b6)](LICENSE)

[Download](#download) · [Features](#features) · [Performance](#performance) · [Compared with the original](#compared-with-the-original) · [FAQ](#faq)

<img src="docs/images/demo.webp" alt="The music popup, the calendar and the System Monitor opening from the bar" width="100%">

</div>

GlassTopBar is one portable `.exe` of about 2 MB. It runs along the top of your screen and shows what you would otherwise dig out of the taskbar: what is playing, how busy the PC is, Wi-Fi, Bluetooth, battery, the date and your notifications. Point at a pill and it opens. Your other windows stay below the bar, so it never covers them.

It is an unofficial, modified version of [Rustamic (Dynamic Rust)](https://github.com/AndrewQng/DynamicRust) by AndrewNg (AndrewQng), who does not make or support this one.

## Features

### The bar

<img src="docs/images/bar.webp" alt="The left, middle and right part of the bar" width="700">

<sub>One bar, shown here in three pieces: left, middle and right.</sub>

| | What it shows | What opens |
|---|---|---|
| **RAM, CPU, GPU** | Live usage | System Monitor |
| **Active window** | Icon and title of the window in front | |
| **Music island** | Cover and the current lyric line | Player, focus timer, file shelf |
| **Tray** | | The icons Windows hides behind its arrow |
| **Bluetooth** | Number of connected devices | Devices with their battery level, on/off switch |
| **Wi-Fi** | Network name and signal | Networks in range; pick one to connect |
| **Battery** | Charge and charging state | |
| **Date** | In the format you like | Calendar and reminders |
| **Clock** | 12 or 24 hours, with or without seconds | |
| **Keyboard** | Current input language | Your languages, one click to switch |
| **Recycle Bin** | Number of items | Size, open, empty |
| **Update** | Only there when a newer version is out | Update, skip this version, or later |

Every pill can be turned off, and those on the right can be dragged into another order.

<img src="docs/images/settings-order.webp" alt="Dragging pills into another order in Settings" width="560">

<img src="docs/images/popups-1.webp" alt="Wi-Fi, Bluetooth and keyboard language popups" width="100%">
<img src="docs/images/popups-2.webp" alt="Recycle Bin popup, tray popup and a notification" width="100%">

### Music and lyrics

<img src="docs/images/music.webp" alt="The music popup with cover, lyrics, controls, volume and audio devices" width="560">

- Works with Spotify, YouTube, Apple Music, VLC and most players that report to Windows
- Synced lyrics for Spotify and YouTube, on the bar and in the popup, with fade, slide and karaoke transitions
- Timing can be shifted for a single song, and separately for Bluetooth headphones
- Volume and microphone sliders; scroll over the island to change the volume
- Switch speakers, headphones or microphone in one click. The list stays open or closed, the way you left it
- Visualizer that follows the real sound, or a lighter classic one
- Missing Spotify covers are looked up online
- Hide an app you never want to see there, or ignore short clips from social sites

### Calendar and reminders

<img src="docs/images/calendar.webp" alt="The calendar with reminders beside it" width="640">

Type a reminder the way you would say it: `call mum 6pm`, `in 30 min tea`, `meeting 3pm 25/12`. Dates are read as **day/month**, so `18/12` is 18 December. When it is time, the reminder appears on the bar.

Everything you have planned is listed day by day. What is over is gone the next day.

### System Monitor

<img src="docs/images/system-monitor.webp" alt="System Monitor with usage graphs and a list of apps" width="520">

Graphs for CPU, RAM, GPU, disk and network, with the apps that use the most and a button to close them.

### Notifications

Messages slide in at the corner of the bar, and clicking one opens it where it came from. Popups also report volume, brightness, Caps Lock and Bluetooth devices. Small dots tell you when the camera or microphone is in use.

### Focus timer and file shelf

<img src="docs/images/focus-timer.webp" alt="The focus timer" width="49%"> <img src="docs/images/file-shelf.webp" alt="The file shelf holding files" width="49%">

Scroll inside the music popup to reach both. The timer has 5, 15 and 25 minute presets. The shelf holds files while you move between folders: drop them on the island, drag them out wherever you need them.

### Make it yours

<img src="docs/images/glass.webp" alt="The eight glass styles" width="100%">

- Eight glass styles, one of which can be any colour
- The album cover can tint the glass, as much or as little as you want
- Text and accent in any colour, picked from a colour plane or pasted as hex, `rgb()` or `hsl()`
- Any font installed on your PC, from a searchable list
- When text and glass get too close in colour, the text is adjusted so you can still read it
- Save the looks you like, and send one to a friend as a short code

<img src="docs/images/settings-looks.webp" alt="Saved looks in Settings" width="49%"> <img src="docs/images/settings-colours.webp" alt="The colour picker in Settings" width="49%">

### The small things

- Hides itself during fullscreen games and videos
- Can be left out of screen recordings and screen sharing
- Hold Ctrl to click through it
- Lock, restart and shut down from the island; the last two ask for a second click
- Starts with Windows, if you want it to
- Tells you when a newer version is out, and updates itself when you click
- In English, Vietnamese and Chinese

<sub>The pictures were taken from the running app. The song, lyrics, names and networks in them are made-up samples.</sub>

## Performance

A bar is on screen all day, so most of the work in this version went into making it cost as little as possible without making it look cheaper.

| | Music playing, lyrics on | Music paused |
|---|---|---|
| **CPU**, whole processor | about 0.5 % | about 0.1 % |
| **RAM** | about 124 MB | 32 to 54 MB |

<sub>Measured on one 16-thread PC with a 3200×2000, 165 Hz screen. Yours will differ a little.</sub>

What makes the difference:

- **Only what changed is drawn.** When the clock ticks, the pills on the right are redrawn and the rest of the bar is left alone. When nothing changes, nothing is drawn.
- **Each animation gets the frame rate it needs.** The visualizer runs at 24 frames a second, the classic one at 15. Popups open at a higher rate that follows your screen.
- **The window shrinks to the bar.** Windows has to blend everything behind a transparent window, so the window is only as tall as it needs to be. With the whole screen changing behind it, GPU use by the Windows compositor went from 37.5 % to 26.5 %, against 16 % with no bar at all.
- **The blur is done once.** Stacking a second blur on the glass doubled its cost and was hardly visible, so it is gone.
- **Notifications are read when there are some.** Windows' notification store is checked for changes instead of being read over and over.
- **Memory goes back to Windows** when the app is idle.

## Compared with the original

This table compares GlassTopBar with Rustamic v1.6.1, the version it started from. The original has had newer releases since then, so have a look at [its page](https://github.com/AndrewQng/DynamicRust) too.

| | Rustamic v1.6.1 | GlassTopBar |
|---|---|---|
| Layout | Floating island | Full-width bar with the island in it |
| Music, lyrics, visualizer | Yes | Yes |
| Notifications, focus timer, file shelf | Yes | Yes, and clicking a notification opens it |
| Audio output switcher | Yes | Yes, plus microphone and its volume |
| Wi-Fi, tray, keyboard, Recycle Bin | No | Yes |
| Calendar and reminders | No | Yes |
| System Monitor | No | Yes |
| Glass styles | 4 | 8, one in any colour |
| Saved looks | No | Yes, can be shared as a code |
| Settings | In `%APPDATA%` | In a folder next to the app, with a spare in `%APPDATA%` |
| Size | about 1.2 MB | about 2 MB |
| Systems | Windows, macOS, Linux | Windows only |

**On Linux or macOS?** Use [the original](https://github.com/AndrewQng/DynamicRust/releases/latest), which has builds for both. [CHANGES.md](CHANGES.md) has the full list of differences.

## Download

1. Get the `.exe` from the [latest release](../../releases/latest).
2. Put it in a folder of its own, for example `Documents\GlassTopBar`.
3. Run it. There is no installer, and no administrator rights are needed.

You need Windows 10 or 11, 64-bit. If the original Rustamic is running, close it first, because only one of the two can run at a time.

### "Windows protected your PC"

The first time, Windows may show a blue SmartScreen window. It does this for apps without a paid signing certificate that few people have downloaded yet. Click **More info**, then **Run anyway**.

To make sure the file is the one published here, compare its SHA-256 with the one on the release page:

```powershell
Get-FileHash .\GlassTopBar-*.exe
```

You can also [build it yourself](#building-it).

### Your settings

Everything you set is in the `GlassTopBar-data` folder next to the app (`data` up to version 1.3.7, moved by itself): settings, looks, reminders and saved lyrics. Each time you change something, a spare copy of the settings, looks and reminders also goes to `%APPDATA%\GlassTopBar`. If `GlassTopBar-data` is lost, the app starts again from that copy.

- **Update:** click the coloured pill that appears when a newer version is out, then **Update now**. The file name stays as it was, even with the older version number in it. From 1.3.7 or older, quit the app and replace the `.exe` by hand once.
- **Move to another PC:** copy the whole folder.
- **Start over:** quit the app and delete both `GlassTopBar-data` and `%APPDATA%\GlassTopBar`.

If the app's folder can't be written to, `%APPDATA%\GlassTopBar` is used instead.

### Uninstall

1. Turn off **Start with Windows** in Settings if you had it on.
2. Right-click the tray icon and choose **Quit**. This also gives you back Windows' own notification banners.
3. Delete the folder, and `%APPDATA%\GlassTopBar`.

## FAQ

**Why does Task Manager show the app twice?**
While the island shows notifications, the app turns off Windows' own banners so you don't see every message twice. It does this in the notification settings of your Windows account, and restarts the Windows notification service for a moment. The second, tiny process puts the banners back if the app ever crashes.

**I ended both processes or deleted the app, and Windows shows no banners any more.**
Start the app again from the same folder, with its `GlassTopBar-data` folder, and choose **Quit** from the tray icon: that puts the banners back. If that folder is gone, turn on **Show notification banners** for each app in Windows Settings → System → Notifications.

**Does it send anything about me?**
No. There is no account and no tracking. It goes online only to look up lyrics and missing covers and to check for a newer version, and each can be turned off. [PRIVACY.md](PRIVACY.md) has the details.

**The lyrics are a little early or late.**
Settings → Music → Lyric Sync Offset. Bluetooth headphones have their own.

**Something is broken, or I have an idea.**
[Open an issue](../../issues). Your Windows version, screen size and scaling help a lot.

## Building it

You need stable [Rust](https://rustup.rs/) and the Visual Studio C++ build tools.

```powershell
cargo test
cargo build --release
```

The app ends up in `target\release\glasstopbar.exe`.

## License and credits

GlassTopBar is built on [Rustamic (Dynamic Rust)](https://github.com/AndrewQng/DynamicRust), copyright © 2026 AndrewNg (AndrewQng). Thanks to AndrewNg for the original, and to everyone named in [its changelog](https://github.com/AndrewQng/DynamicRust/blob/main/CHANGELOG.md).

It uses the same license, [GPL-3.0-only](LICENSE). If you share it or build on it, keep the [LICENSE](LICENSE) and [NOTICE](NOTICE) files, credit the original author, say what you changed and publish your source code under the same license. The names Rustamic and Dynamic Rust belong to the original project.

The fonts Inter and Plus Jakarta Sans come with their own [license files](fonts).
