# GlassTopBar

GlassTopBar puts a glass bar across the top of your Windows screen, with a small music island in the middle. It is a single portable `.exe` of about 2 MB, written in Rust, and is available in English, Vietnamese and Chinese.

![The bar with Settings and the calendar open](docs/screenshot.png)

This is an unofficial, modified version of [Rustamic (Dynamic Rust)](https://github.com/AndrewQng/DynamicRust) by AndrewNg (AndrewQng). It started from v1.6.1 of that project, and its author does not make or support this one. For the original app, see [its repository](https://github.com/AndrewQng/DynamicRust). The differences are listed in [CHANGES.md](CHANGES.md).

## Features

The left side of the bar shows the window you are in and how much RAM, CPU and GPU is in use. The right side has your tray apps, Bluetooth, Wi-Fi, battery, date, clock, keyboard language and the Recycle Bin. Hover or click a pill to open it, and drag the pills in Settings if you want them in another order. The date opens a calendar where you can type reminders in plain words, like `meeting 3pm` or `họp nhóm 8h sáng mai`.

The island in the middle shows the song that is playing, with controls, a visualizer and synced lyrics. It works with Spotify, YouTube, Apple Music and most other players that Windows knows about. Notifications show up there too, and clicking one opens it. It also has a volume popup, a focus timer and a shelf where you can drop files for later.

There are eight glass styles, and one of them can be any colour you like. You can also pick the text colour, the accent colour and any font installed on your PC. If the text ends up close to the colour of the glass, the app adjusts it so you can still read it. Looks can be saved and shared as a short code.

All widgets are on when you first run the app. To turn off the ones you don't need, open Settings with the gear on the island.

## Download

Get the `.exe` from [Releases](../../releases/latest), put it in its own folder and run it. There is no installer. Settings are kept in a `data` folder next to the app, so you can move the folder and keep everything.

The file is not signed, so Windows SmartScreen or your antivirus may show a warning. You can also build the app yourself from the source code.

If you already use the original Rustamic, close it first, because only one of the two can run at a time. To quit GlassTopBar, right-click its tray icon and choose Quit.

## What the app changes on your PC

While notifications are shown on the island, the app turns off Windows' own notification banners so you don't see every message twice. It does this by editing the notification settings of your Windows account and restarting the Windows notification service for a moment. The banners come back when you quit the app or turn its notifications off. A second small `dynamic-rust.exe` process stays open to put them back if the app ever crashes, so it is normal to see two of them in Task Manager.

The app only goes online to look up lyrics and missing album covers. You can turn both off in Settings. [PRIVACY.md](PRIVACY.md) has the details.

## Building it

You need Windows 10 or 11 (x64), stable [Rust](https://rustup.rs/) and the Visual Studio C++ build tools.

```powershell
cargo test
cargo build --release
```

The app ends up in `target/release/dynamic-rust.exe`. The Linux and macOS code from the original project is still in the source, but this version has not been built or tested on either of them.

## License and credits

GlassTopBar is built on [Rustamic (Dynamic Rust)](https://github.com/AndrewQng/DynamicRust), copyright © 2026 AndrewNg (AndrewQng). Thanks also to everyone named in the [original changelog](CHANGELOG.md).

GlassTopBar uses the same license as the original, [GPL-3.0-only](LICENSE). If you share it or build on it, keep the [LICENSE](LICENSE) and [NOTICE](NOTICE) files, credit the original author, say what you changed and publish your source code under the same license. The names Rustamic and Dynamic Rust belong to the original project.

The fonts Inter and Plus Jakarta Sans come with their own [license files](fonts).
