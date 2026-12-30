# Privacy Policy: GlassTopBar

_Last updated: December 30, 2026_

GlassTopBar ("the app") is a Windows desktop utility that shows a glass bar and a Dynamic Island–style overlay with media playback, optional live synced lyrics, volume, clock and system information. It is a modified version of [Rustamic (Dynamic Rust)](https://github.com/AndrewQng/DynamicRust) and is not run by its author.

## Data collection
**The app does not collect, store, sell or share any personal data.**

- No account, sign-in or registration.
- No analytics, telemetry, advertising or crash-reporting SDKs.
- No cookies, device identifiers, or tracking headers.

## Optional Live Synced Lyrics lookup
When **Live Synced Lyrics** is enabled (you can turn it off at any time in **Settings → Music**; with **Find Missing Covers** and **Check for Updates** off as well, the app works 100% offline), the app sends read-only HTTPS requests to public lyrics databases ([LRCLIB](https://lrclib.net) and NetEase Cloud Music fallback) containing **only** the currently playing track's title, artist, album name, and duration so it can display time-synced lyrics. For YouTube / YouTube Music Official MVs, the app also performs a privacy-preserving k-anonymity lookup against [SponsorBlock](https://sponsor.ajay.app) sending **only** the first 4 hex characters of the SHA-256 hash of the video ID so non-music MV intros stay in sync. No personal data, user identifiers, cookies, or browsing history are sent, and cached lyric files are stored only locally inside the app's own cache folder. Live Synced Lyrics is disabled for Apple Music.

## Optional cover lookup
When **Find Missing Covers** is enabled (you can turn it off in **Settings → Music**) and Spotify provides no cover for a song, the app searches NetEase Cloud Music, then the Apple iTunes catalogue, for it, sending **only** the title and artist, and downloads the picture. It is kept in memory only.

## Optional update check
When **Check for Updates** is enabled (you can turn it off in **Settings → General**), the app asks GitHub (`api.github.com`) for the newest version of GlassTopBar shortly after it starts and then once a day. The request says nothing about you or your computer; like any website, GitHub sees your IP address. The new version is downloaded from GitHub only when you click **Update now**.

## Information processed locally
To provide its features, the app reads the following on your device only. None of it ever leaves your computer:

| Information | Purpose |
|---|---|
| Currently playing media (title, artist, album art, playback position) via Windows Media Session (SMTC) | Show the "Now Playing" view and control playback |
| System volume level, mute state, and active audio output device names (CoreAudio) | Volume HUD, volume slider, and 1-click speaker/headphone output switching |
| Windows Toast notifications & unread social browser tab titles (Instagram, Facebook, Threads, Messenger, Zalo) | Show temporary Dynamic Island notification banners (kept in memory only while displayed, never saved or logged) |
| Camera & Microphone active status flags (`CapabilityAccessManager` / WASAPI capture session state) | Show optional green/orange privacy dots (the app **never** accesses camera video or microphone audio) |
| Foreground window bounds (same monitor) | Optional Fullscreen Auto-Hide during fullscreen games & videos |
| CPU / RAM usage, battery status, display refresh rate | Optional telemetry shown inside the Island |
| Title and icon of the window in front, tray icons, running apps' CPU / memory use, keyboard layouts, Recycle Bin item count | The bar's widgets and their popups |
| Wi-Fi networks in range and connected Bluetooth devices | The Wi-Fi and Bluetooth popups. A Wi-Fi password you type goes only to Windows, which saves it with the network |
| Visible browser window titles (only when no media session exists) | Fall back to detecting a playing YouTube tab |

Apart from what is listed under "Kept on your computer", this information is held in memory only while the app runs and is discarded when it closes.

## Kept on your computer
The app has one data folder: `GlassTopBar-data` next to the app (`data` up to version 1.3.7), or `%APPDATA%\GlassTopBar` when that folder can't be written. It holds your settings, reminders, saved lyrics of songs you played, and a record of the Windows notification banners the app turned off, so it can turn them back on. Delete the folder at any time after quitting the app.

## Children
The app does not knowingly collect any information from anyone, including children under 13.

## Changes
If this policy changes, the updated version will be published at this same address.

## Contact
Questions: open an issue in the GlassTopBar repository.
