# What is different from the original

GlassTopBar is a modified version of [Rustamic (Dynamic Rust)](https://github.com/AndrewQng/DynamicRust) by AndrewNg (AndrewQng), under GPL-3.0-only. It starts from v1.6.1 (commit `86d4586`, 8 December 2026) and was changed between 8 and 30 December 2026. Later versions of the original are not included.

The original commits are still in the history of this repository, so `git diff 86d4586` shows every line that changed.

## 1.3.8, 30 December 2026

New:

- The app tells you when there is a newer version: a pill in the accent colour on the bar. Clicking it shows the version and its size, with buttons to update, skip this version or be told again later. Like the others, the pill can be dragged to another place.
- **Update now** downloads the new version from GitHub, compares its SHA-256 with the one GitHub gives, puts it in place of the old one and opens it. Your settings are not touched. If the new version does not start, the old one comes back.
- Settings → General → Check for Updates turns this off, or checks at once. Nothing is downloaded until you click.

Versions up to 1.3.7 can't do this yet, so they have to be replaced by hand once more.

Changed:

- The folder next to the app is now called `GlassTopBar-data` instead of `data`, so that it is not mixed up with that of another app in the same place. Your settings, reminders and saved lyrics move there at the first start. Files of other apps in `data` are left alone, and `data` is removed only if nothing is left in it.
- Built from source, the program is now `glasstopbar.exe` instead of `dynamic-rust.exe`. The downloads keep their name.

## 1.3.7, 30 December 2026

Fixed:

- The bar could stay hidden while the app was running, since 1.3.4: Windows does not let it go right below an always-on-top window of a program run as administrator, such as a frame rate overlay. The bar goes above that window then.

## 1.3.6, 28 December 2026

New:

- A spare copy of the settings, looks and reminders is kept in `%APPDATA%\GlassTopBar`, written each time one of them changes. If the `data` folder is lost, the app starts again from it. To start over, delete both.

Fixed:

- Zalo's own message popup no longer flashes up before the bar shows the message.
- When many Zalo messages came quickly, the last popup could stay on screen: it gets wider with every message, and the bar no longer knew it. The width does not matter any more.
- An incoming Zalo call keeps its own popup, with its buttons.
- While Zalo is busy, for example as its window opens, its popup stays out of sight and the tray icons no longer wait for it.
- If the computer goes off while the bar has Windows' banners off, and the bar's notifications are then turned off, Windows' banners come back at the next start.

## 1.3.5, 27 December 2026

Changed:

- The app no longer needs the Visual C++ runtime (`VCRUNTIME140.dll`), so it also starts on a freshly installed Windows.
- If the window or the graphics can't be set up, a message says so. Before, the app closed without a word.

Fixed:

- The bar stays in sight while Windows peeks at one window and hides the others, for example from a preview on the taskbar.
- The bar no longer comes up over click-through overlays that lie on top, such as an app that draws its own cursor.

## 1.3.4, 27 December 2026

Changed:

- The bar stays below the windows that have to cover it: the Snipping Tool's capture screen, Kaspersky's windows and alerts, the Magnifier, the On-Screen Keyboard, Task Manager when it is set to always on top, and the PowerToys capture and measuring tools. It still stays above everything else.
- Windows of its companion dock app are left alone: they no longer count as the active window, as a full-screen app or as a tray panel to move under the pointer.

Fixed:

- With another app that also shows the tray icons, such as a dock, the two no longer push each other out of first place over and over. GlassTopBar only goes above Windows' own taskbar, and passes on what it receives to the next one.

## 1.3.3, 25 December 2026

Changed:

- Opening and closing a popup takes less work from the graphics card in every frame, with the same look: the shadow under the glass and the light along its top are no longer painted where they can't be seen or can be done in one pass, and the blur behind the soft blocks keeps its curves instead of cutting a new outline each frame.
- When a pill changes while a popup is moving, only that pill's own part of the bar is repainted, and only for as long as needed.

## 1.3.2, 23 December 2026

Changed:

- The camera and microphone popup is smaller: one row per device, with its icon and the apps using it, and no heading.
- Popups open more steadily while another app keeps the graphics card busy, such as a video or its hover preview.
- Less work for the graphics card: the frame rate follows the one chosen in Settings more closely, a second blur behind the bar is gone, and an opening popup repaints only its own part of the bar.
- While a full-screen app covers the bar, or it is hidden from the tray menu, it stops drawing.
- A long song title in the bar stands still while the music is paused.

Fixed:

- In the music popup, Previous, Play and Next stay in place when the song changes. Before, the lyric box went away and came back, so a quick second click on Next could land on the sound device list.
- The music popup no longer stops for a moment while it opens to ask Windows for the sound devices.
- Closing a menu in another app no longer wakes the bar.

## 1.3.1, 20 December 2026

Fixed:

- A reminder in the calendar lights up, with its delete button, as soon as the pointer is on it. Before, it often stayed unlit.

## 1.3.0, 20 December 2026

New:

- Each pill with a popup (date, RAM/CPU/GPU, Wi-Fi, Bluetooth, keyboard, Recycle Bin, tray, camera and microphone dots) has its own Hover / Click button in Settings, beside its switch. Every pill opens on hover by default. With Hover to Auto-Open off, every popup opens on a click and the buttons are dimmed.
- Right-clicking the RAM, CPU or GPU pill opens Task Manager.

Changed:

- In the block looks, with the music pill in the middle block, the block itself grows into the music popup and shrinks back into the bar, with no second block left under it.
- The volume, brightness and Caps Lock / Num Lock notices sit inside the bar and follow Bar Size. In the block looks, the middle block widens to fit them.
- The scrolling song title in the bar redraws 30 times a second instead of 60, for less GPU use.
- Settings saved by an older version are kept. A setting that can no longer be read goes back to its default, the others stay, and a copy of the old file is kept next to it.

Fixed:

- The app could close when a long lyric line had to be shrunk below the smallest text size.

## 1.2.0, 18 December 2026

New:

- Four looks for the bar: one long bar, separate blocks, blocks flush with the screen edges, and flush blocks with soft curves.
- Bar Size scales the whole bar, its pills, icons and text, from 80% to 110%. The bar changes while you drag; the windows below move once, when you let go.
- Every pill can be dragged to another place or another side in Settings, the music pill included. RAM, CPU and GPU, the camera and microphone dots and the window title are now pills of their own.
- Pointing at the very top edge of the screen opens a pill's popup, like pointing at the pill.
- The camera and microphone dots open a popup with the device in use and the apps using it.

Changed:

- The music block is as wide as each song needs and slides to its new width when the song changes.
- A long lyric line stays inside the bar: it is put on two lines with smaller text, and only a very long one ends in "…".

Fixed:

- On some PCs, and after Explorer restarted, other windows could slide under the bar.

Removed:

- The floating island and its settings (position, lock, hide at the top edge, snapping). The island always sits in the bar.

## 1.1.1, 16 December 2026

New:

- With no music playing, the island shows a note, a resting wave and "Nothing playing", so you can tell where it is and open it.
- The calendar lists every reminder under its day, and the list scrolls.

Changed:

- The list of audio devices in the music popup stays open or closed, the way you left it.
- A reminder that is over is dimmed until the end of the day and gone the next. One that came due while the PC was off stays until you delete it.
- Resting on another pill switches to its popup sooner.
- An open popup is redrawn only when something in it changes, not with every step of the music bars.
- The calendar's example shows that dates are day/month (`meeting 3pm 25/12`).
- Island Scale changes the size of the popups only. The bar keeps its height.
- Long window titles are cut shorter, and narrow screens leave out the less important pills, so the island always has room.
- The README has pictures of every feature. The original's changelog is now linked to instead of copied.

Fixed:

- The island could be too small to point at, or too large for the bar, at some screen sizes and scales.

Removed:

- The Linux and macOS code. This version is for Windows only; the original has builds for both.

## 1.1.0, 16 December 2026

New:

- Every colour can be picked from a colour plane, next to the ready-made dots and the hue strip.
- The app can use any font installed on the PC, picked from a searchable list.
- Text has a third style, a soft glow. When the text and the glass are nearly the same colour, the text turns paler and gets the glow so it stays readable.

Changed:

- Text boxes in Settings work like normal ones: cursor, selection, arrow keys, copy and paste. Colours can be pasted as a hex code, `rgb()` or `hsl()`.
- The Vietnamese texts were rewritten to be shorter and clearer.

## 1.0.0, 16 December 2026

New:

- The island can stretch into a bar across the top of the screen, and other windows stay below it.
- Widgets on the bar: the window in front, RAM / CPU / GPU with a System Monitor, tray apps, Bluetooth, Wi-Fi, battery, date, clock with seconds, keyboard language and Recycle Bin. They can be reordered.
- A calendar with reminders typed in English or Vietnamese.
- Shut down and restart buttons that ask for a second click.
- Clicking a notification opens it the way Windows does. Zalo messages show on the island, and Windows' own banners are off while the island shows them.
- Navy, pink, silver and custom glass colours, and a setting for how much the album cover tints the glass.
- Looks can be saved and shared as a code.
- Covers are looked up online when Spotify doesn't send one.
- Media apps can be hidden from the island.

Changed:

- The settings panel was rebuilt.
- Drawing, frame pacing and memory use were reworked for the bar.
- Lyrics matching was adjusted.
- Settings live in a `data` folder next to the app.
- Start with Windows uses a Task Scheduler task.
- The RAM, CPU and GPU widget is on by default like the others.
- The app has its own name and icon, and uses that name when it asks the lyrics services for a song.

Removed:

- The Microsoft Store, macOS and Linux packaging of the original.
