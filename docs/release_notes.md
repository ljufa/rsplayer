# Release Notes

## v6.1.0 (2026-12-27)

### Improvements

#### Loudness normalization no longer boosts tagged songs into clipping

When a file has ReplayGain peak tags, a positive gain is now lowered where needed so that the peak stays within full scale. This applies to gains from file tags and to gains RSPlayer calculates. Files without peak tags get the full gain, as before.

#### Album art background without downloading covers

"Album art background and cover download" is now two settings: "Album art background" and "Download missing covers". With downloads off, your own covers (embedded, or `cover.jpg` and similar in the album folder) can still be shown behind the page. Both keep the state of the old setting after updating.

#### Checking a music folder no longer writes to it

To show "Read/Write" or "Read only" in the settings, RSPlayer created and deleted an empty `.rsplayer_write_test` file in each music folder. It now only asks the system for the permissions. For SMB shares that the NAS itself keeps read-only, the status can say "Read/Write", because the system does not know about the NAS's limit.

### Fixes

#### Library search in Files finds everything

- The search stopped after 100 matching tracks and only then grouped them into folders, so a search matching many albums showed just the first few. The limit now counts results.
- It looked only at folder and file names. It now also searches album, title, artist, composer and performer tags.
- Words can be in any order ("goldberg variations" finds "Variations Goldberg"), and accents do not matter ("hantai" finds "Hantaï"). The artist search ignores accents too.

#### Network shares are mounted when the network is slow to start

The server tried saved shares three times at startup and then gave up, so a share stayed unmounted when the network or the NAS was not ready yet. It now keeps trying in the background until the share is mounted.

#### Shut down and restart from the web page on minimal systems

On minimal installs such as Debian 13 without a desktop, "Shutdown" and "Restart system" did nothing. RSPlayer does not run as root and needs polkit for this, which such systems do not have. The deb package now installs it (`polkitd`), and the rpm package recommends it. If the system still refuses, the web page shows an error instead of staying silent. On an existing install, run `sudo apt install polkitd` and reboot once.

#### ALSA volume control with USB DACs

- With volume control set to ALSA, the settings page showed the device's first mixer as selected, but it was only used after picking another one. Devices with a single mixer, such as many USB DACs, therefore stayed at full volume. The first mixer is now used until you pick another.
- A mixer picked for one device is no longer looked up on other devices.
- Mixers with more than 255 steps or negative values now show a volume from 0 to 100. Their volume could not be set before.

#### Files with R128 gain tags played 5 dB too quiet

`R128_TRACK_GAIN` and `R128_ALBUM_GAIN` tags, mostly found in Opus files, are defined relative to -23 LUFS, while ReplayGain tags normally use -18 LUFS. RSPlayer applied both unchanged, so songs with R128 tags played 5 dB quieter than the rest. They now play at the same level. No rescan is needed.

#### Target LUFS is shown only when it is used

The "Target LUFS" setting is now hidden when the normalization source is FileTagsTrack or FileTagsAlbum, because gains from file tags do not use it.

## v6.0.0 (2026-12-15)

### New features

#### Plugins

RSPlayer can now run plugins: separate programs that add services such as Spotify Connect without making them part of RSPlayer itself. A plugin that breaks when an online service changes is fixed by updating the plugin, not RSPlayer. Plugins live in their own repository, [rsplayer_plugins](https://github.com/ljufa/rsplayer_plugins).

RSPlayer never downloads plugins: you install the ones you want. On Linux each plugin is a deb or rpm package (`rsplayer-plugin-<name>`) that works with the server and the desktop app; on any system you can also unpack a plugin's archive into the `plugins` folder of RSPlayer's data directory. A plugin runs with RSPlayer's permissions, so install only plugins you trust.

The new Settings, Plugins section lists the installed plugins with their state (running, off, failed and why), turns each one on or off, and shows each plugin's own settings. Changes apply after a restart. "Enable plugins" turns all of them off at once; for troubleshooting, `RSPLAYER_PLUGINS=off` in RSPlayer's environment (`/opt/rsplayer/env` for the service) keeps them off whatever the settings say. Plugins do not run in the Android app. See the new [Plugins](plugins.md) page.

#### Spotify Connect

With the Spotify plugin, RSPlayer shows up as a speaker in the Spotify apps on your network (Spotify Premium needed). Pick it in the app and Spotify plays through RSPlayer, so your output device, DSP equalizer and volume control apply. The player shows "Playing from Spotify" with the track, artist and cover, and its buttons control Spotify: play, pause, next, previous and seek. RSPlayer's volume and the volume slider in the Spotify app follow each other.

Your queue stays where it was: playing something in RSPlayer (a queue song, a radio station, Back to queue) pauses Spotify, and pressing play in the Spotify app takes over again. Spotify tracks are not scrobbled by RSPlayer (Spotify does that itself) and do not count as plays in your library. A room that follows a multiroom group does not play Spotify. The plugin is built on [librespot](https://github.com/librespot-org/librespot); the login is saved, so RSPlayer stays in the app's device list after a restart.

#### Bluetooth input (beta)

RSPlayer can now work as a Bluetooth speaker. Phones, tablets and computers connect to it and play through its audio output, with your EQ, volume control and visualizer. Turn it on in the settings under **Bluetooth Input** and restart RSPlayer. New phones pair after **Pair new phone** in the settings, for 3 minutes by default. Phones that paired once reconnect any time.

- RSPlayer offers aptX HD, aptX, AAC and SBC, and Opus if you turn it on. SBC, AAC and Opus are decoded in Rust. aptX and aptX HD use libfreeaptx, a C library on the system. The deb and rpm packages now recommend it (`libfreeaptx0` on Debian, `libfreeaptx` on Fedora).
- While a phone plays, the player page shows "Playing from" the phone with its track, position and codec, as for Spotify. Play/pause and previous/next in RSPlayer control the phone, and the phone's volume buttons and RSPlayer's volume move together.
- Starting anything in RSPlayer pauses the phone and plays it instead. Pressing play on the phone takes over again.
- The audio is a fraction of a second late: a buffer for gaps in the radio link, plus the audio device's own buffer. That makes 0.37 seconds on a Raspberry Pi 3B+ with a HiFiBerry Digi, less on audio devices with a shorter period. RSPlayer plays the phone's audio up to 0.3 % faster or slower, inaudibly, so the delay stays the same however long the phone plays. With BlueZ 5.79 or newer the phone is told the delay, so phones that use it can keep videos in sync.
- Songs from a phone are never scrobbled, liked or counted as plays.

Bluetooth input is in beta. It is available in the Linux server packages (deb, rpm, Arch) and the Linux release binaries, with BlueZ. The desktop app, Android, macOS and Windows don't have it. Any other Bluetooth audio receiver on the same machine, such as BlueALSA or the Bluetooth support of PipeWire or PulseAudio, has to be turned off. The packages add the `rsplayer` user to the `bluetooth` group. Without BlueZ or an adapter, RSPlayer and local playback run as before: Bluetooth input starts once both are there, and again after a restart of `bluetoothd`. Each missing part is reported in the log and the settings. See [Bluetooth Input](bluetooth.md) for the setup and the limits.

### For plugin developers

- The plugin protocol (`rsplayer_plugin_api`) and a Rust SDK (`rsplayer_plugin_sdk`) are in this repository. Plugins receive player events, or act as receivers that play audio chosen elsewhere: they report the track, state, position and volume, and send PCM over a local connection that RSPlayer plays through its normal output path. See [Plugins Architecture](plugins_architecture.md).
- `rsplayer_plugins` has a template for each kind (`event-logger`, `test-tone`) and a script that builds archives and deb/rpm packages, also for the Raspberry Pi.

### Improvements

#### Online covers from MusicBrainz and the Cover Art Archive

When a song has no cover of its own, RSPlayer now finds one through [MusicBrainz](https://musicbrainz.org) and the [Cover Art Archive](https://coverartarchive.org) instead of Last.fm. Last.fm now only answers these lookups for paid Pro accounts, so covers had stopped appearing. For songs from your library the album is looked up by its title and artist; for radio the track is looked up by its title and artist, without remix or live tags like "(Extended Mix)". Covers are 500 pixels wide. No account or API key is needed.

As before, the lookup only runs while "Album art background and cover download" is on (off by default on Android), and it is made by the web interface in your browser or app. Coverage of very new or obscure releases can be lower than Last.fm's: such songs show no cover. Scrobbling to Last.fm is not affected.

### Fixes

#### Output devices that default to 24-bit

- Some output devices default to a sample format RSPlayer could not write, for example 24-bit on a HiFiBerry Digi. They failed with "Unsupported sample format". Now RSPlayer picks another format the device supports.
- Devices that offer 24-bit but not 32-bit samples now get 24-bit output instead of 16-bit, so 24-bit sources keep their full resolution.

#### Radio station covers no longer disappear

A radio station's logo, or the cover its stream sent first, used to vanish as soon as a track without its own image started and the online lookup found no cover. It now stays on screen until the station sends a track image or a cover is found, and comes back for later tracks without one. Switching stations starts again from the new station's logo.

#### Desktop app: mounting network shares on minimal systems

On minimal installs such as Raspberry Pi OS Lite based on Debian 13, mounting a Samba (SMB) or NFS share from the desktop app failed with a permission error, while the same share mounted fine from the server package ([#41](https://github.com/ljufa/rsplayer/issues/41)). The desktop app mounts through `pkexec`, which Debian 13 moved into its own package that such systems do not have. The desktop deb and rpm packages now depend on `pkexec` and the Arch package on `polkit`, so it is installed with the app. If it is still missing (for example after installing the package without its dependencies), the error now says what to install: `pkexec` on Debian, Ubuntu and Raspberry Pi OS, `polkit` on Fedora and Arch.

### Dependencies

- **tauri 2.13.1** (desktop and Android app), **iroh 1.7** (multiroom), **axum-server 0.9** (HTTPS), **rusty-s3 0.12** (remote S3 libraries), **nix 0.32** (mounting), **rubato 5.1**, **rustls 0.23.49**, **tokio 1.54.2**, **postcard 1.2** and smaller updates.
- **feed-rs** (podcast feeds) still stays at 2.4 and **jni** (Android app) at 0.21: the newer versions drop podcast episode durations and artwork, and do not match the Android windowing library.

## v5.8.1 (2026-11-23)

### Fixes

- Radio favorites no longer depend on radio-browser.info. The Favorites tab used to load every station's details from radio-browser.info, so when that service was slow or unreachable from your network, favorites stayed empty or only the hand-added stations showed. They now show right away from the copy RSPlayer keeps on your server and play as usual; radio-browser.info only adds the format and tags when it answers. Favorites whose station was later removed from radio-browser.info no longer disappear either.
- Countries, Languages, Tags and Search in the Radio tab now give up after 15 seconds and show "Couldn't reach radio-browser.info" instead of loading for minutes and then reporting "No stations found".
- Station search and browsing now work for names with non-Latin letters or characters such as "&".

## v5.8.0 (2026-11-12)

### After updating: full library rescan recommended

Run "Full rescan" (Settings) once after updating. Several changes in this release only apply to songs already in your library after a rescan: cover images from the album folder, the extra tags that are now kept (including ReplayGain in MP3 files, the compilation flag and MusicBrainz ids used for album grouping and scrobbling), cue sheet albums split into tracks, and newly supported Opus and DFF files. Your playlists, likes and play counts are kept.

### New features

#### Opus playback

RSPlayer now plays Opus: `.opus` files, and Opus inside Ogg (`.ogg`, `.oga`), Matroska/WebM (`.mka`, `.weba`) and MP4 (`.m4a`) files. Mono, stereo and surround (up to 7.1) are supported, albums play gaplessly, and the volume adjustment stored in the file header is applied. Internet radio stations that stream Opus play as well. After adding Opus files, run "Update library" so they show up.

The decoder is written in Rust like the rest of the player, so no extra system library is needed.

#### Cue sheets

Albums ripped to a single file with a cue sheet (`Album.flac` + `Album.cue`, `CDImage.ape` + `CDImage.ape.cue`, or a sheet embedded in the file) now show up as their separate tracks, with titles, artists, track numbers, genre and year taken from the sheet. Each track starts and stops at exactly the right sample, can be seeked, liked, added to playlists and loudness-normalized like any other song, and plays in browser playback mode too. The single album file is no longer listed as one long song. Cue sheets written in older Windows encodings (for example Central European Windows-1250) show their accented characters correctly. Run "Update library" to split albums that are already in your library.

#### Subsonic API

Subsonic music apps such as Symfonium, DSub, Amperfy, play:Sub, Feishin and Supersonic can now browse your RSPlayer library and stream songs from it: artists, albums, folders, genres, search, playlists, likes (stars) and play counts. Turn it on and set a username and password in Settings, Subsonic API. There is a single user, and apps get the original files (no transcoding). On the desktop app, also turn on "Allow access from other devices". The Subsonic API is not available in the RSPlayer Android app. See the new [Subsonic API](subsonic.md) page for the app setup and the list of supported functions.

#### Scrobbling to ListenBrainz and Last.fm

RSPlayer can now report what you play to ListenBrainz and Last.fm. Both are off by default and are turned on separately under Settings, Scrobbling. A track shows as "now playing" when it starts and is scrobbled once half of it, or 4 minutes, has been played (tracks of 30 seconds or less never count, and seeking forward does not count as listening). Only songs from your library are reported: radio stations and podcast episodes are never scrobbled, and in a multiroom group only the leading room scrobbles.

For ListenBrainz, paste your user token from listenbrainz.org/settings and press Test. A different server address can be entered for a self-hosted or compatible server such as Maloja. For Last.fm, create your own free API account at last.fm/api/account/create, enter its API key and shared secret, press Connect, allow access on the Last.fm page and press Finish connecting.

Artist, title and album (plus album artist, track number, length and MusicBrainz ids when your files have them) and the time you listened are sent only to the services you turn on. If a service cannot be reached, scrobbles are kept, also across restarts, and sent later. Scrobbling works when RSPlayer plays the audio itself, not in browser playback mode.

#### Sleep timer

Tap the moon button on the player to pause playback after 15 to 120 minutes (or any number of minutes you type), or at the end of the current track. The timer runs on the RSPlayer server, so it keeps counting with the browser or app closed, and every connected device shows the same countdown; the mini player shows a small moon while it runs. Press Play to continue where it paused. The timer is cleared when RSPlayer restarts.

In Settings, Sleep timer you can also have RSPlayer power off through the firmware control channel and/or shut down the system once playback is paused; the timer menu shows what will happen.

### Improvements

#### DFF (DSDIFF) files play

`.dff` files were listed as supported but had no reader, so a library update reported them as unreadable. They are now scanned (length, and tags from the file's ID3 chunk) and played like DSF files: native DSD or DoP, seekable, mono, stereo and multichannel. DST-compressed DFF files (often marked "DST" or "DST64/128" in rip names) are not supported: they are listed as unreadable, and the update summary says how many of them are DST-compressed. Run "Update library" to add DFF files that were skipped before.

#### Cover images from the album folder

Songs without an embedded cover now use an image stored next to them: `cover`, `folder`, `front`, `album`, `albumart` or `albumartsmall` with a `.jpg`, `.jpeg`, `.png`, `.webp`, `.gif` or `.bmp` extension (upper or lower case). For albums split into disc folders (`CD1`, `Disc 2`, ...) the image in the album folder above is found too. One copy is stored per image, shared by all tracks of the album. Cue sheet albums, APE files and SACD ISO images get the folder image as well. Remote (S3) libraries still use embedded covers only.

When a file holds several pictures, the front cover is now used instead of whichever picture comes first (often the back cover or a booklet page).

Run "Full rescan" (Settings) to pick up covers for songs already in your library.

#### Albums grouped by folder

Albums are no longer told apart by the artist of each track:

- A compilation without an "album artist" tag now shows as one album under "Various Artists" instead of one album per track artist. The compilation flag (iTunes "part of a compilation") shows it under "Various Artists" too.
- Two releases with the same title and artist (for example an original and a remaster) stay separate albums when they are in different folders.
- Multi-disc albums still show as one album when the discs are in folders like `CD1`, `Disc 2` or `Album (Disc 1)`.
- Files tagged with a MusicBrainz album id (for example by Picard) are grouped by that id, wherever they are stored.

Albums are regrouped automatically the first time the new version starts; no rescan is needed. The compilation flag and MusicBrainz id are read during a scan, so run "Full rescan" for them to apply to songs already in your library.

#### All tags are kept

A library scan used to keep only the main tags (title, artist, album, date, track and so on) and a few others, and dropped the rest. It now stores every text tag of a file: sort names, track and disc totals, conductor, lyrics, original release date, MusicBrainz ids, ISRC and more. They are stored under the same names whatever the file format, ready for features that use them. Each custom MP3 (ID3 `TXXX`) tag is now kept separately under its description, instead of only the first one.

This also fixes ReplayGain in MP3 files: their gain tags were not picked up, so loudness normalization could not use them (the file-tag sources skipped MP3s, and "Auto" fell back to measuring them).

Run "Full rescan" (Settings) to read the extra tags of songs already in your library.

## v5.7.0 (2026-11-10)

### New features

#### Android Auto

The Android app now shows up in Android Auto. Its four tabs are Playlists (your playlists, Most Played, Liked, and the Recently added and Latest releases albums), Artists (one alphabetical list, with Android Auto's A-Z button to jump), Radio (your stations) and Podcasts (your subscriptions and their episodes). Tapping a song loads its album or playlist into the queue and starts at that song. The player screen has play, pause, next, previous and seek, a button that switches the playback mode (in order, shuffle, repeat song, repeat queue) and the upcoming queue. Search finds artists, albums and songs, and "play ... on RSPlayer" works by voice.

The app does not have to be open on the phone: Android Auto starts the player by itself.

Android Auto lists apps from outside the Play Store only when "Unknown sources" is turned on. On the phone open Android Auto's settings, tap "Version" ten times to turn on developer mode, then enable "Unknown sources" in the three-dot menu under Developer settings. Lists show no cover art yet.

### Improvements

#### Playback mode button in the Android notification

The media notification and the lock screen controls of the Android app have a new button that shows the playback mode and switches to the next one.

#### Play works right after the Android app starts

A press on play from a headset or from Android's media controls, before the app had loaded the current song, did nothing. It now continues what was playing last.

### Fixes

#### Update library no longer empties the library when the music folder can't be read

When a network share stopped answering but stayed mounted (for example after the NAS restarted with NFSv4 turned off), "Update library" found no files and removed every song. Now a music folder that can't be read, or that is empty (what an unmounted share looks like), keeps its songs, and the scan summary names it, for example "/mnt/rsplayer/music could not be reached". A subfolder that can't be read keeps only its own songs. A full rescan of an unreachable folder runs as a normal update instead of clearing the library first. Remount the share, then update the library again.

#### Dead network shares show as "Not accessible"

Settings showed such a share as mounted. It now shows "Not accessible", because RSPlayer checks that the folder can actually be listed instead of only that it is mounted.

#### Library scan messages in the system log

The default log settings of the Linux packages left out the library scanner and the other parts of the player, so scan results and warnings never reached the journal. Installations that never changed `/opt/rsplayer/env` pick up the new defaults when they update.

### Dependencies

- **Rust 1.99.1** (was 1.98.1) for every build, including the Android app and its F-Droid build. Since this version, the web UI is built without stripping, because stripping now also removes data that the web UI build needs.
- **tauri 2.12.5** with **tauri-plugin-window-state 2.5** (desktop and Android app), **iroh 1.4.1** and **iroh-mdns-address-lookup 0.6** (multiroom), **souvlaki 0.9** (desktop media keys), **rusty-s3 0.11** (remote S3 libraries), **tokio 1.54.1**, **rustls 0.23.46**, **wasm-bindgen 0.2.130** and smaller updates.
- **feed-rs** (podcast feeds) stays at 2.4: version 3.0.0 drops the episode duration and artwork of many podcast feeds.
- Web UI build tools: **Tailwind CSS 4.3.4** and **daisyUI 5.7.50**.

## v5.6.0 (2026-10-31)

### Improvements

#### Remote access is a setting, off by default on Android

The player has no login, so whoever can reach its web interface can control playback, change settings and download the music. The desktop and Android apps used to listen on the whole network. They now listen only on the device itself unless "Allow access from other devices" is turned on in Settings, Remote Access (takes effect after Restart RSPlayer). On Android it is off, including on existing installations, because a phone often joins networks it doesn't trust; the desktop app keeps it on, as before. The "Open on another device" address is shown only while the setting is on. Multiroom has its own connection and works either way. The headless server still listens on the network, and `BIND_ADDR` still overrides all of this.

#### No photo permission on Android

The app asked for access to photos and videos at first start. Covers come from the music files' own tags, so the permission was never used, and granting it gave access to every photo on the phone. The app now asks only for audio files and notifications.

#### Android app for x86_64

A new `rsplayer_<version>_android_x86_64.apk` runs on emulators and x86 Chromebooks. The ARM app crashed at start there: under ARM translation it could not see the folder the Android side hands it. It now finds the folder on its own in that case as well.

### Fixes

#### Cover art setting described correctly

The hint under "Album art background and cover download" said that with the setting off, covers stored next to your music are shown. Only covers embedded in the music files are; the hint and the documentation now say so.

#### Clearer messages

Some messages in the app were reworded to read more plainly, among them the welcome dialog, the folder picker, the multiroom group notice and the restart confirmation.

## v5.5.2 (2026-10-19)

### Improvements

#### Remote library updates survive network drops

When the connection to a remote (S3) library dropped during an update, for example a phone switching networks or Wi-Fi going to sleep, every song read at that moment failed, and a few seconds offline could mark hundreds of songs as unreadable. Now the update notices the outage, shows "Connection lost, waiting for it to come back…" and waits up to 5 minutes, then continues where it stopped. A remote library that cannot be listed is named in the update summary instead of being silently skipped.

#### Incomplete library updates are shown

If an update did not finish (the app was closed, or the connection stayed down), Settings, Music Library shows a warning, and a warning icon appears on the section header even while it is collapsed. Press **Update library** again and only the missing songs are read. Files that cannot be read at all (for example a damaged file) are now named in the update summary, up to three of them, so you can find and fix them. The result of the last update is now kept across restarts.

#### Android: library updates keep running in the background

With nothing playing, Android froze the app soon after it left the screen, so a large library update stopped half way and the rest of the songs stayed missing. Updates now keep running with the screen off or another app open, with a notification showing their progress; it disappears when the update is done.

#### The play button shows when a stream is buffering

Starting a radio station, podcast or remote song can take a few seconds while it connects. The play button now shows a spinner until the music starts, instead of looking like nothing happened. Clicking it stops the stream.

#### Bigger, easier to use mini player

The player bar at the bottom of the Queue, Library and Settings pages is now taller and shows the album cover, with larger previous, play and next buttons that are easier to hit on a touchscreen. On wider screens the volume slider is much wider and gets a mute button and the volume in percent, and the elapsed and total time of the song are shown under the title.

### Fixes

#### Stop and Next respond while a stream is connecting

Pressing pause, stop or next while a radio, podcast or remote song was still connecting did nothing until the connection succeeded or failed, and meanwhile the player ignored all other commands. A stream that stopped sending data could even freeze the player completely. These now respond at once.

#### Streams that stop sending data reconnect

A stream whose connection stays open but stops delivering audio is now treated as dropped after 20 seconds and reconnected, instead of staying silent forever.

## v5.5.1 (2026-10-14)

### Improvements

#### Faster library scans

New songs are now read several at a time, and songs on remote storage are read with small requests that fetch only the tags and artwork instead of streaming the whole file. Over the internet this made reading a song about 15 times faster (from 2 to 5 seconds to about 0.15 seconds each). If you serve a NAS folder with `rclone serve s3`, also add `--buffer-size 0` (see [Remote Library](remote_library.md)): rclone otherwise reads 16 MB ahead for every file, which slowed scans down about 4 times on a busy disk.

### Fixes

#### Settings no longer lost when switching theme or visualizer

Switching the visualizer (button or V key), the theme or the album art background, or closing the welcome dialog saved a copy of all settings taken when the app was opened. Anything added in the settings since then, such as a music folder or a remote library, was quietly removed again. These actions now save only the display preferences. This showed most in the Android app, which stays open for a long time.

#### Remote library URLs copied from a browser

A remote library URL with escaped characters, such as `%20` for spaces in a folder name (as browsers show and copy them), found no files. Such URLs now work as typed.

## v5.5.0 (2026-10-13)

### New features

#### Remote music libraries (S3)

A music library no longer has to be a folder on the player's machine. In Settings, Music Library, Remote Libraries (S3), add any S3-compatible storage by its URL (for example `https://host/bucket` or `s3://bucket`) and access key: Amazon S3, Backblaze B2, Cloudflare R2, MinIO, Garage, or a NAS folder published with `rclone serve s3`. Its songs are scanned and played over the network without mounting anything, which makes a home NAS library playable on the Android app from anywhere. See [Remote Library](remote_library.md) for a NAS setup reached through a VPS.

### Improvements

#### Library scan progress you can see

A running library scan now shows under the navigation bar on every page: a spinner, what it is doing (looking for new music, reading new songs or removing missing ones), a progress bar with counts such as "Reading new songs 1,234 / 15,600", and the file being read. The same progress appears in Settings, Music Library, where the update buttons are disabled until the scan is done. When it finishes, a message sums it up, for example "Library updated: 12 new, 3 removed (2 min 10 s)", and stays in the settings as the last update. A page opened during a scan shows its progress right away.

### Fixes

#### Desktop app quits on `kill` and Ctrl-C

Stopping RSPlayer Desktop with `pkill`, `kill` or Ctrl-C in a terminal stopped the built-in server but left the window and tray icon running, so the app had to be killed with `kill -9`. The whole app now quits.

#### Clearer error when mounting from a remote session

On Linux, the desktop app can mount network shares only when it runs in the computer's own desktop session. Started over SSH or remote desktop, the mount failed with "not authorized by system policy"; the message now says that the app has to be started from the local desktop.

## v5.4.1 (2026-10-05)

### Improvements

#### Online lookups are opt-in on Android

For songs without their own cover, the player looks the cover up on Last.fm. The "Album art background" setting in Settings, Appearance now controls this download too and is renamed "Album art background and cover download": when it is off, nothing is sent to Last.fm and only covers embedded in or next to your music are shown. On a new Android installation the setting starts off; other platforms and existing installations keep their current setting.

The podcast search directory (Settings, Podcasts) has a new choice, None: search is off and podcasts are added by pasting their feed URL. It is the default on a new Android installation; other platforms keep Apple Podcasts.

#### Build without downloaded tools

The Android app is now built without any tools downloaded during the build, as F-Droid requires: the web UI's stylesheet and icon font are part of the source code, and the WebAssembly tools come from the build system's own packages.

## v5.4.0 (2026-10-01)

### Improvements

#### Visualizer data only goes where it is shown

With visualization enabled, the server sent about ten level updates per second to every connected browser, phone and desktop window, even when none of them showed a visualizer. Each client now receives them only while it shows one: the player page is open, the visualizer is not set to None, and the tab or window is visible. This saves network traffic and battery on phones and tablets, and CPU on the server. The front panel's level meter is not affected.

#### Desktop app remembers its window

The desktop app now opens with the size, position and maximized state it had when it was last closed or hidden to the tray. On Linux with Wayland, only the size and maximized state are restored: Wayland lets the desktop, not the app, decide where windows open.

### Fixes

#### Garbled track info on some radio stations

Some radio stations send broken track info. The 101.ru streams, for example, send a leftover server reply (`{"status":1,"message":"Ok",...}` followed by stray line breaks) instead of the artist and song name, and the player showed it as the song title. Only the first line of the station's track info is used now, and values that look like such a reply are ignored, as are empty placeholders like ` - `. A title with an empty artist (` - Song`) now shows just the song. The player keeps showing the last good title or the station info instead.

#### Cover art for radio songs

For a radio station without its own logo, the player looked up the cover on Last.fm using the station description as the album name (for example Radio Paradise's "DJ-mixed blend of modern and classic rock..."), which never finds anything. Radio songs are now looked up by artist and song title, so the cover of the album the song comes from is shown. Stations whose metadata service reports an empty cover (FluxFM and other QuantumCast stations) no longer block the lookup, which also left an empty background.

#### Current song on FluxFM and other QuantumCast and Radiosphere stations

These stations publish the playing song through their own metadata service, while the stream itself often only names the channel ("FluxFM - Livestream"). The player read the service once when the station started, showed artist and title merged into one line, and a moment later replaced them with the channel name from the stream. The service is now asked again every few seconds while the station plays, so every song change is shown with a separate artist and title, and with the song's cover when the service has one.

#### Track info and cover art on iHeartRadio stations

iHeartRadio stations send the artist followed by a list of internal fields (`.38 SPECIAL - text="Hold On Loosely" song_spot="M" length="00:04:36" ...`), and the player showed the whole list as the song title. The artist and title are now read from it correctly, and the cover art the station sends along is shown instead of the station logo.

## v5.3.1 (2026-09-29)

### Fixes

#### Desktop app froze when reopened from the system tray

After the window had been hidden in the tray for a while, it opened frozen: the buttons, the right-click menu, the elapsed time and the visualization did not react, sometimes for a long time. While the window was hidden, every visualizer update (20 per second) was still drawn, and the Linux webview (WebKitGTK) kept all these drawings queued because a hidden window never shows them. After 20 minutes the queue took almost 2 GB of memory, and showing the window meant working through all of it first. The visualization is now not drawn while the window or browser tab is hidden. The memory stays flat, and the window reacts immediately when it is shown again.

#### White flash when the page loads

While the web interface was loading, the page was briefly white before the theme was applied, which was very visible with a dark theme. The page now shows the background of the last used theme from the first moment, and the interface appears only once its styles have loaded.

## v5.3.0 (2026-09-28)

A new analog VU meter visualizer, visualizations that follow the volume, and a few privacy improvements in the web interface. Nothing needs to be migrated.

### New

#### Analog VU meter

The new **Analog** visualizer style shows two needle VU meters, one per channel, modeled on the meter on [rsplayer.de](https://rsplayer.de).

- The meters sit above the track info at the full width of the player instead of behind it. They use the free space above the track info and controls, so on a large screen turning them on does not move the controls.
- They follow the selected theme: the needle takes the theme's primary color and the zone above 0 its error color.
- The scale runs from -20 to +3. 0 VU is a peak level of -3 dBFS, so only the loudest peaks reach the red zone. Like a real VU meter, the needles rise quickly and fall back more slowly.

Turn on **Settings → Enable visualization**, then press **V** or the visualizer button until the meters appear.

#### Arch Linux packages

On Arch Linux and Manjaro, RSPlayer is now a real pacman package instead of a tarball extracted to `/`. The server is `rsplayer-bin` and the desktop app is `rsplayer-desktop-bin`.

- `install.sh` and `install_desktop.sh` install them with `pacman -U`, so pacman resolves the dependencies, knows every installed file and can remove them again with `sudo pacman -R rsplayer-bin`.
- An existing tarball install is taken over when you run the install script again. A changed `/opt/rsplayer/env` is kept, and the new default is saved next to it as `env.pacnew`.
- The systemd unit and the polkit rule of the server moved to `/usr/lib/systemd/system` and `/usr/share/polkit-1/rules.d`, where Arch packages keep them. The script removes the old copies from `/etc`.

### Improvements

#### Visualizations follow the volume

Visualizations used to follow the volume only with software volume control. With an ALSA or PipeWire mixer they showed the level of the music whatever the volume was. Now every style follows the volume with every volume control type.

- The display drops by half as many dB as the sound: at 50 % volume it is 9 dB lower instead of 18 dB. This keeps the needles and bars moving at normal listening volume, while turning the volume down still clearly lowers them.
- With an ALSA hardware mixer the effect is approximate, because the mixer's own volume curve is not known and the software volume curve is used instead.
- With volume control set to **Off**, visualizations show the level of the music itself, as before.

#### Privacy

- The web interface no longer sends the address or host name of your RSPlayer server as a referrer when it loads album covers, lyrics, the radio directory or the update check.
- Album covers are always looked up on Last.fm over HTTPS, also when the web interface is opened over plain HTTP.
- The update check asks GitHub at most once a day per browser instead of on every page load.
- The [privacy policy](privacy_policy.md) now lists every third-party service the web interface contacts (Radio Browser, Last.fm, LRCLIB and GitHub).

### Fixes

- The desktop install script could break the app on Arch Linux and Manjaro. It installed the dependencies with `pacman -S --needed`, which also upgrades an already installed but outdated WebKitGTK on its own, without the rest of the system. The app then failed to start with an error such as `libjxl.so.0.12: cannot open shared object file`. The script now installs the app as a pacman package, which only installs dependencies that are missing. If you hit this error, run `sudo pacman -Syu`.
- Visualizations drawn behind the player could look stretched on phones, and after resizing the window or rotating the phone, because their drawing area kept the size it had when the player first opened. It now follows the size of the player area.

## v5.2.0 (2026-09-26)

### New

#### Radio and podcasts play without using the queue

Playing a radio station or a podcast episode used to add it to the end of the queue and jump there. The queue filled up with stations, and Next/Previous jumped out of the stream back into your music.

- Stations and episodes now play directly; the queue and your place in it stay as they were. The station or episode playing is highlighted on the Radio and Podcasts pages.
- **Radio:** Next/Previous switch between your favorite stations and the ones you added by hand, from the player, the desktop tray, media keys, the Android notification or a hardware panel. Now Playing shows a **Live radio** badge and hides the seek controls; the heart adds or removes the station from Favorites.
- **Podcasts:** when an episode ends, the next newer unplayed episode of the same show plays. Next/Previous move to the newer/older episode.
- **Back to queue** on Now Playing and on the Queue page continues the queue song where you left it. Playing anything from the queue or the library switches back to the queue too.
- **Add to queue** / **Play next** are still available for stations and episodes you want in the queue.
- Favorites starred before this version are picked up the first time the Radio page is opened.

### Fixes

#### Desktop app on Linux: sliders did not react to touch

On touchscreens (e.g. a Surface running Ubuntu), dragging the volume or seek slider with a finger moved it but changed nothing; only the + and − buttons worked. The Linux desktop webview (WebKitGTK) does not report the end of a touch drag the way browsers do, so the new position was never sent. The sliders now send it when the finger is lifted.

#### Faster startup: the database no longer replays old journal data

Every start read the database's write-ahead journal from the beginning, and the journal is only split into a new file once it passes 64 MB, so it kept growing between restarts. On a long-running Raspberry Pi 4 opening the database took 1.4 s, and on a development machine with a 42 MB journal 8.8 s. RSPlayer now closes the journal and starts a fresh one right after writing everything to disk at startup and shutdown, and the old journal is deleted. Opening the database now takes about 0.02 s on the same Pi 4. This needs a small addition to the database library, fjall, which RSPlayer now builds from its own fork until the change is available upstream.

#### Raspberry Pi Zero / Pi 1 (ARMv6) builds crashed on start

The ARMv6 server binaries and packages (`armhfv6`) were built with a compiler setup that targets ARMv7, so they crashed immediately on a Raspberry Pi Zero, Zero W or Pi 1 without printing anything. This affected every release since at least 4.0.0. The ARMv6 builds now use a proper ARMv6 toolchain and start normally on a Pi Zero W.

### Changes

- The `RSPLAYER_SKIP_DB_FLUSH` and `RSPLAYER_RESET_BLOATED_KEYSPACES` switches added in 5.1.0 are gone. They were a precaution for a startup crash on one Raspberry Pi 3 ([#36](https://github.com/ljufa/rsplayer/issues/36)); the user's database turned out to be fine, the crash could not be reproduced in 48 starts on x86 and Raspberry Pi hardware, and it has not happened again on that Pi since. The one-time rebuild of the playback-state table from 4.9.5 runs again on the first start of databases that have not had it yet.

### Dependencies

- **fjall 3.1.10** (database), still with RSPlayer's journal-rotation patch: fixes a race between compaction and clearing a table (used when the album list or the random-play history is reset) and the handling of journal files recovered after a crash.
- **iroh 1.2** (multiroom), **rustls 0.23.45**, **tauri 2.11.6**, **tower-http 0.7.1**, **ureq 3.4.2**, **sha1 0.11**, **dirs 7** and smaller updates. Podcast and episode ids are unchanged.

## v5.1.1 (2026-09-24)

A Snap-only release: the other packages stay at 5.1.0.

### Fixes

#### Snap: choppy playback on PipeWire systems

On Ubuntu 24.04 and later (and other systems that use PipeWire, such as Zorin OS 18), the Snap played through the PulseAudio compatibility layer and hit constant buffer underruns: playback started late and stuttered, and the log filled with `audio output error (n/30): A buffer underrun or overrun occurred`.

- The Snap now asks the system's sound server at startup. On PipeWire it plays directly through PipeWire's own ALSA plugin, the same way the Flatpak does. On PulseAudio systems such as Ubuntu 22.04 it keeps using PulseAudio.
- The Snap no longer reads the system's own ALSA configuration (`/etc/alsa/conf.d`, `/etc/asound.conf`). This also fixes the "Default" output failing on Fedora and other non-Ubuntu systems.
- Direct `hw:` output to a USB DAC (after `sudo snap connect rsplayer:alsa`) is unchanged.

### Build and CI

- The "Full release" workflow can publish the Snap alone: run it manually with target `snap` and **publish_snap** enabled. A tag push still runs the full release.

## v5.1.0 (2026-09-24)

The desktop app can now keep playing from the system tray when its window is closed, and on Linux it uses a compact title bar. The player has 10-second skip buttons, internet radio recovers from short dropouts on its own, and the web UI stays in step with the player after a slow or interrupted connection. Nothing needs to be migrated.

### Features

#### Desktop app: system tray and minimize on close

The desktop app (Linux, Windows, macOS) has a system tray icon with **Show RSPlayer**, **Previous**, **Play/Pause**, **Next** and **Quit**. A new **Settings → Desktop App** section holds the window options.

- **Minimize to tray on close** (on by default): closing the window hides RSPlayer to the tray and playback continues. Quit from the tray menu. Turn it off to make closing the window quit the app.
- Launching RSPlayer again while it is hidden brings the running window back instead of starting a second copy.
- **Linux:** the tray icon needs `libayatana-appindicator3`. The deb and rpm packages recommend it and the Arch package lists it as an optional dependency. Without it there is no tray icon and closing the window quits, whatever the setting. Stock GNOME shows no tray icons unless the *AppIndicator and KStatusNotifierItem Support* extension is installed, so either install the extension or turn the setting off. The Flatpak and Snap apps have no tray icon yet.

#### Desktop app: compact title bar on Linux

On Linux the desktop's title bar is replaced by RSPlayer's navigation bar, which saves a row of screen space (useful on small touch panels). Drag its empty space to move the window, double-click it to maximize, and use the minimize, maximize and close buttons on its right. **Settings → Desktop App → Compact title bar** turns it off and brings the desktop's own title bar back; the change applies right away. Windows and macOS keep their normal title bar.

#### Skip 10 seconds back and forward

The player controls have **Back 10 seconds** and **Forward 10 seconds** buttons next to Play/Pause, the same as the existing Shift+Left and Shift+Right keyboard shortcuts. They also work in browser playback mode, and are disabled for live radio, which cannot seek.

### Improvements

#### Network streams recover from dropouts

- An internet radio station or podcast whose connection drops is reconnected up to 3 times (after 1, 2 and 4 seconds), with a single "Stream interrupted, reconnecting..." message per outage instead of one per attempt. A podcast continues from where it stopped. A stream that played for at least 30 seconds before dropping gets a fresh set of retries, so a long radio session survives several short outages.
- Local files and audio output errors are no longer retried, since they fail the same way again. A song that cannot be played is skipped with a notification and the queue continues.
- Playback stops with an error, instead of running through the whole queue, when the audio output is missing, busy or rejects the format, or when 3 songs in a row fail (for example a library share that went offline, or Loop Single on a broken file).

#### The web UI stays in step with the player

- A client that falls behind (a phone browser in the background, slow Wi-Fi) is sent the current song and player state again, so it no longer shows a stopped player as playing or an old song. The server also buffers more updates per client before it drops any.
- Reopening the player, or reconnecting, shows the live title of the radio station being played, not only the station entry from the queue. Liking or disliking the playing song updates its indicator immediately.
- When the queue plays to the end, the player shows as stopped, and pressing Play starts again from the beginning of the last song instead of trying to resume a finished one.

### Fixes

- Turning DSP on or off in Settings is saved right away and asks for the restart it needs, like the other playback settings. Before, the change was only kept after a separate save.
- **Raspberry Pi startup crash ([#36](https://github.com/ljufa/rsplayer/issues/36)):** on an affected database the server aborted at startup while writing its cached data to disk. Two switches work around it without losing data: `RSPLAYER_SKIP_DB_FLUSH=1` skips that write at startup and shutdown (everything is still saved in the database journal), and the one-time rebuild of the playback-state table added in 4.9.5 now runs only with `RSPLAYER_RESET_BLOATED_KEYSPACES=1`. The root cause is still being investigated.

### Build and CI

- Release builds of the Snap are now published to the Snap Store **beta** channel instead of candidate (`sudo snap install rsplayer --channel=beta`), and promoted to stable after testing.

## v5.0.0 — 2026-09-22

Internet radio stations can now be saved by hand and kept in Favorites for good, and the album rows in the library can be scrolled sideways with a mouse. Nothing needs to be migrated: the library, queue, playlists, statistics and settings are read exactly as before.

### Features

#### Save your own radio stations

Library → Radio → Favorites has an **Add station** button. Enter a station name, the stream URL and, if you have one, a logo URL, and the station is stored by the server. It stays in Favorites after the queue is cleared, the browser is closed or the machine restarts. Until now a stream that is not listed in the radio-browser directory could only be dropped into the queue, and was gone with the next **Clear**.

- Saved stations are listed above the starred radio-browser stations, sorted by name, each with **Add to queue**, **Play now**, **Edit** and **Remove** (removing asks for confirmation).
- They are also shown when the radio-browser directory cannot be reached, so a self-hosted or local stream keeps working without an internet connection.
- The same stream URL cannot be stored twice; the message names the station that already uses it.
- Stations live on the server, not in the browser: one added on a phone appears on every other client right away, and the list is part of the server database.

#### Sideways scrolling for the cover rows

Recently Added, New Releases, Saved Playlists, Favorites and the genre and decade rows scrolled only by touch or by holding Shift while turning the mouse wheel, because the rows have no visible scrollbar. They now have arrow buttons on the left and right, each shown only while there is something to scroll in that direction, so covers past the right edge can be reached with a mouse. Swiping on a phone or tablet works as before.

### Documentation

- New **[Privacy Policy](https://docs.rsplayer.de/#/privacy_policy)** and **[Disclaimer](https://docs.rsplayer.de/#/disclaimer)** pages, linked from the README, the documentation home page and the installation guide.
- The [usage guide](https://docs.rsplayer.de/#/usage?id=radio-view) describes the Radio page in full: the Favorites tab, adding and editing your own stations, and browsing the directory by search, country, language or tag.

### Build and CI

- The Android release is built inside a pinned Docker image (`docker/Dockerfile.android`), built and published by its own workflow, instead of installing the toolchain on the runner for every build. Two builds of the same version stay byte-identical, which is what the F-Droid submission checks.

## v4.9.9 — 2026-09-21

Android app fixes, a new Android application ID, and smaller, reproducible Android builds for the F-Droid release.

### Changes

#### Android

- **New application ID `de.rsplayer.app`** (was `io.github.ljufa.rsplayer`). The change applies to the Android app only; the desktop apps, Flatpak and Snap keep their IDs. Android treats this as a different app, so it installs next to an older APK and does not update it: uninstall the old one to avoid two copies.
- The Android app now reports its real version (4.9.9) and a proper version code. Earlier APKs were all built as version 1, so app stores could not tell newer builds from older ones.
- The update banner that checks GitHub for new releases is no longer shown in the Android app, because updates come from the store the app was installed from.
- The app no longer registers an Android TV launcher entry. It is a phone and tablet app.
- The Android release file is now named `rsplayer_<version>_android.apk` (it was `rsplayer-desktop_<version>_android.apk`).
- The release APK no longer contains an x86_64 build, so it is about a third smaller (ARM64 and ARMv7 only). x86_64 is only useful on emulators and some Chromebooks; build from source to get it (see the build guide).
- The F-Droid build is split per CPU architecture (armeabi-v7a and arm64-v8a), so each download is between a quarter and a third of the size of the universal APK (about 23 MB for armv7 and 31 MB for arm64, instead of 81 MB). The version code of each APK ends in a digit for its architecture (1 or 2), for example 40090092 for arm64.
- **Reproducible builds.** The Android release workflow now builds the web UI itself with pinned tool versions and publishes one signed APK per CPU architecture (`rsplayer_<version>_android_arm64-v8a.apk` and `rsplayer_<version>_android_armeabi-v7a.apk`) next to the universal one. F-Droid builds the app from source and checks that its result matches these files, so its copy carries our signature instead of its own. Two independent builds of the same version now produce byte-identical APKs.
- The web UI's stylesheet is now loaded as `/tw.css?v=<version>`, so the build no longer depends on where it runs; the version in the address still refreshes the browser cache after an update.

### Fixes

- Fixed a crash when the Android app is opened while the screen is locked or dozing. Android refuses to start the playback service from the background, and the app now retries the next time it is on screen.

## v4.9.5 — 2026-09-18

A fix for slow startup on Raspberry Pi and other small devices, a layout fix for the Artists page on small screens, and updates to the audio libraries.

### Fixes

#### Slow startup on Raspberry Pi

On a long-running Raspberry Pi 4 the server could take 15–25 seconds between "Starting RSPlayer" and "Shared database opened", so the web UI stayed unreachable after every restart. The database keeps a write-ahead journal that is replayed on each start. Playback progress is saved about once a second, and the database only trims that journal once a table grows to 64 MiB, which took months. Over time the journal grew to about 67 MB and roughly 650,000 entries.

- The database now opens in under a second. On a Raspberry Pi 4 that had the problem, the database directory dropped from 80 MB to 15 MB.
- The database is flushed to disk at startup and on a graceful shutdown, so the journal stays small even after a restart from the UI, a crash or a power cut.
- The busiest small tables (playback state, queue, queue status, play statistics and settings) now use a 2 MiB flush threshold on new installs.
- **One-time reset:** the first start after upgrading recreates the playback-state table. The last played position and paused state are forgotten once, so the first resume after the upgrade starts from the beginning. Queue, playlists, library, statistics and settings are not touched.

#### Artists page on 800×480 screens

On short displays such as the 800×480 Raspberry Pi touch panel, the A–Z jump rail on the Artists page was squeezed into a band of about 240 px, so its 27 letters were hard to read and tap. On viewports up to 560 px tall the rail now stretches between the top bar and the footer player and uses the rest of the screen.

### Dependencies

- **cpal 0.18.2** (audio output), merged into the RSPlayer fork, which keeps its ALSA fix that recovers from EIO errors on plugin devices such as the PulseAudio route inside the Flatpak sandbox. Upstream's new suspend/resume check replaces the fork's older one.
- **Symphonia 0.6.1** (decoding), merged into the RSPlayer fork, which keeps its fix for an infinite loop in radio streams.
- **rubato 5** (sample-rate conversion) and **iroh-mdns-address-lookup 0.5** (multiroom discovery).

## v4.9.0 — 2026-09-15

RSPlayer runs on Android. The desktop app — the full player with the server inside — now ships as an Android APK, so a phone or tablet plays music from its own storage, offline, through the device's audio output.

### Features

#### Android app (beta)

`rsplayer-desktop_<version>_android.apk` is attached to the release (Android 8.0+, ARM64/ARMv7/x86_64 in one file; sideload it — a Google Play listing is planned). It is the same app as on the desktop, wrapped for Android:

- **Local music**: on first start the app asks for the media permission and scans the shared **Music** folder. More folders can be added in Settings. Podcasts and internet radio work as before.
- **Background playback**: playback continues with the screen off or another app in front. Play/pause, next/previous and seek are available from the lock screen, the notification and headset/Bluetooth buttons; the app pauses for calls and when headphones are unplugged.
- **Audio output** through AAudio to the current system output (speaker, wired, Bluetooth), with software volume.
- **Multiroom** discovery works on Wi-Fi (beta), like on the desktop.
- Not available on Android: network mounts (SMB/NFS), ALSA device selection, DSD output, and `.cue`/`.m3u`/`.lrc` sidecar files (Android hides non-media files from apps).

#### Folder picker for the music library

Settings → Music Library has a **Browse folders…** button, so adding a library no longer means typing a path. It opens a folder browser for the machine RSPlayer runs on, starting from your Music folder, removable drives and mounted shares (on Android: the shared Music folder, internal storage and SD cards), and shows how many sub-folders and audio files each folder holds. It works the same in a browser, the desktop app and the Android app. The desktop app also adds your Music folder to the library on first start. Folder browsing is disabled on the public demo.

### Build and CI

- `crates/desktop` is now a library with a thin binary, as Tauri mobile requires; the Android Gradle project lives in `crates/desktop/gen/android` and is built with `cargo make build_android_dev` / `build_android_release` (see the [build guide](https://ljufa.github.io/rsplayer/#/build?id=android-desktop-app)).
- The server's process-global setup is idempotent so the Android app can restart the backend in-process.
- The "Full release" workflow builds the Android APK on a self-hosted runner labelled `android` and attaches it to the release.

## v4.8.5 — 2026-09-14

The desktop app now runs on ARM64 Linux, including the Raspberry Pi 4 and 5. This release also simplifies the install instructions and makes the installer tell you where to open RSPlayer. There are no changes to playback or the web UI.

### Features

#### Desktop app for ARM64 Linux (Raspberry Pi 4/5)

The desktop app was previously x86_64-only on Linux. Every release now also ships it for ARM64, in all the same formats:

- **Native packages:** `rsplayer-desktop_<version>_arm64.deb`, `rsplayer-desktop-<version>-1.aarch64.rpm` and an Arch tarball. They are published to the [package repository](https://ljufa.github.io/rsplayer-pkg) too, so `install_desktop.sh` and `sudo apt install rsplayer-desktop` work on a Raspberry Pi. The packages need glibc 2.34 or newer, so they install on Raspberry Pi OS bookworm and trixie.
- **Snap:** `sudo snap install rsplayer` now installs on ARM64.
- **Flatpak:** the [RSPlayer flatpak repo](https://ljufa.github.io/rsplayer-flatpak) carries both architectures, and the same install command picks the right one. A separate `rsplayer-desktop_<version>_arm64.flatpak` bundle is attached to the release.

As on x86_64, the desktop app has no background service — it runs when you open it. You need a graphical desktop session (for example Raspberry Pi OS with desktop).

#### Installer prints the web UI address

When `install.sh` finishes, it now shows the address to open in your browser (for example `http://192.168.1.20`), using the machine's LAN address and the port from `/opt/rsplayer/env`. If the service didn't start, it prints the command to start it first.

### Documentation

- **Simpler install instructions.** The README and the [installation guide](https://ljufa.github.io/rsplayer/#/installation) start with a "Which one do I need?" table — server or desktop app, per platform — followed by one recommended command for each case. Manual repository setup, package files and the release file-name tables moved further down.
- **Podcasts added to the feature lists** in the README, the documentation home page and the [feature comparison](https://ljufa.github.io/rsplayer/#/feature_parity), which gains a Podcasts row.
- The documentation home page links to the new online demo address, <https://rsplayer.ljufa.iz.rs/>, and its comparison table now lists multiroom as available (beta) instead of planned.

### Packaging

- Snap and Flatpak store descriptions mention podcasts, and the desktop entries gain `radio` and `podcast` search keywords, so the app shows up when you search for them in your application menu.
- Fixed the generated Arch desktop `PKGBUILD` declaring `arch=('amd64')`, which `makepkg` rejects. It now declares `x86_64` or `aarch64`.
- **Fixed the desktop install script on Arch Linux.** `install_desktop.sh` asked pacman for `libappindicator-gtk3`, which is no longer in Arch's official repositories (nor in Arch Linux ARM), so the install stopped with "target not found" before installing anything. The app doesn't use it, so it was removed from the script and from the Arch `PKGBUILD` dependencies.

### Build and CI

- **Single-build test runs.** Every option of the manual `cd.yml` run now starts exactly one build: one server target, `desktop-x86_64`/`desktop-aarch64`, `snap-amd64`/`snap-arm64`, `flatpak-amd64`/`flatpak-arm64`, `macos-aarch64`/`macos-x86_64` or `windows`. `all` and tag pushes still build everything.
- The ARM64 desktop packages are cross-built with the existing `rsplayer-cross-aarch64` image, which now includes the arm64 WebKitGTK development libraries. The ARM64 Snap and Flatpak build on GitHub's native arm64 runners.
- Server and desktop cross builds now pull the latest cross image first. Before, a self-hosted runner kept using a stale cached image after the image was rebuilt.
- The Snap now compiles and links against Ubuntu's own libraries instead of mixing them with the GNOME SDK snap's, which failed to link on ARM64.
- Publishing to the flatpak repo imports every architecture's bundle.

**Full Changelog**: https://github.com/ljufa/rsplayer/compare/4.8.0...4.8.5

## v4.8.0 — 2026-09-11

Podcast support, seekable HTTP audio, and an A–Z jump index for the artists list.

### Features

#### Podcasts

RSPlayer is now a podcast client. A new **Library → Podcasts** tab (keyboard shortcut `O`) lets you:

- **Find shows** by name through the Apple Podcasts directory (no account needed), or through [Podcast Index](https://podcastindex.org) when you enter a free API key in Settings → Podcasts. Pasting an RSS feed URL into the same search box subscribes directly.
- **Subscribe** and browse each show's episodes newest-first, with artwork, publish date, duration, and the show notes one tap away. Feeds are refreshed in the background (hourly by default, conditional requests so unchanged feeds cost one small round trip) and a refresh button is there when you can't wait.
- **Play, play next, or add to queue** any episode. Episodes enter the regular queue with proper title/show/artwork metadata, so the Now Playing page, the footer player, multiroom and the queue all just work.
- **Seek and resume.** Episodes are seekable like local files — the progress bar shows the real length and dragging it works. RSPlayer remembers where you stopped in every episode (across restarts and whichever way you start it again), shows a progress bar and "12m left" in the episode list, and marks an episode played once you have heard 95 % of it (threshold configurable). Played episodes are dimmed and can be toggled back to unplayed; an unplayed-count badge sits on each show's card.

Settings → Podcasts holds the directory choice, Podcast Index credentials, refresh interval, how many episodes to keep per show, and the played threshold. Resume positions are tracked when RSPlayer plays the audio itself; the optional browser-playback mode does not report positions yet.

#### Seeking works for direct HTTP audio URLs

Any `http(s)://` URL added through the queue's "Add URL" dialog that points at a file on a host supporting byte ranges is now seekable and shows its real duration. Live radio streams behave as before. As part of this the HTTP stream reader also reconnects at the current byte offset if the connection drops mid-track instead of restarting from the beginning, and it no longer carries a global timeout that also bounded body reads.

#### A–Z jump index in Library → Artists ([#34](https://github.com/ljufa/rsplayer/issues/34))

Large libraries needed a lot of scrolling to reach artists late in the alphabet. The artists list now has a letter rail along its right edge: tap a letter to jump to the first artist under it, or press and slide along the rail to scrub through the list with a large letter indicator, the way phone contact lists work. Letters with no artists are dimmed, `#` collects names starting with digits or symbols, and accented names are bucketed the same way the server sorts them (Émilie under E). The rail appears once the list has 20 or more artists, including filtered search results.

### Fixes

- **Non-ICY HTTP URLs no longer lose their queue metadata.** A direct file URL used to be treated like a radio stream: the (empty) station metadata replaced the queued title and the reported sample rate/bit depth came from absent ICY headers. Only responses that actually carry `icy-*` headers are treated as radio now.

**Full Changelog**: https://github.com/ljufa/rsplayer/compare/4.7.5...4.8.0

## v4.7.5 — 2026-08-30

Maintenance release: dependency updates plus a fix for a break one of those updates introduced.

### Fixes

- **Resampler broke after the `rubato` 4.0 bump.** The dependency update below pulled in `rubato` 4.0, which collapsed the `sub_chunks` parameter out of `Fft::new()`. Switched to `Fft::new_custom()` with the same `sub_chunks=2` and `BlackmanHarris2` window used before, so resampled playback behaves exactly as it did on 4.7.0.

### Dependencies

- Bumped all Rust dependencies to their latest semver-compatible versions (`cargo update`), including `quinn-proto` 0.11.14 → 0.11.16, `serde_with` 3.20.0 → 3.21.0, and 15 more via Dependabot's grouped update.
- Bumped web UI frontend dependencies (`tailwindcss`, `daisyui`) to latest; Now Playing and Settings pages verified in a real browser after the rebuild.
- Bumped `actions/cache` from 4 to 6 in CI workflows.

### Documentation

- Added a troubleshooting entry for **"Audio won't play while another player (e.g. Squeezelite) is running"** — covers the ALSA exclusive-device conflict, how to diagnose it via `journalctl`, and three fixes (free the device, share it via `dmix`, or use the other player's idle timeout).

**Full Changelog**: https://github.com/ljufa/rsplayer/compare/4.7.0...4.7.5

## v4.7.0 — 2026-07-14

### Features

#### Update Available Notifications

RSPlayer now tells you when a new version is out. On app load the web UI checks the GitHub releases page (directly from the browser, once per load) and, if a newer version exists:

- A **notification banner** appears with the new version number and a link to the release page. Dismissing it hides the banner for that version — it returns only when the next release ships.
- The banner and the Settings page footer show the **exact update command for your install**: the server detects how it was installed (apt/deb, dnf/rpm, Flatpak, Snap, desktop app) and the UI offers the matching one-liner — e.g. `sudo dnf update rsplayer` or `flatpak update io.github.ljufa.rsplayer` — with a copy button. Snap users are reminded that snaps update automatically.
- The Settings page now always shows the **running version**, with an "update available" badge when applicable.

This closes the "In-app upgrade detection" and (together with the new package repositories below) the "Automatic Linux Updates" roadmap items.

#### Network Mounts from the Desktop App (deb/rpm/arch) ([#27](https://github.com/ljufa/rsplayer/issues/27))

Adding SMB/NFS network mounts from the **desktop app** previously failed with *"Mount failed: Failed to create mount point: Permission denied"* — the desktop app runs as an unprivileged user-session process, and mounting a filesystem on Linux requires privileges that no user or group membership can grant (the headless server gets them from its systemd unit).

The desktop deb, rpm, and arch packages now ship a small privileged helper (`/usr/libexec/rsplayer-mount-helper`) that the app invokes through **pkexec/polkit** when mounting or unmounting:

- **No password prompts**: the bundled polkit policy authorizes users with an active local session automatically — the same model udisks uses for removable media. Mount, unmount, and the automatic re-mount of saved shares at app startup all just work.
- **Narrow by design**: the helper is the only privileged part and it only mounts/unmounts under `/mnt/rsplayer/`, only accepts the cifs/nfs filesystem types, validates share names and mount options against a whitelist, and receives credentials via stdin so they never appear in the process list.
- Works for both **SMB and NFS**, including shares previously saved from the "Detected Network Mounts" list.
- **Unchanged elsewhere**: the headless server keeps its existing direct mount path, and the sandboxed Flatpak/Snap desktop builds still cannot manage mounts — mount via the system (e.g. `/etc/fstab`) there and the share appears under Detected Network Mounts.

#### Desktop App — "Restart RSPlayer" Actually Restarts ([#26](https://github.com/ljufa/rsplayer/issues/26))

**Settings → Restart RSPlayer** now relaunches the desktop app: the embedded backend shuts down gracefully first (database persisted, port released), then the application starts itself again. Previously the app just closed and had to be started again by hand (on the headless server nothing changes — it exits and systemd respawns it, as before).

### Installation & Updates

#### apt and dnf Package Repositories

RSPlayer's Linux packages are now served from a self-hosted, GPG-signed package repository at [ljufa.github.io/rsplayer-pkg](https://ljufa.github.io/rsplayer-pkg) — an apt repo for Debian/Ubuntu/Raspberry Pi OS and a dnf/yum repo for Fedora & friends, covering both the headless server (`rsplayer`, all architectures) and the desktop app (`rsplayer-desktop`, x86_64).

- `install.sh` and `install_desktop.sh` now add the repository and install through the system package manager, so after a one-time install **updates arrive with regular system updates** — `sudo apt upgrade` / `sudo dnf update` — no more re-running the install script for every release.
- **Existing installations** keep working as-is; re-run the install script once to switch to the repository.
- Direct package download remains as the fallback and is still used for pre-releases, Arch, and distros without apt/dnf.

#### Flatpak — Self-Hosted Repository

The desktop Flatpak is now published in RSPlayer's own GPG-signed Flatpak repository at [ljufa.github.io/rsplayer-flatpak](https://ljufa.github.io/rsplayer-flatpak) (the planned Flathub distribution has been dropped). One command installs it and registers the remote:

```bash
flatpak install https://ljufa.github.io/rsplayer-flatpak/io.github.ljufa.rsplayer.flatpakref
```

- Updates arrive through the normal `flatpak update` flow, with static deltas generated for fast delta downloads and AppStream metadata so the app shows up properly in software centers.
- Free of Flathub's sandbox-policy constraints, the Flatpak now grants **direct ALSA device access out of the box** (`--device=all` — bit-perfect exclusive output to USB DACs with no `flatpak override` needed) plus read-only access to `/media`, `/run/media`, and `/mnt` for music on external drives and host mounts.
- The repository is rebuilt and re-signed automatically on every release by a dedicated workflow.

### Fixes

#### Correct Start Menu Entry for the deb/rpm/arch Desktop Packages

The deb, rpm, and Arch tgz desktop packages installed an auto-generated menu entry that showed up as "rsplayer-desktop" with a generic "System — RSPlayer Desktop" description, filed outside the audio category. All native packages now ship the same entry as the Flatpak and Snap: **RSPlayer** — *Hi-fi music player with bit-perfect playback*, in the Multimedia/Audio menu group, with sensible search keywords (music, hifi, dac, flac, dsd, multiroom). Applies on new installs and upgrades.

### Documentation

- The documentation site now follows the system color scheme — dark docsify theme and a dark banner variant when the browser prefers dark mode.

## v4.6.0 — 2026-07-10

### Features

#### Platform-Aware Playback Defaults

Playback now works on first launch without visiting Settings. On a fresh install RSPlayer detects the platform and packaging environment (Windows, macOS, desktop Linux, Flatpak, Snap, headless systemd server) and picks a working output device and volume control:

- **Windows / macOS**: the system default output device with `Software` volume control at a moderate initial level.
- **Desktop Linux (including Flatpak and Snap)**: the PipeWire output with the `Pipewire` volume control — first launch **adopts** the current system volume instead of changing it (falls back to `Software` gain where no `wpctl`/`pactl` exists).
- **Headless Linux (deb/rpm systemd service)**: the default ALSA device with `Software` volume control.

Fixes along the way:

- First launch with the `Pipewire` volume control no longer resets the system default sink to 0% (muting the whole desktop).
- `Software` volume no longer starts silent at 0 on a fresh install.
- The default volume step is now 5 instead of 0.

Defaults apply only to fresh installs (or unreadable stored settings) — existing configurations are never touched.

### UI Improvements & Fixes

- The **welcome dialog** reflects the new out-of-the-box experience: a "Ready to Play" notice replaces the "Required Setup" warning, the music library is the first step, and picking a DAC directly is recommended for best quality.
- **Confirmation dialogs on the Settings page could render off-screen** depending on screen resolution and scroll position (the buttons became unreachable). Dialogs are now always centered in the viewport. Root cause: a `backdrop-filter` on the page container hijacked `position: fixed` positioning; the background blur moved to the artwork layer itself.
- **Desktop app**: the restart confirmation now explains that the app will close and will not restart automatically — you need to start it again yourself (there is no systemd to bring it back).

### Documentation & Packaging

- The README now has a **"Get it from the Snap Store" button and Flatpak install instructions** for the desktop app, replacing the desktop install script instructions.
- New installation docs section for **desktop app sandbox permissions**: `snap connect rsplayer:alsa` / `rsplayer:removable-media`, and `flatpak override` flags for `/mnt` access and direct ALSA output.
- New documentation banner.

## v4.5.2 — 2026-07-09

> **No update required.** This is a packaging-only release that adds a Snap of the desktop app — it contains no playback, server, or UI changes that affect existing installations. If you already run RSPlayer, there is nothing to gain by upgrading.

### Snap / Snap Store Support (desktop app)

The desktop app is now packaged as a **Snap** for Ubuntu (and other snapd distributions), alongside the existing Flatpak. It ships the same Tauri desktop app under strict confinement; the headless server keeps its deb/rpm/tgz/Docker channels. Packaging lives in `PKGS/snap/` with the manifest at `snap/snapcraft.yaml`.

```bash
sudo snap install rsplayer
sudo snap connect rsplayer:alsa             # bit-perfect direct ALSA output to USB DACs
sudo snap connect rsplayer:removable-media  # music on external/removable drives
```

- **Strict confinement** with the `gnome` extension. Interfaces: `audio-playback` (PipeWire/PulseAudio), `alsa` (direct `hw:` output — connect manually for bit-perfect), `network`/`network-bind` (embedded server, internet radio, multiroom), `mpris` (media keys, matching the `org.mpris.MediaPlayer2.rsplayer` bus name), `home` and `removable-media` for the music library.
- **Sandbox-aware behavior** (same as the Flatpak): inside the snap, network-share mounting and system power actions are hidden — detected via the `SNAP_NAME` environment. Music is readable from `~/Music`, and from removable drives once `removable-media` is connected. App data lives in `~/snap/rsplayer/current/.config/rsplayer`.
- **PipeWire in the sandbox**: the "Pipewire" playback device is offered through the PulseAudio compatibility socket, with `pactl` staged so the PipeWire volume control stays available. Bit-perfect exclusive ALSA output to USB DACs works once the `alsa` interface is connected.
- **Host compatibility**: the bundled WebKitGTK is kept off `xdg-desktop-portal` (via `GTK_USE_PORTAL=0` plus GIO's non-portal network monitor and proxy resolver), so the webview loads on hosts where the portal cannot verify snap-confined callers. Targeted at Ubuntu; verified working on non-Ubuntu hosts too.
- **Build & release**: a new `build_snap` job in `cd.yml` builds the snap on each release and, on tags, uploads it to the Snap Store `candidate` channel (promote to `stable` after a smoke test). New cargo-make tasks for local packaging work: `build_snap`, `install_snap`, and `run_snap`.

## v4.5.1 — 2026-07-08

> **No update required.** This is a packaging-only release for Flatpak support — it contains no playback, server, or UI changes that affect existing installations. If you run v4.5.0, there is nothing to gain by upgrading.

### Flatpak Support (desktop app)

The desktop app is now packaged as a Flatpak under the ID `io.github.ljufa.rsplayer` (packaging lives in `PKGS/flatpak/`).

- **App identifier** changed from `com.rsplayer.desktop` to `io.github.ljufa.rsplayer` (a GitHub-verifiable ID). The MPRIS bus name is now `org.mpris.MediaPlayer2.rsplayer`.
- **Sandbox-aware behavior**: inside the Flatpak sandbox, network-share mounting and system power actions are hidden (they need privileges the sandbox never grants). Music is readable from `~/Music` and removable drives/mounts (`/media`, `/run/media`, `/mnt`); other folders can be granted with Flatseal. Note that symlinks only resolve if their target is also granted.
- **PipeWire in the sandbox**: the PipeWire playback device is offered via the runtime's PulseAudio compatibility layer, and the PipeWire volume control falls back to `pactl` where WirePlumber's `wpctl` is unavailable (native installs are unchanged and still prefer `wpctl`). Bit-perfect exclusive ALSA output to USB DACs works normally.
- **Release workflow** now pre-builds the web UI once and feeds it to the offline Flatpak build.
- New cargo-make tasks for local packaging work: `build_flatpak` (build + install from the working tree), `run_flatpak`, `flatpak_bundle` (single-file bundle for testing on other machines), and `flatpak_cargo_sources`.

## v4.5.0 — 2026-07-05

### Features

#### Synchronized Multiroom Playback (beta)

RSPlayer can now play the same music on several devices at once, synchronized to a few milliseconds — with **no external software** (Snapcast, Roon, etc.) and no cloud service. Every RSPlayer instance on the LAN discovers the others automatically, and any of them can stream its playback to the rest. A typical setup: a Raspberry Pi + USB DAC in the living room, another in the kitchen, and a desktop in the office, all grouped from the web UI and playing in sync. Full guide: [Multiroom Playback](multiroom.md).

**Setup and grouping**

- Enable it per device in **Settings → Multiroom**, give each a room name, and restart. Each device generates a permanent cryptographic identity on first start, so groups survive restarts and IP-address changes.
- On the **player page**, a **Multiroom** panel lists discovered rooms; toggling a room on makes it a **follower** of the current device (the **leader**). Followers can join cleanly in the middle of a running track.
- While grouped, a follower's transport controls are disabled (the leader drives play/pause/next/seek), but **volume and DSP/EQ stay per-room** — each room applies its own correction to the received stream. Leaving is one click from either side, and a lost connection returns a follower to standalone automatically.

**How it stays in sync**

- **Discovery** uses mDNS (the zero-config mechanism AirPlay/Chromecast use); transport is **[iroh](https://www.iroh.computer/)** QUIC, dialed by device identity rather than IP. All traffic is end-to-end encrypted and never leaves the LAN.
- The leader decodes each track **once** and tees the raw PCM (source rate, pre-DSP) before its own processing, so every follower runs the audio through its own pipeline (resample, EQ, volume, visualizer). Loudness-normalization gain is carried from the leader. Audio travels as 16-bit PCM (~1.4 Mbit/s per follower at 44.1 kHz stereo); 16-bit sources cross the wire losslessly, and the leader's local playback is always untouched.
- Three mechanisms hold the group together: **NTP-style clock synchronization** (sub-millisecond on a LAN), **scheduled playback** (every chunk carries the exact instant it must reach the speakers), and continuous **drift correction** (inaudible time-stretching to track each DAC's real position). In practice rooms align to single-digit milliseconds and stay locked for arbitrarily long sessions.

**Networking:** requires UDP between devices — RSPlayer's fixed sync port is **UDP 47800**, plus mDNS on **UDP 5353**. See the doc for firewalld/ufw/iptables snippets.

**Known limitations:** DSD tracks play on the leader only (they can't traverse the PCM chain); there is no gapless playback while grouped (each track starts a new synchronized session); low-power devices (e.g. Pi Zero) spend noticeable CPU as followers. Works across any mix of Linux, macOS, and Windows.

> **Beta.** Sync quality depends on factors outside RSPlayer's control (audio-driver latency reporting, Wi-Fi APs, device firewalls). If it misbehaves, please [open an issue](https://github.com/ljufa/rsplayer/issues/new?template=multiroom_report.md) with the details listed in the doc.

#### ASIO Output on Windows

Windows builds now support **ASIO** in addition to WASAPI. Installed ASIO drivers appear as `… (ASIO)` entries in Settings → Audio interface and provide exclusive, low-latency, bit-perfect output; the driver's own control panel governs its buffer size and sample rate. The device selection encodes the host as an `asio:` prefix on the stored device name, so the rest of the pipeline is unchanged. Both local playback and multiroom-follower playback route through the selected host. Windows release binaries are linked against the Steinberg ASIO SDK (downloaded at build time — see `docs/build.md`); ASIO is a trademark and software of Steinberg Media Technologies GmbH.
## v4.3.0 — 2026-07-03

### Bug Fixes

#### Song Endings Cut Off by up to the Ring Buffer Length

When a song finished naturally, the audio output was paused immediately, discarding whatever was still queued in the ring buffer — with the default `ring_buffer_size_ms` of 1000 that meant the last ~1 second of every track was never played. The output now **drains** the ring buffer at the natural end of a song before pausing, so tracks play out fully. Skipping tracks and stopping remain instant (drain aborts immediately on a stop request, on output errors, or after a safety deadline).

#### Play/Pause Broken After Queue Finishes

The play/pause toggle used the internal stop flag to decide between play and pause. After the queue finished naturally the flag was stale, so the first press of play/pause did nothing and only the second press restarted playback. Playback state is now derived from the actual playback thread (`is_finished()`).

Related hardening in the same area: sending `Play` while already playing no longer spawns a second concurrent playback thread writing to the same device, and `play_from_beginning` now defensively stops any running playback first.

#### Silent Audio Drop on Stalled Output

If the audio device stalled without reporting errors (e.g. suspended/hung USB device), ring-buffer writes timed out after 1 second and the unwritten samples were silently discarded while decoding continued — playback degraded into silent sample-dropping. A write timeout is now treated as an output error and flows into the existing reopen/retry machinery.

#### Queue Search Pagination Returned Wrong Pages and Totals

With a search term active, queue pagination applied the offset to the *unfiltered* queue and reported the total size of the whole queue instead of the match count. Paging through search results could skip or duplicate entries. The filter is now applied before offset/limit and the reported total is the exact number of matches. Additionally, 1–2 character search terms now actually filter (previously they were silently ignored), and the *Load more* button is hidden when there are no further results.

#### Saved External Mount Not Shown Until Page Refresh (Settings)

Clicking **Save** on a detected external network mount persisted it on the backend, but the managed-mounts and music-directories lists on the Settings page kept rendering the stale settings snapshot fetched at page load. The page now re-fetches settings when the external-mounts event arrives, so the saved mount appears in the lists immediately.

#### Like Button Icon Not Updating (Player Page)

Liking/unliking the current song persisted the change but the heart icon only updated after a track change or page reload. The backend now re-broadcasts the current song with fresh statistics after a like/dislike affecting it, so all connected clients update the icon immediately.

#### VU Meter Fixes

- The meter was permanently lost for the rest of the song when the audio output was reopened after a write failure or a sample-rate fallback. It now survives output reopens.
- With software volume control the meter scaled peaks linearly by `vol/255` although the volume range is 0–100 and the applied gain is cubic — the meter read ~2.5× too low and tracked the wrong curve. It now applies the same cubic `(vol/100)³` gain as the output path, and shows source amplitude when a hardware volume control is active (hardware attenuation happens after the DAC and is not visible to a digital meter).

#### Audio Format Info Missing Until Next Track ("No file playing")

Opening the web UI while a song was already playing showed "No file playing" in place of the codec / bit-depth / sample-rate line (and no loudness info) until the next track started, because the player info event is only broadcast when decoding begins. The server now caches the current player info and sends it to clients on connect, so the format line is populated immediately.

#### Broken Artwork on "Most Played" and "Liked" Cards

The Favorites cards on the Playlists page showed broken-image icons: the backend sent the image as `/artwork/{id}` and the frontend prefixed `/artwork/` again, producing a `/artwork//artwork/{id}` request that 404'd. The backend now sends the bare artwork id, consistent with album cards.

#### Queue Reorder Acted on the Wrong Song in Filtered Views

With a queue search filter (or Focus view) active, drag-and-drop reordering and **Play Next** computed absolute queue positions from the filtered list — so they silently moved the *wrong* song. The move commands are now addressed by song id instead of queue index, which is correct in any view. Covered by new unit tests.

#### Missing-Artwork Placeholder Invisible on Light Themes

The "no album art" placeholder was drawn in white at 15% opacity, making it essentially invisible on light themes. It now uses a theme-agnostic mid-tone with an indigo spindle accent that reads on both light and dark card backgrounds.

#### Playback Robustness

- An audio device whose default sample format is unsupported (e.g. `U8`, `F64`) caused a panic in the playback thread; it now returns an error through the normal fallback/retry path.
- An ICY radio stream advertising `icy-metaint` whose metadata extraction failed caused a panic; it now falls back to a plain (metadata-less) stream reader.
- The state-persistence task now exits cleanly when the event channel closes (previously it busy-looped at 100% CPU) and logs when it lags behind the event stream.
- Removed the "Playing" / "Playback paused" toast that appeared on every automatic track transition — playback state is already visible in the UI; error notifications are unchanged.

### Improvements

- **Faster song lookup in large queues** — playing or removing a song by id deserialized every queue entry. A byte-level prefilter now skips non-matching entries without parsing, making play-by-click near-free on multi-thousand-song queues.
- **Faster queue clear/replace** — clearing and replacing the queue removed entries one by one; they now use the database's native keyspace clear, and bulk inserts go through a single write batch.
- **Higher-quality EQ on resampled output** — when resampling to an integer device format, the equalizer and VU meter processed already-converted integer samples (double quantization). They now run in the f32 domain before the final conversion.

### Visual Identity

- **New logo** — an analog VU-meter mark ("Meter") replaces the old RSP lettering, with a single SVG master (`docs/_assets/logo.svg`) driving every asset.
- **README banner** — light/dark wordmark lockups (text converted to vector paths, so they render identically everywhere) shown via GitHub's theme-aware `<picture>` switching.
- **Documentation site** — the docsify sidebar now shows the banner lockup, the site has a favicon, and the landing page title states what RSPlayer is instead of "Home".
- **Application icons** — all desktop/mobile icon sets (Linux PNGs, Windows `.ico` + Store logos, macOS `.icns`, Android/iOS) regenerated from the new mark via `cargo tauri icon`, plus a new multi-resolution web UI `favicon.ico`.

### Internal

- Deduplicated ~150 lines of device-probing code (`find_device_rate`, `find_device_channels`, `fallback_rate_candidates`) that existed in both `alsa_output.rs` and `device_capabilities.rs`; `device_capabilities.rs` is now the single implementation.
- Removed an unnecessary `unsafe impl Send for PlaybackResult` and a dead `BrowseItem::Station` variant in the radio page.
- Random-mode history index widened from `u16` to `u32` (no more silent wrap after 65k skips) with endian-stable keys.
- Consolidated duplicated last-played-time parsing in `PlayerService`.
- Fixed a latent test-harness bug where the queue test database directory was deleted while still open, masking database errors in tests.

---

## v4.2.0 — 2026-06-30

### New Features

#### Windows Support (experimental)

RSPlayer now builds and runs on Windows. Two artifacts are produced:

- **Headless server** (`rsplayer_windows_amd64.exe`) — a standalone executable you can run directly from a terminal or schedule as a Windows service. No installation needed.
- **Desktop installer** (`rsplayer-desktop_windows_amd64.exe`) — an NSIS installer that bundles the Tauri desktop app and automatically installs [WebView2](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) if it is not already present (included with Windows 10/11 and Edge).

Audio output uses WASAPI via `cpal`. The web UI is served at `http://localhost:8000` and works in any browser (see troubleshooting.md if Edge shows a blank page — this is an Enhanced Security Mode issue, not an RSPlayer bug).

The CRT is statically linked (`-C target-feature=+crt-static`) so the binary has no dependency on `VCRUNTIME140.dll`.

Platform limitations on Windows: network share mounting, ALSA/PipeWire volume, IR remote, system poweroff/reboot, and firmware USB integration are unavailable.

#### Media Key Bindings in Desktop App

The desktop application now registers with the OS media session, so hardware media keys and OS-level controls (lock screen, Bluetooth headset, keyboard media row) work out of the box:

| Key / Event | Action |
|---|---|
| Play / Pause / Toggle | Toggle play/pause |
| Next | Next track |
| Previous | Previous track |
| Stop | Stop |
| Set volume | Set volume (0–100) |

On **Linux** this uses MPRIS2 (D-Bus), on **macOS** the native MediaRemote framework, and on **Windows** the GlobalSystemMediaTransportControls API — all via the `souvlaki` crate. The media session is registered for the lifetime of the app; no configuration is needed.

#### Remote Access URL in Desktop Settings

When running as a desktop app, the Settings page now shows a **Remote access** link below the version string. It displays the machine's local network address (e.g. `http://192.168.1.42:8000`) so you can open the web UI from a phone or another device on the same LAN without having to look up the IP manually.

### Improvements

#### UX — First-Time Setup and New-User Guidance ([#20](https://github.com/ljufa/rsplayer/issues/20))

Several changes improve the out-of-the-box experience for new users, especially on the desktop app.

**Welcome modal expanded with setup steps**

The first-time welcome modal now walks through a structured setup checklist:

1. **Audio Device** (required) — direct link to Settings to select a playback device.
2. **Music Library** (required) — configure local or network music directories.
3. **Network Mounts** (optional, shown only on Linux/ALSA builds) — brief explanation that network share configuration is only available in the headless server install.
4. **Internet Radio** (optional, shown only where supported) — explains that internet radio requires a network-connected server build and is unavailable in the desktop app.
5. **Start Listening** — confirms setup is complete.

This directly addresses the confusion reported in [#20](https://github.com/ljufa/rsplayer/issues/20): users installing the desktop app before the server expected radio stations and network mounts to work, but those features are only available in the headless server.

**UI preferences moved from browser localStorage to backend database**

Theme, visualizer style, background image toggle, and the "welcome shown" flag are now stored in the backend database via the existing settings API, rather than `localStorage`. This fixes the welcome modal never appearing in the Tauri desktop app, where the webview does not reliably persist `localStorage` across restarts. Preferences are now fully synchronized with the server and survive app restarts on all platforms.

**Radio — Favorites empty state now guides users to browse**

When the Favorites tab is empty, the Radio page now shows a descriptive empty state pointing to the Top/Country/Language/Search tabs instead of a blank list. Previously the empty state never rendered at all because the loading flag was not cleared for empty favorites.

#### Remote Access URL — Copy Button and Improved Description

The remote access URL shown at the bottom of the Settings page (desktop mode) has been improved:

- The URL is now displayed as **plain text** instead of a clickable link — clicking the link previously redirected the Tauri webview away from the app.
- A **copy button** (clipboard icon) is shown next to the URL for easy copying to another device.
- The description now reads *"Open on another device (phone, tablet, browser):"* to make the purpose immediately clear.

#### Desktop App — Default Port Changed to 8001

The desktop application now starts on port **8001** by default (previously 8000). This avoids an accidental port conflict if the standalone headless server binary is also run on the same machine without a custom `PORT` environment variable — both previously defaulted to 8000. The server install (deb/rpm/systemd) continues to use port 80 via the `env` file and is unaffected.

### Internal / Build

- **cpal upgraded to 0.18.1** — the audio output library has been updated to 0.18.1. The fork's custom patches (DSD native output, ALSA buffer-size constraint fix, high-sample-rate support) have been rebased onto the new branch (`v_0.18.1_patched`).
- **Cross-platform signal handling** — `tokio::signal::unix` (`SIGTERM`) is now wrapped in `#[cfg(unix)]` so the server crate compiles cleanly on Windows. On non-Unix platforms the terminate-signal future resolves never (`std::future::pending`), and Ctrl+C continues to work via `tokio::signal::ctrl_c` on all platforms.
- **Windows CI job** (`build_desktop_windows`) added to `cd.yml`. Runs on `windows-latest`, installs `tauri-cli`, builds the headless `.exe` and the NSIS installer, and uploads both as release artifacts. Dispatch target `windows` is available alongside `macos`, `all`, and the Linux per-arch targets.
- **Comparison table** in `README.md` extended with Language, Playback engine, OS support, and Native desktop app variant rows.

---

## v4.1.0 — 2026-06-23

### New Features

#### Configurable Bind Address

The server's listen address is now controlled by the `BIND_ADDR` environment variable (default `0.0.0.0`). Previously the address was hardcoded to bind on all interfaces. Setting `BIND_ADDR=127.0.0.1` restricts the server to loopback only — useful when running behind a reverse proxy or in an environment where external exposure is undesirable.

The variable is present in `/opt/rsplayer/env` with its default value and is applied consistently to the HTTP listener, the HTTPS listener, and the degraded-mode fallback server.

### Improvements

#### Desktop Mode — Settings Page Cleaned Up

Two settings sections are now hidden when the desktop app is running:

- **RSPlayer firmware control channel** (USB section) — irrelevant on a desktop host that has no attached RSPlayer firmware.
- **System** (power controls — Restart RSPlayer, Restart system, Shutdown) — these system-level commands target the headless server use-case; they have no meaning in the desktop context.

The version string that was previously embedded inside the System section is now shown unconditionally at the bottom of the settings page, so it remains visible in all modes.

The desktop app now sets the `RSPLAYER_DESKTOP` environment variable at startup, which the backend reads and exposes as the `desktop_mode` flag in the `Settings` response. The web UI uses this flag to conditionally render the sections above.

### Internal / Build

- `composition_root::build()` renamed to `build_app_container()` for clarity.
- New `run_desktop_dev` Makefile task: builds the release UI, copies `loading.html`, and runs `cargo tauri dev` — a single command for local desktop development iteration.
- `install.sh`: downloaded package files are now `chmod 644` after a successful download, ensuring consistent permissions across package managers.
- Removed a stale `#[allow(clippy::redundant_pub_crate, clippy::too_many_lines)]` attribute from `main.rs`.

---

## v4.0.1 — 2026-06-19

### New Features

#### Desktop Arch Linux Package

RSPlayer Desktop is now available as a `.tgz` package for Arch Linux (and derivatives like Manjaro):

- `rsplayer-desktop_<ver>_amd64.tgz` is produced alongside the existing deb and rpm desktop packages.
- The tarball includes the `rsplayer-desktop` binary, a `.desktop` entry, and icons for 32px, 128px, and 256px.
- A `PKGBUILD` and install script are placed alongside the tarball for users who prefer to build from source or inspect the dependency list.
- `install_desktop.sh` detects Arch-based distros, installs runtime dependencies (`webkit2gtk-4.1`, `gtk3`, `libappindicator-gtk3`, `librsvg`, `alsa-lib`), extracts the tarball, and updates the icon cache.

Platform coverage:

| Platform | Architectures | Package Format |
|----------|--------------|----------------|
| Linux | x86_64 | `.deb`, `.rpm`, `.tgz` |
| macOS | Apple Silicon, Intel | `.dmg` |

#### New Desktop Installer Script

A new `install_desktop.sh` script is the recommended way to install the desktop application on any supported platform. It auto-detects the distribution, downloads the correct desktop package from the latest GitHub release, and installs it with the appropriate package manager — separate from `install.sh` (which remains the headless server installer).

### Bug Fixes

#### Desktop Packages Missing Icons (deb/rpm)

The `tauri.conf.json` was missing the `icon` field in the `bundle` section. Without it, Tauri's bundler did not include any icon files in the generated `.deb` and `.rpm` packages, so the application appeared without an icon in the system menu. Fixed by adding `icons/32x32.png`, `icons/128x128.png`, `icons/128x128@2x.png`, and `icons/icon.png` to the bundle configuration.

#### Desktop App — "asset not found: loading.html"

The desktop application referenced `loading.html` (the startup splash screen) from Tauri's `frontendDist`, but the file was never copied into the frontend distribution directory. The `bundle_desktop_release` Makefile task now copies `crates/desktop/loading.html` to `dist/web-ui/` before invoking `cargo tauri build`.

#### Server Installer — Ubuntu Downloading Desktop Package

`install.sh` was downloading the desktop `.deb` (`rsplayer-desktop_*.deb`) instead of the server `.deb` (`rsplayer_*.deb`) on Ubuntu/Debian systems because the grep pattern `_<suffix>.deb` matched both asset names. The asset filter now explicitly excludes paths containing `/rsplayer-desktop_`.

### Internal / Build

- The `bundle_desktop_release` Makefile task now uses absolute paths (`$(pwd)/../../...`) and runs the tarball creation in a subshell, preventing working-directory changes from breaking subsequent commands.
- CI job name updated to reflect the additional arch tgz output.

---

## v4.0.0 — 2026-06-18

### New Features

#### Desktop Application (Tauri)

RSPlayer now ships as a standalone desktop application alongside the headless server:

- **Native window** built with [Tauri 2](https://v2.tauri.app/) — deb and rpm packages for Linux (`rsplayer-desktop_*_amd64.deb`, `rsplayer-desktop-*.x86_64.rpm`), and a DMG for macOS.
- The desktop app embeds the same RSPlayer backend (from `crates/server/src/lib.rs`) and runs it as a child tokio task inside the Tauri application process.
- On startup the window shows a loading screen (`loading.html`) while the backend starts up; once the HTTP server is ready it redirects to the web UI.
- Graceful shutdown: closing the desktop window sends a shutdown signal to the backend, triggering a clean database `SyncAll` persistence.
- If the configured port (default `8000`) is already in use, the app probes sequential ports up to `9000` before falling back to an OS-assigned port.
- A new `install_desktop.sh` script detects the platform (Debian/RPM/macOS) and downloads the appropriate desktop package from the latest GitHub release.

The web UI now shows a **"Connecting to server…"** full-screen overlay with a spinner while the WebSocket is not yet connected — essential for the desktop build where the backend starts asynchronously in the same process.

**Desktop is available for:**

| Platform | Architectures | Package Format |
|----------|--------------|----------------|
| Linux | x86_64 only | `.deb`, `.rpm` |
| macOS | Apple Silicon, Intel | `.dmg` |

> The headless server packages (`rsplayer_*` — deb, rpm, Arch tgz, raw binary) continue to be produced for all architectures and are unaffected.

### Internal / Build & Release Pipeline

#### Packaging overhaul — standard tooling instead of hand-rolled scripts

The release pipeline was simplified and made more robust:

- **Version single source of truth** moved from `Makefile.toml` to `[workspace.package]` in the root `Cargo.toml`. `cargo-deb`, `cargo-generate-rpm`, `cargo-packager` and the application itself (`env!("CARGO_PKG_VERSION")`) all read it natively. CI fails fast if a release tag doesn't match the workspace version.
- **RPM packages** are now built with `cargo-generate-rpm` (declarative config in `crates/server/Cargo.toml`) instead of a hand-rolled `rpmbuild` spec-template pipeline. The old `PKGS/rpm/rsplayer.spec.in` was removed. Install/uninstall scriptlets and file lists are unchanged.
- **macOS** server builds (`rsplayer_darwin_arm64`/`rsplayer_darwin_amd64`) and desktop DMGs are now built **natively on GitHub macOS runners**. The osxcross-based darwin cross-compilation Docker images and entry-point scripts were removed.
- **All server packages** and raw binaries keep their previous release asset name patterns; `install.sh` and the Docker publish flow are unaffected.

#### Docker Builder Image Consolidation

- The separate `rsplayer-backend-builder` and `rsplayer-ui-builder` Docker images are merged into a single `rsplayer-builder` image (`docker/Dockerfile.builder`), which includes everything needed for both the web UI and backend/desktop builds (Rust with wasm32 target, Node.js, Tailwind CLI, cross, cargo-deb, cargo-generate-rpm, cargo-packager, tauri-cli, dioxus-cli, cargo-make, and all Linux desktop/WebKit dev libraries).
- The legacy `docker/Dockerfile.backend` was removed.
- All darwin cross-compilation images (`cross-aarch64-apple-darwin`, `cross-x86_64-apple-darwin`) were removed from `build-images.yml`.

#### CI/CD Consolidation

- The `cd.yml` workflow was rewritten: it now supports `workflow_dispatch` with per-target selection, verifies the pushed tag matches the workspace version, and produces all release assets (deb, rpm, Arch tgz, binary) via the new `cargo make package_linux_release` task.
- A new `build_desktop_linux` job produces deb+rpm desktop packages via Tauri.
- The legacy `copy_remote_mac` Make task was removed (macOS builds are now done natively).

### Improvements

#### Server Refactored for Embedding

The server binary logic was extracted from `main.rs` into a new `lib.rs` (`crates/server/src/lib.rs`) exposing a public `run_backend()` function. This allows the desktop application (and any future embedders) to start the server as a library rather than spawning a subprocess. The `build.rs` that previously parsed the version from `Makefile.toml` and embedded `index.html` via a manual `include_str!` was removed — the version now comes from `env!("CARGO_PKG_VERSION")` and `index.html` is served directly from the `RustEmbed`-based `StaticContentDir`.

#### Rust Edition 2024

The `crates/desktop` crate uses the Rust 2024 edition. The server and other workspace crates were updated to edition 2024 as well.

#### Rustfmt Line Width Extended

The project-wide `max_width` was increased from 120 to 140 characters.

#### Documentation Site Overhaul

- New **logo** (`docs/_assets/logo.svg`) with an engraved "RSP" hexagon design.
- Docsify theme switched from `buble` to `vue`, with updated styling for logo placement and inline images.
- **Full-text search** plugin (`docsify-search`) added to the documentation site.
- **Image zoom** plugin (`docsify-zoom-image`) added.
- `installation.md` rewritten with a supported-platforms table (Server vs Desktop per architecture), explicit release filename suffixes, and separate macOS server/desktop instructions.

### Removals

- **Darwin cross-compilation infrastructure** — `docker/Dockerfile.cross-aarch64-apple-darwin`, `Dockerfile.cross-x86_64-apple-darwin`, `docker/darwin-entry.sh`, and `docker/darwin-x86_64-entry.sh` removed (macOS is now built natively).
- **`PKGS/rpm/rsplayer.spec.in`** — replaced by `cargo-generate-rpm` declarative config in `crates/server/Cargo.toml`.

---

## v3.5.5 — 2026-05-30

### Bug Fixes

#### Library/Artists — Orphaned Album Entries Left After File Deletion

Removing music files from disk and running "Update Library" (incremental scan) left empty album entries in the artist view. The tracks were correctly removed from the database, but the album record was never cleaned up — albums with zero songs remained visible in the Library/Artists tree with no playable content.

**Root cause:** When the scanner detected a file was deleted, it only removed the entry from the `songs` keyspace. The corresponding `albums` keyspace was never updated: the album's `song_keys` list retained the deleted track's file path, and albums that became empty were never deleted.

**Fix (two parts):**

1. **Per-track album cleanup during scan** — Before deleting a song from the database, the scanner now reads its metadata, removes the file path from the owning album's `song_keys`, and deletes the album entry if `song_keys` becomes empty. This handles all future incremental scans.

2. **One-shot migration for existing databases** — On first startup after upgrading to 3.5.5, `MetadataService::new()` runs a migration that iterates every album in the database, strips any `song_keys` entries referencing songs that no longer exist, and removes albums that become empty. A persistent marker is stored in the `_migrations` keyspace so this runs exactly once.

> ⚠️ **Action required:** The migration runs automatically on first startup. No manual rescan is needed — existing orphaned albums will be cleaned up immediately. Users who prefer to trigger a full rescan (Settings → Rescan — Full) will also see the same result.

---

## v3.5.4 — 2026-05-29

### Internal / Architecture

#### Project Structure Restructured — Flat to `crates/` Layout

The source tree has been reorganized from a flat list of crate directories to a standard `crates/` workspace layout:

| Before | After |
|--------|-------|
| `rsplayer_backend/` | `crates/server/` |
| `rsplayer_playback/` | `crates/playback/` |
| `rsplayer_metadata/` | `crates/metadata/` |
| `rsplayer_hardware/` | `crates/hardware/` |
| `rsplayer_config/` | `crates/config/` |
| `rsplayer_dsp/` | `crates/dsp/` |
| `rsplayer_wire/` | `crates/wire/` |
| `rsplayer_api_models/` | `crates/api_models/` |
| `rsplayer_web_ui/` | `web-ui/` (workspace member) |

Every crate's internal module structure and public API are unchanged — this is purely a file-system reorganization. All `Cargo.toml` workspace paths, `Cross.toml` volume mounts, and CI workflow paths have been updated to match.

#### `build.rs` for Version Propagation

Version is now centralized in `Makefile.toml` (`RELEASE_VERSION`) and propagated into the server binary at compile time via a `build.rs` in `crates/server/`. The old `rsplayer_backend/build.rs` has been removed. The build script also embeds `index.html` from the UI release build directly into the server binary.

#### Makefile and CI Consolidation

- `Makefile.toml` streamlined — build tasks reorganized, redundant targets removed.
- `web-ui/Makefile.toml` removed; web UI tasks merged into the root `Makefile.toml`.
- CI/CD workflow updated for the new directory layout (`crates/server/`, `web-ui/`).
- Docker images and `Cross.toml` updated with corrected paths.

#### `filters.rs` Refactored

The biquad filter implementation in `crates/dsp/src/filters.rs` received a structural cleanup — coefficient computation was factored into reusable methods, and shared math was deduplicated across filter types.

### Improvements

#### Frontend Cross-Arch Build Support

Player page now supports a `cross_arch_build` feature toggle that allows disabling platform-specific widget rendering, making the frontend buildable for broader WASM targets.

---

## v3.5.0 — 2026-05-22

### New Features

#### macOS Build Target Support (Apple Silicon + Intel)

RSPlayer now has cross-compilation targets for macOS:

- `aarch64-apple-darwin`
- `x86_64-apple-darwin`

Build and release pipeline support was added across `Cross.toml`, custom cross Docker images, and GitHub Actions. Tag releases now produce darwin binary artifacts alongside Linux outputs.

### Improvements

#### Software Volume Control Path

A new software volume backend (`VolumeCrtlType::Software`) was added and integrated end-to-end:

- New software gain volume device with `0..100` range and 5-step increments.
- Software volume level is shared via atomic state and initialized from saved settings at startup.
- PCM attenuation is applied in the output callback using a perceptual cubic curve `(vol/100)^3`, so volume changes take effect with output-buffer latency instead of ring-buffer latency.
- Volume-control options are now platform-aware in settings. Linux keeps ALSA/Pipewire/software/off options (based on build features); non-ALSA builds expose software/off.

#### Non-Linux Audio Device and Settings UX

- Backend now enumerates output devices via `cpal` when ALSA is not enabled and exposes a stable `System Default` output entry.
- Settings UI now consumes backend-provided available volume control types instead of hardcoded enum iteration.
- ALSA-only controls (for example, ALSA buffer size) are hidden when ALSA is unavailable.
- Changing audio card now auto-selects the first PCM device to avoid empty output-device names.

#### CI/CD and Tooling for Darwin Targets

- Added darwin targets to release workflow matrix.
- Linux packaging remains unchanged (`.deb`, `.rpm`, `.tgz`), while darwin targets publish binary artifacts only.
- Added two new builder-image jobs in `build-images.yml`:
  - `rsplayer-cross-aarch64-apple-darwin`
  - `rsplayer-cross-x86_64-apple-darwin`
- `build_release` now applies `--no-default-features` only for darwin targets.

### Bug Fixes

#### Network Mount Responsiveness on Unavailable Shares

Network-mount behavior was hardened to avoid long blocking stalls when remote storage is unavailable:

- NFS mounts now use bounded retry/timeout options (`soft,timeo=50,retrans=2`).
- SMB mounts now preflight TCP connectivity to port 445 with a short timeout and mount with `soft` behavior.

These changes significantly reduce the time spent waiting on unreachable network shares and improve overall player responsiveness.

#### Platform Compatibility and Runtime Safety

- Mount service is now Linux-specific, with a non-Linux stub implementation to keep non-Linux builds functional.
- Network mount management UI is hidden when mounts are not supported by the running platform.
- Poweroff/reboot commands now return a user-facing error notification on non-Linux platforms instead of attempting unsupported system commands.
- Rustls provider initialization was made explicit (`ring` default provider install) to match `axum-server` TLS configuration.
- Database persistence on shutdown was tightened from `SyncData` to `SyncAll`.

#### Metadata Scanning on 32-bit Architectures

Fixed a crash when scanning large audio files (> 2 GB) on 32-bit ARM targets (`arm-unknown-linux-gnueabihf`, `armv7-unknown-linux-gnueabihf`). The file-size check used `u32` arithmetic that wrapped around, causing the scanner to misclassify valid files as corrupt and abort the scan. The affected field in `metadata_service.rs` is now widened to `u64`.

### Internal / Architecture

#### Symphonia Upgraded to 0.6.0

The audio decoding engine has been updated from the project's custom Symphonia fork (based on 0.5.x) to the official [Symphonia 0.6.0](https://github.com/pdeljanov/Symphonia) release, rebased on top of it.

- The custom patches retained from the fork are:
  - **FLAC channel-count validation** — guards the FLAC decoder against a subframe decode panic when a stream advertises more channels than are present (upstream regression not yet ported to the 0.6.x line).
  - **MP3 demuxer infinite-loop guard** — breaks out of the strict-frame-sync loop after 10 consecutive failures on corrupted streams.
- API changes absorbed internally: `AudioDecoder::decode_ref` / `PacketRef`, new required `FormatReader::media_info`, `SeekTo::Timestamp` rename. These affect only the project's custom APE, DSD, and SACD demuxers/decoders and have no visible effect on playback behaviour.

#### cpal Upgraded to 0.17.3

The audio output library has been updated to [cpal 0.17.3](https://github.com/RustAudio/cpal). The fork's custom patches (DSD native output, ALSA buffer-size constraint fix, high-sample-rate support) have been rebased onto the upstream release tag.

#### CamillaDSP Replaced with Self-Contained Filter Implementation

The [CamillaDSP](https://github.com/HEnquist/camilladsp) library dependency has been removed. RSPlayer only used a small subset of CamillaDSP — biquad filters and a gain stage — and the library unconditionally links `alsa-sys 0.3.x` on Linux, which conflicts with the `alsa-sys 0.4.x` required by cpal 0.17.x.

The DSP subsystem (`rsplayer_dsp`) now contains a self-contained implementation of all required filter types:

- Biquad filters: Highpass, Lowpass, Bandpass, Notch, Allpass, Peaking EQ, High/Low shelf (Q and slope variants), first-order High/Lowpass and shelf variants, Linkwitz Transform.
- Gain filter with linear/dB/mute/invert modes.
- Direct Form II Transposed biquad with subnormal flushing.

Formulas are taken directly from the Audio EQ Cookbook (R. Bristow-Johnson). The public API of `rsplayer_dsp` is unchanged.

This change removes approximately 560 lines from `Cargo.lock` and eliminates the `alsa-sys` version conflict entirely.

#### Cross-Compilation Fix — `libLLVM` in Docker Containers

Fixed a build failure when cross-compiling for ARM targets using the project's custom `ghcr.io/ljufa/rsplayer-cross-*` Docker images. The `libc` build script spawns `rustc` as a subprocess; inside the container `$RUSTC` resolves to the real compiler binary rather than the rustup wrapper, so `LD_LIBRARY_PATH` was never set and the Rust toolchain's `libLLVM.so` could not be found.

`Makefile.toml` now evaluates the active toolchain's sysroot at build time and passes the lib directory into the container via `CROSS_CONTAINER_OPTS`, mounting it at the same host path and setting `LD_LIBRARY_PATH`. No Docker image rebuilds are required.

---

## v3.0.0 — 2026-05-05

### Breaking Changes

#### Firmware Protocol — Binary Wire Format (postcard + COBS)

The USB serial protocol between RSPlayer and the hardware firmware has changed from a human-readable text format (e.g. `SetTrack(title|artist|album)\n`) to a typed binary format using [postcard](https://docs.rs/postcard) serialization with COBS framing.

The new protocol is defined in the shared `rsplayer_wire` crate (a `no_std` library used by both the host and the firmware). All messages are now strongly-typed (`HostToFw` / `FwToHost` enums), length-bounded with `heapless::String`, and framed at up to 256 bytes per packet.

> ⚠️ **Action required:** Firmware must be updated to the matching version that speaks the new binary protocol. Running v3.0.0 against old firmware will result in garbled communication.

---

### New Features

#### Browser Audio Playback

RSPlayer can now stream audio directly to the browser over HTTP, without requiring an ALSA output device on the server. This makes it practical to run RSPlayer on a headless server or NAS and listen through any browser tab.

- Select **Browser** in the audio output dropdown (Settings → Audio Output) to switch to browser playback mode.
- The browser creates a hidden `<audio>` element that fetches tracks via `/music/<path>` and plays them locally.
- The player state (current song, play/pause, progress) continues to be driven by the backend over WebSocket; the browser element follows it.
- RSPlayer engine settings (input buffer, ring buffer, thread priority, ALSA buffer size) are hidden when browser playback is selected, as they are irrelevant in that mode.

#### Typed System Commands Over WebSocket

Volume and power commands from the frontend are now sent as a typed `SystemRequest` enum (`VolUp`, `VolDown`, `SetVol`, `ToggleMute`, `PowerOff`, `RestartSystem`, `RestartRSPlayer`, `SetFirmwarePower`) rather than ad-hoc strings. This closes a class of silent failures where an unrecognised command string would be dropped without feedback.

---

### Internal / Architecture

#### Web Server — warp → axum

The HTTP and WebSocket server has been rewritten from [warp](https://docs.rs/warp) to [axum](https://docs.rs/axum). The external API surface (REST endpoints, WebSocket protocol, static file serving) is unchanged. The new server adds:

- `tower-http` middleware for response compression and CORS.
- Byte-range support for the `/music/<path>` endpoint, enabling browser `<audio>` seeking.
- Cleaner WebSocket connection lifecycle with per-connection IDs and an active-user counter.

#### Composition Root

All service wiring that previously lived inline in `main.rs` has been extracted to `composition_root.rs`. The `AppContainer` struct owns every service and channel; `BuildOutcome::Degraded` captures audio-interface startup failures gracefully instead of panicking.

#### Repository Ports (Trait Abstractions)

`rsplayer_metadata` now exposes its repositories as traits (`AlbumRepository`, `SongRepository`, `LoudnessRepository`, `PlayStatisticsRepository`) behind `Arc<dyn …>` type aliases. Concrete fjall-backed implementations live alongside in-memory fakes (`InMemorySongRepository`, etc.) that can be used in unit tests without a real database on disk.

#### `PlaybackMode` Moved to `rsplayer_wire`

`PlaybackMode` is now defined once in `rsplayer_wire` (the shared `no_std` crate) and re-exported from `api_models`. This eliminates the duplicate definition that previously existed between the host API models and the firmware protocol.

---

## v2.9.6 — 2026-04-27

### Bug Fixes

#### Library/Artists — Albums with Common Names Disappear (e.g. "Greatest Hits")

Artists who had only one album with a common title (such as "Greatest Hits", "Best Of", or any name shared by multiple artists) were invisible in the Library/Artists view. Artists with multiple albums were shown, but the commonly-named album was missing from their list.

**Root cause:** The album database key was derived solely from the normalised album title (`normalize_name(album)`). Every artist whose album shared a title wrote to the same key, with the last-scanned artist overwriting all previous entries. Artists whose only album was overwritten ended up with zero DB entries and therefore never appeared in the artist list.

**Fix:** The album key is now artist-qualified: `normalize_name(artist)|normalize_name(album)`. Each artist's albums occupy their own key namespace, so "Greatest Hits" by Happy Mondays and "Greatest Hits" by Yello are stored and retrieved independently.

> ⚠️ **Action required:** A full library rescan (Settings → Rescan — Full) is required after upgrading to rebuild the album database with the new keys. Without it, the artist and album views will remain empty.

Additional related fixes included in this change:

- `find_by_artist` now sets `album.id` from the DB key (previously only the value was read, so the compound key was never propagated to callers).
- Genre and decade song lookups in the queue handler now use `album.id` instead of `album.title` when resolving albums, preventing the same collision for those code paths.
- `MetadataLibraryItem::Album` gains an `id` field (backward-compatible, `serde(default)`) that carries the compound DB key to the UI, so all album operations (expand, queue, load) use the correct key rather than the display title.

#### WebSocket Broadcast Channel Overflow During Large Library Scans

When scanning a large library, the backend sent one `MetadataSongScanned` progress event per file. With the top-level broadcast channel capacity of 20, the channel saturated almost immediately. Any `MetadataLocalItems` response (e.g. the artist list) sent while the channel was full was silently dropped by Tokio's broadcast receiver, leaving the Library/Artists page stuck in a loading state even though the data was correctly in the database. Users with large libraries on slow storage (e.g. Samba network shares) were most affected.

- Scan progress events now fire every 100 files instead of every file, matching the existing flush cadence.
- Broadcast channel capacity increased from 20 to 64 as a secondary defence against burst overflow.

### Improvements

#### Album Release Year — Year Only

Album entries in the Library/Artists tree previously displayed the full internal timestamp (e.g. `Greatest Hits (1999-01-01 00:00:00 UTC)`). They now show only the year: `Greatest Hits (1999)`.

#### Taller Bottom Player Bar

The footer mini-player bar has increased vertical padding (`py-1` → `py-3`) for a more comfortable tap target and better visual presence.

#### Library Files — No Scroll Reset on Directory Expand

Expanding a directory node in Library/Files and Library/Artists no longer resets the scroll position to the top of the list. The spurious `loading = true` signal write that triggered a full re-render on every expand has been removed.

---

## v2.9.5 — 2026-04-26

### Bug Fixes

#### Metadata Scan Crash — Whitespace-Only Album Tag

Library scans crashed with `key may not be empty` (lsm-tree panic) when a file contained an album tag consisting entirely of whitespace (e.g. `" "` or a non-breaking space). The raw value passed the existing `!a.is_empty()` guard, but `normalize_name` — which strips diacritics, lowercases, and collapses whitespace via `split_whitespace` — reduced it to an empty string. Passing an empty byte slice to `Keyspace::insert` triggered an unconditional panic inside lsm-tree, poisoning the fjall journal lock and aborting the scan.

Three guards were added:

- `album_repository::update_from_song`: returns `Ok(())` early if `normalize_name(album)` is empty, skipping albums whose title normalises to nothing.
- `album_repository::find_by_id`: returns `None` early if the normalised key is empty, preventing an empty-key read.
- `song_repository::save`: returns `Err` if `song.file` is empty rather than letting lsm-tree panic, turning an unrecoverable crash into a logged, skippable error.

### Build / CI-CD

#### Containerised CI/CD Pipeline

CI and CD workflows now run entirely inside Docker containers pulled from GHCR, replacing the previous approach of manually provisioning tools on self-hosted runners. Any generic runner with Docker available can now execute the full pipeline.

- **`rsplayer-backend-builder`** — Rust toolchain, `cargo-make`, `cargo-deb`, `cross 0.2.5`, and `docker.io` pre-installed.
- **`rsplayer-ui-builder`** — Rust + wasm32 target, Dioxus CLI, Node.js LTS, and Binaryen pre-installed.
- **Custom cross images** (`rsplayer-cross-armv6/7`, `rsplayer-cross-aarch64`, `rsplayer-cross-x86_64`, `rsplayer-cross-riscv64`) — each extends the matching `cross-rs 0.2.5` base image with the target-arch ALSA and OpenSSL development libraries baked in. This replaces the previous `pre-build` hooks in `Cross.toml`, which were incompatible with Docker-in-Docker environments because `cross` generated Dockerfiles at container-side paths that the host Docker daemon could not access.
- `Cross.toml` no longer contains any `pre-build` entries; every target points directly to a pre-built GHCR image.
- A new **`build-images.yml`** workflow rebuilds and pushes all builder and cross images to GHCR whenever a `Dockerfile.*` changes.
- **Dependabot** is configured for monthly updates across GitHub Actions, Docker images, and Cargo dependencies.
- Backend cross-compilation jobs now run in **parallel** across available runners (the previous `max-parallel: 1` serialisation is removed).
- Node.js 20 deprecation warnings eliminated by setting `FORCE_JAVASCRIPT_ACTIONS_TO_NODE24: true` in all workflows.

---

## v2.9.0 — 2026-04-25

### New Features

#### SACD ISO Playback

RSPlayer can now scan, browse, and play tracks directly from SACD ISO disc images (`.iso` files).

- Both sector encodings are supported: 2048-byte data-only ISOs and 2064-byte physical-sector ISOs. The sector format is auto-detected from the SACDMTOC signature.
- The stereo area is preferred for playback; the system falls back to the first available area if no stereo area is present.
- Only uncompressed DSD (frame_format 2) is supported. DST-compressed discs produce a clear error during scanning.
- Each audio track in the disc is stored as a virtual library entry (`album.iso#SACD_NNNN`), so individual tracks appear in the queue and library like regular files.
- Seeking within a track is supported, aligned to sector boundaries.
- Multichannel (6-channel) disc areas are handled correctly with proper channel layout (FL, FR, FC, LFE, RL, RR).

#### SACD ISO Library Scanning

- `.iso` is now a recognised music extension and is included in library scans.
- Discs that are already scanned (virtual track keys present) are skipped on incremental scans.
- Invalid ISOs (missing SACDMTOC, no valid areas, DST-compressed) log a clear error and are skipped without aborting the scan.


### Removals

#### Ignored Files Database Removed

The `ignored_files.db` database (tracked via `MetadataStoreSettings.db_path`) has been removed. It was originally intended to persist files that failed scanning so they could be skipped on subsequent scans. In practice it was never read — scan failures were always just logged and skipped. The field remains in the settings struct for backward-compatible deserialization of existing configs, but no database file is created or consulted at runtime.

### Bug Fixes

#### Metadata Scan Crash — fjall Lock Poisoning ([#8](https://github.com/ljufa/rsplayer/issues/8))

During a library scan, multiple rayon worker threads were writing to the fjall database concurrently. If any thread encountered a fjall error (I/O, disk pressure), the `.expect()` call in `song_repository.save()` or `album_repository.update_from_song()` would panic. A panic inside a rayon thread while fjall held its internal journal mutex poisoned that lock, causing all other scanning threads to cascade-fail with `PoisonError` and abort the scan.

Two changes were made to fix this:

- `save()` and `update_from_song()` now return `Result<()>` instead of calling `.expect()`. Errors are propagated up to `add_songs_to_db`, where they are logged and the scan continues with the remaining files.
- Metadata scanning is now sequential (plain `for` loop) instead of parallel (`rayon::par_iter`). This eliminates the lock-poisoning failure mode entirely and also fixes a secondary race condition in `update_from_song` where two threads processing tracks from the same album could overwrite each other's `song_keys` updates, silently dropping tracks from the album index.

### Build

#### Release WASM Build Fix

`dx build --release` was failing with a wasm-opt SIGABRT due to DWARF debug info embedded in the WASM binary by default. Added `--debug-symbols false` to the release build task in `Makefile.toml` to suppress DWARF output and allow wasm-opt to complete successfully.

---

## v2.8.0 — 2026-04-21

### Frontend: Rewritten in Dioxus

The web UI has been fully rewritten from the [Seed](https://seed-rs.org/) framework to [Dioxus 0.7](https://dioxuslabs.com/). Seed required an Elm-like message-passing architecture that was verbose and hard to extend; Dioxus uses a React-style component model with fine-grained reactive signals, making the code substantially more direct. The rewrite also served as a complete visual redesign — the old Bulma + FontAwesome stylesheet has been replaced with Tailwind CSS + DaisyUI + Material Icons.

#### Architecture

- **Reactive signals**: Global application state (`AppState`) is a flat struct of `Signal<T>` values, provided via context and subscribed to at the component level. Components re-render only when the signals they read change.
- **SPA routing**: Navigation uses the browser History API (`pushState`) and a `popstate` listener. A `CurrentPath` context signal holds the active route; the root `App` component pattern-matches on it to render the correct page.
- **WebSocket hook**: A dedicated `use_websocket` hook manages the connection lifecycle — connects on mount, dispatches incoming `StateChangeEvent` messages directly into `AppState` signals, and auto-reconnects with a 3-second delay on close or error.
- **Panic overlay**: Unhandled WASM panics now show a full-screen recovery overlay instead of a blank page, with an error details section and buttons to go home or reload.

#### Visual Redesign

- **Tailwind CSS + DaisyUI**: Replaces the Bulma CSS framework. All theming is driven by DaisyUI CSS variables applied to the `<html data-theme>` attribute, enabling consistent dark/light themes across every component.
- **Material Icons (woff2 only)**: FontAwesome has been removed. The icon set is now Material Icons served from a single self-hosted woff2 file, reducing static asset size significantly.
- **Immersive background**: The current album art is displayed as a blurred, blended full-page background behind all content. Toggled per-user preference (persisted in `localStorage`).
- **Footer player bar**: Playback controls live in a persistent footer bar visible on every page, so transport controls are always accessible without navigating to the player page.
- **Skeleton loading states**: All list and tree views show animated skeleton placeholders while data is being fetched over WebSocket, replacing blank flashes.

#### Player Page

- Album art, song title, artist, and album displayed prominently with adaptive font sizing.
- Progress bar with seek support.
- Volume control, mute, playback mode cycle, like/unlike, lyrics toggle, and visualizer toggle all on one screen.
- Gain/LUFS info line shown below the progress bar when loudness normalization is active.

#### Queue Page

- Paginated queue list with drag-and-drop reordering (HTML5 drag events).
- Per-item actions: Play, Play Next, Remove.
- Search bar with clear button; "Focus current song" button jumps to the playing track's page.
- Save queue as playlist and add URL to queue actions in the toolbar.
- Clear queue with confirmation modal.
- Load More button for paginated queues.

#### Library Pages

All library pages are new or substantially rewritten:

- **Artists**: Collapsible tree — Artist → Album → Song. Lazy-loads children on expand. Per-node queue actions: Load, Add, Play Next (songs only).
- **Files**: Directory tree with recursive lazy loading. Search switches to a flat results view. Per-node queue actions: Load (directories), Add (directories), Add / Play Next (files).
- **Playlists**: Horizontally scrollable album/playlist carousels organized into collapsible sections — Recently Added, New Releases, Saved, Favorites, By Genre, By Decade. Section headers have Load All / Add All buttons. Clicking a card opens a modal with the full track list.
- **Radio**: Filter tabs (Favorites, Top, Country, Language, Search). Per-station Add and Play Now actions. Favorite/unfavorite toggle. Browse hierarchy (country → language → station).
- **Stats**: Library summary cards, playback statistics, loudness analysis progress, and bar charts for top genres and albums by decade — all unchanged in functionality but restyled.

#### Modals

- **Welcome / first-time setup**: Shown on first visit; guides to Settings to configure a playback device.
- **Keyboard shortcuts**: Full reference overlay, toggled with `?`.
- **Playlist / album detail**: Opens from any album or playlist card; shows the full track list with pagination.
- **Add URL to queue**: Text input modal for adding a stream URL directly to the queue.
- **Save queue as playlist**: Names and saves the current queue as a static playlist.
- **Clear queue confirmation**: Prevents accidental queue wipe.

#### Notifications

Toast notifications for success and error events from the backend are displayed in the bottom-right corner and auto-dismiss after a few seconds.

---

## v2.7.5 — 2026-04-09

### Bug Fixes

#### Network Volumes Not Mounted on Startup
Managed network shares with a custom mount point path were silently skipped at startup. The auto-mount logic treated any share with an explicit `mount_point` as externally managed (e.g. via `/etc/fstab`) and never attempted to mount it. The check now inspects whether the share is actually mounted rather than whether the path is customized — shares that are not yet mounted are always attempted, regardless of how the mount point is configured.

#### Loudness Analysis Thread Spinning on Unavailable Files
When the music volume was unmounted (or otherwise unreachable), the loudness scan background thread entered a busy loop: it collected all un-analysed songs, found none of the files on disk, skipped them all without recording anything, and immediately started the next pass. This repeated indefinitely at high CPU usage. The thread now detects a pass in which no files could be read and backs off for 60 seconds before retrying.

#### Genre List — Action Buttons Not Vertically Centered
The play and add buttons on the right side of each genre/decade row were not vertically centered within the row. The `<a>` elements were inline by default, so the parent flex container's `align-items: center` had no effect on the icon alignment inside them. Fixed by making both button elements `display: flex` with `align-items: center`.

### Improvements

#### Dependency Upgrades
All workspace and web UI dependencies updated to their latest versions.

#### Error Handling
Replaced `unwrap()` and `expect()` calls across the codebase with proper error propagation and logging, reducing the risk of unexpected panics in edge cases.

#### Code Quality
Clippy and redundant `.clone()` cleanup pass across multiple crates.

---

## v2.7.0 — 2026-04-05

### New Features

#### Loudness Normalization Source Selection
The loudness normalization system now supports multiple gain sources, selectable from Settings → Audio Processing:

- **Auto** *(default)*: Uses track-level gain from file tags if present; falls back to RSPlayer's own EBU R128 calculated loudness. Best choice for mixed libraries.
- **File tags — track gain**: Reads `REPLAYGAIN_TRACK_GAIN` or `R128_TRACK_GAIN` directly from the file and applies it as-is. Works for files already tagged by an external tool (foobar2000, beets, MusicBrainz Picard, etc.).
- **File tags — album gain**: Reads `REPLAYGAIN_ALBUM_GAIN` or `R128_ALBUM_GAIN` from the file. Useful for preserving intended loudness relationships across an album.
- **Calculated**: RSPlayer's original behavior — EBU R128 integrated loudness measured in the background and normalized to the configured target LUFS.

Both ReplayGain (text, e.g. `+2.35 dB`) and EBU R128 (Q7.8 fixed-point integer, e.g. `256`) tag formats are supported with case-insensitive key lookup. When both are present in a file, R128 takes priority over ReplayGain.

The **Target loudness (LUFS)** field is now only shown when the selected source actually uses it (Auto or Calculated modes).

The player info line on the player page now shows the applied gain even when no RSPlayer-measured LUFS is available (e.g. `+1.0 dB (file tag)`), and displays the full chain when both are known: `−14.2 LUFS  →  +1.8 dB  →  −12.4 LUFS`.

#### Demo Mode
A new `demo_mode` setting disables destructive system commands (power off, system restart) and shows a banner across the top of the UI informing the user that some features are not available. Intended for public or shared deployments. Enable by setting `"demo_mode": true` in the settings file or via the `DEMO_MODE` environment variable.

### Bug Fixes

#### Mute — Volume Not Restored After Unmute
Pressing mute and then unmute (via the button or the **M** keyboard shortcut) now restores the volume to exactly the level it was at before muting. Previously, unmuting always set the volume to 50% regardless of the prior level.

The mute button click and the keyboard shortcut now share the same code path, eliminating the subtle divergence that existed between the two.

### Improvements

#### Volume Control Icons
The volume control row now uses visually distinct icons for each button:
- **Mute** button: speaker icon (sound on) / speaker-with-X (muted) — no longer the same as the volume-up button
- **Volume down**: ⊖ (`fa-circle-minus`)
- **Volume up**: ⊕ (`fa-circle-plus`)

#### Settings Page: Playback Section State Across Reloads
When switching between **Local Browser Playback** and a hardware ALSA device, the settings page now saves a flag to `localStorage` before reloading, so the Playback section automatically reopens in the correct state after the forced page reload.

#### Metadata Extractor: ReplayGain and R128 Tag Preservation
The `AudioMetadataExtractor` now stores `REPLAYGAIN_TRACK_GAIN`, `REPLAYGAIN_ALBUM_GAIN`, `REPLAYGAIN_TRACK_PEAK`, and `REPLAYGAIN_ALBUM_PEAK` tags in the song's raw tag map during metadata scanning. This makes them available at playback time without re-reading the file.

#### Internal: Codec Registry and Probe Moved to Crate Root
`build_probe()` and `build_codec_registry()` have been moved from `rsplayer_metadata::dsd_bundle` to the `rsplayer_metadata` crate root. Both functions register all default Symphonia formats and codecs, plus the custom DSD (DSF) and APE readers/decoders. Callers no longer need to import from the internal `dsd_bundle` sub-module.

---

## v2.6.5 — 2026-03-29

### New Features

#### Enhanced Music Visualizer
The music visualizer has been completely redesigned with 12 new visualizer modes:
- **NeonBar**: Classic vertical bars with neon glow effect
- **Spectrum**: Frequency spectrum analyzer
- **Wave**: Oscilloscope-style waveform display
- **Circular**: Radial spectrum display
- **Lissajous**: Parametric curve visualization
- **Particles**: Dynamic particle system
- **Mirror**: Mirrored spectrum display
- **Starfield**: 3D starfield effect
- **DNA**: Double helix visualization
- **Plasma**: Fluid plasma effect
- **Tunnel**: Perspective tunnel effect
- **Bounce**: Bouncing ball visualization

- Toggle visualizer on/off from the player controls (shown when visualization is enabled)
- Press **V** to cycle through visualizer types
- Visualizer style is persisted across sessions
- Visualizer now renders as an immersive background layer behind the player

#### First-Time Setup Wizard
New guided setup for first-time users:
- Welcome modal now includes a "Required Setup" notice
- On first visit, if no playback device is configured, automatically navigates to Settings
- Audio interface dropdown is automatically focused for easy configuration
- Detects both ALSA hardware devices and Local Browser Playback mode

#### System Power Controls
New power management options in Settings:
- **Restart System**: Reboots the entire device
- **Shutdown System**: Powers off the device

### Improvements

#### APE Playback Performance
APE (Monkey's Audio) files are now played directly from disk instead of loading the entire file into memory:
- Only headers and seek table (~1KB) are read upfront; frame data is read on demand during playback
- 1 MB read buffer amortizes NFS/network round trips, preventing audio buffer starvation on slow links
- Removed background prefetch thread for simpler, more reliable decoding
- Added version check (APE format version ≥ 3990 required)

#### APE Metadata Scanning Performance
APE file metadata scanning is now significantly faster:
- Tags are read directly from disk without loading the entire audio file
- APEv2 and ID3v2 tags are extracted using the native `ape_decoder` crate
- Large APE libraries now scan in seconds instead of minutes

#### Settings Page
- **Unsaved changes warning**: When navigating away from Settings with unapplied DSP changes, a confirmation dialog now asks before discarding changes
- **Separate save and restart**: Settings are now saved in two modes:
  - Save without restart (for settings that take effect immediately like theme)
  - Save with restart (for settings that require player restart like audio device)
- DSP dirty state tracking to prevent accidental loss of EQ changes

#### Volume Persistence
- Volume changes via hardware buttons (USB volume up/down) are now persisted immediately
- Firmware-reported volume from USB devices is properly saved and broadcast

#### Database Reliability
- Database is now persisted (WAL sync) after metadata scan completes
- Database is also persisted on graceful shutdown (SIGTERM, SIGINT, Ctrl+C)

#### UI/UX
- All player control buttons now have keyboard shortcut tooltips (e.g., "Play (Space)", "Next (→)")
- Removed redundant keyboard shortcuts hint box from player page
- Track info and controls now render above the visualizer background with proper z-indexing

---

## v2.6.0 — 2026-03-27

### New Features

#### Monkey's Audio (APE) Support
RSPlayer now supports playback of Monkey's Audio (APE) files, a popular lossless audio compression format. The implementation includes a custom Symphonia decoder and demuxer with:
- Full support for 8, 16, 24, and 32-bit sample depths
- Background frame prefetching for smooth playback
- APEv2 and ID3v2 tag reading with proper metadata mapping

#### Global Keyboard Shortcuts
A comprehensive keyboard shortcut system has been added for power users:
- **Space**: Play / Pause
- **← / →**: Previous / Next track (Shift+Arrow for ±10s seek)
- **↑ / ↓**: Volume up / down
- **M**: Mute / Unmute
- **L**: Like / Unlike current track
- **Y**: Toggle lyrics modal
- **S**: Cycle shuffle/repeat mode
- **/**: Focus search input
- **?**: Show keyboard shortcuts help
- **1-4**: Navigate to Player, Queue, Library, Settings
- **F / A / P / R / T**: Navigate to Files, Artists, Playlists, Radio, Stats

#### Breadcrumb Navigation
All library pages now feature breadcrumb navigation at the top, showing the current location within the library hierarchy. This provides clear context and quick navigation back to parent sections.

#### Skeleton Loading Screens
Loading states are now visualized with skeleton screens instead of blank spaces. This provides immediate feedback that content is loading and improves perceived performance.

#### Empty State UI
All pages now display helpful empty state screens when there's no content:
- Queue: "Queue is empty" with call-to-action to browse library
- Playlists: "No playlists yet" with guidance
- Artists/Files: "No results" for empty searches
- Radio: Contextual empty states for filters

### Improvements

#### Radio Stream Metadata
Radio stream metadata extraction has been significantly improved:
- **Radiosphere provider**: Extracts track info, cover art, and channel descriptions
- **Quantumcast provider**: Parses StreamABC metadata for track and cover art
- **ICY metadata reader**: New dedicated ICY metadata parser for Shoutcast/Icecast streams

#### Genre Normalization
A new comprehensive genre utilities module provides:
- Full ID3v1 genre code translation (148 standard genres)
- Case normalization and whitespace handling
- Junk genre filtering

#### Code Architecture
Major refactoring for improved maintainability:
- Backend commands split into dedicated modules (player, queue, playlist, metadata, storage, system)
- New `AudioMetadataExtractor` for centralized metadata extraction
- ALSA output error threshold increased to 30 for better resilience on resource-constrained hardware

### Bug Fixes

- Fixed ALSA output error handling to be more resilient on hardware like Raspberry Pi Zero
- Fixed various UI layout issues with modal backgrounds and button styling

---

## v2.5.5 — 2026-03-25

### New Features

#### Fixed Output Sample Rate
A new **Fixed Output Sample Rate** setting is available under the Playback → Advanced section of the settings page. When set, RSPlayer will always resample audio to the specified rate regardless of the source file's sample rate or what the device reports as supported. Useful for hardware that requires a fixed clock rate (e.g. external DACs locked to 192kHz or 48kHz) or for forcing a known-good rate on devices with unreliable capability reporting.

#### Volume Persistence Across Restarts
The volume level is now saved whenever it changes and automatically restored when the service restarts. Previously, the player always started at the hardware default (maximum) on restart, which could cause a loud shock on powered systems. The volume is now restored to the last-used level, defaulting to 0 on first use.

#### Expanded Audio Format Support
The following file formats are now recognized and scanned into the library:

| Format | Extensions |
|--------|------------|
| AIFF | `.aiff`, `.aif` |
| MPEG Audio (Layer I/II) | `.mp1`, `.mp2` |
| Ogg Audio | `.oga` |
| WebM Audio | `.weba` |

Previously supported formats (FLAC, WAV, MP3, M4A, OGG, DSF, DFF, CAF, MKA) are unchanged.

### Improvements

#### ALSA Driver Compatibility: Automatic Rate Fallback
Some ALSA drivers (e.g. Merus MA12070P) advertise a continuous sample rate range (e.g. 44100–192000 Hz) but only accept specific discrete rates at stream-open time. RSPlayer now detects this condition and automatically probes candidate rates in priority order — integer multiples of the source rate first, then range boundaries, then standard rates — retrying the stream open until one succeeds. This prevents playback failures on hardware with non-compliant ALSA drivers.

#### SMB Network Mount: Domain Support and Improved Credentials Handling
- **Domain field**: SMB shares can now be configured with a Windows domain for environments that require domain-qualified authentication.
- **Inline credentials**: Credentials are now passed directly to the kernel mount call instead of being written to a credentials file (`/opt/rsplayer/creds_*`). This removes the dependency on the credentials file path and simplifies the mount lifecycle.
- **Auto-name from share**: If no mount name is provided in the UI, the name is automatically derived from the share path.
- **Password masking in logs**: Mount log lines no longer expose the password in plaintext.

#### Settings Page: Collapsible Sections and Reorganized Playback Controls
The settings page is now organized into collapsible sections — **Appearance**, **Playback**, **Audio Processing**, and **Music Library** — making it easier to navigate on both desktop and mobile.

The **Playback** section has been further reorganized:
- **Alsa mixer** and **Volume step** are now shown on the same row, directly below the audio interface selector.
- **Input buffer size**, **Ring buffer size**, and **Player thread priority** have been moved into the **Advanced** subsection (collapsed by default), alongside Fixed output sample rate and ALSA buffer frame size.

#### Theme Consistency
Settings page backgrounds now use CSS variables instead of hardcoded colors, ensuring all themes apply correctly across the full UI.

### Upcoming

- **Symphonia 0.6 alpha:** RSPlayer currently uses a custom Symphonia fork (`break_infinite_loop` branch) as a workaround for issues with radio stream handling and API shape differences. An upgrade to the official Symphonia 0.6 alpha is planned once it stabilizes on crates.io.

### Bug Fixes

- **Frontend cache busting**: `package.js` and `package_bg.wasm` (the WASM bundle) were not receiving version query strings on cache-busting. Fixed — both files are now requested with `?v=<version>` so browser caches are correctly invalidated on upgrade.
- **SMB credentials file left behind**: The credentials file (`/opt/rsplayer/creds_<name>`) was not removed on unmount in some cases. This code path has been removed; credentials are no longer written to disk.

---

## v2.5.1 — 2026-03-22

### Improvements

#### Reliable Network Share Auto-Mount on Startup
Managed network shares (SMB/CIFS, NFS) are now mounted automatically when RSPlayer starts, with two reliability improvements:

- **Retry logic**: If a mount fails at startup (e.g. the server isn't yet reachable), RSPlayer retries up to 3 times with a 5-second delay between attempts before giving up and logging a warning.
- **SMB credential persistence**: SMB credentials are now written to a credentials file (`/opt/rsplayer/creds_<name>`) at mount time. On restart, the credentials file is used directly so shares with passwords remount without requiring the password to be stored in the settings file.

#### Systemd Service: Wait for Network Online
The systemd unit now declares `After=network-online.target` (previously `network.target`), ensuring RSPlayer starts only after the network stack is fully ready. This prevents auto-mount failures on systems where shares are reachable only once routes and DNS are configured.

> **Upgrade note:** The updated systemd unit is included in the `.deb`, `.rpm`, and `.tgz` packages. If you installed manually, replace `/etc/systemd/system/rsplayer.service` and run `sudo systemctl daemon-reload`.

---

## v2.5.0 — 2026-03-21

### New Features

#### Network Storage Management
RSPlayer can now discover and manage network mounts (SMB/CIFS and NFS) directly from the settings page.

- **Add Network Mounts**: Configure SMB or NFS shares with server, share, and optional credentials. Mounts are created under `/mnt/rsplayer/<name>` and automatically added as music directories.
- **Discover Existing Mounts**: Network filesystems already mounted on the system (via `/proc/mounts` and `/etc/fstab`) are automatically detected and shown in a separate list. Click "Save" to add them as music sources without re-mounting.
- **Mount/Unmount Controls**: Mount and unmount saved shares directly from the UI with real-time status indicators (Read/Write, Read only, Not mounted, Not accessible).
- **Multiple Music Directories**: The music library now supports multiple source directories. Add local paths or network mounts — all are scanned together.

#### Frontend Cache Busting
Static assets (CSS, JS, WASM) are now served with version-tagged query strings (e.g. `?v=2.5.0`). Browser caches are automatically invalidated on every release — no more stale UI after upgrading. The `index.html` is served with `Cache-Control: no-cache, must-revalidate` to ensure the browser always fetches the latest asset references.

> **Upgrade note:** When upgrading from a version prior to 2.5.0, you may need to hard-refresh your browser (`Ctrl+Shift+R` / `Cmd+Shift+R`) once to clear the previously cached `index.html`. This is a one-time step — future upgrades will invalidate caches automatically.

#### Version Display
The current RSPlayer version is now shown at the bottom of the settings page.

### Improvements

- **Music source hot-reload**: Newly added music directories are now immediately available for playback after scanning, without requiring a player restart.
- **Random playback**: The shuffle algorithm now properly excludes the currently playing song when picking the next track, preventing back-to-back repeats. The current song is also correctly marked as "played" from the start of each shuffle cycle.
- **Queue load actions**: Loading a directory, album, artist, playlist, or song into the queue now always starts playback from the beginning of the first track, instead of incorrectly resuming from the previous song's progress position.

### Bug Fixes

- Fixed metadata scanner using stale settings after configuration changes — scanner now reads fresh settings before each scan.
- Fixed AAC radio stream playback.
- Fixed random playback state not being properly restored after player restart.

---

## v2.1.0 — 2026-03-20

### New Features

#### Automatic Sample Rate Resampling
RSPlayer now automatically resamples audio when the output device doesn't support the source file's sample rate. Previously, playback would fail with an ALSA `snd_pcm_hw_params` error on devices with limited rate support (e.g. TAS58xx I2S DACs that only support 48kHz).

- High-quality FFT-based resampling via [rubato](https://github.com/HEnquist/rubato)
- Automatically detects the closest supported device rate — no user configuration needed
- DSP equalizer and VU meter operate at the output rate for correct filter coefficients and metering
- Zero overhead when no resampling is needed — the existing direct playback path is unchanged
- Set `RSPLAYER_RESAMPLE_TO=<rate>` environment variable to force resampling for testing or debugging

### Improvements

#### Audio Device Selection
- `hw:` (direct hardware) devices are now sorted first in the PCM device dropdown and labeled **(hw, recommended)** to guide users toward the most reliable option
- All device types (`plughw:`, `default`, etc.) remain available for advanced users
- Removed the non-functional `plughw:` fallback path — cpal cannot enumerate ALSA plugin devices, so the fallback could never find the target device

### Bug Fixes

- Fixed VU meter peak calculation for stereo sources

---

## v2.0.0 — 2026-03-17

### Breaking Changes

#### Database Engine: sled replaced with fjall
The embedded database engine has been migrated from **sled** to **fjall**. This is a breaking change — existing sled databases (`metadata.db`, `queue.db`, `loudness.db`, `play_stats.db`) are not compatible and will be recreated on first launch. A full metadata rescan will be required after upgrading.

**Why**: sled has been unmaintained and has known issues with data corruption and write amplification. fjall is an actively maintained LSM-tree storage engine with better write performance and reliability.

### New Features & Improvements

#### RISC-V 64-bit Support
rsplayer now builds and runs on `riscv64gc-unknown-linux-gnu`, expanding support to RISC-V single-board computers and development boards.

#### ALSA as a Feature Flag
ALSA support is now behind a compile-time feature flag (`alsa`, enabled by default). This allows building rsplayer on platforms where ALSA is not available (e.g., RISC-V) without pulling in ALSA dependencies.

#### SSL Made Optional
TLS/SSL for the web server is now optional, simplifying deployment behind a reverse proxy or on local networks where HTTPS is not needed.

#### Confirmation Modals
Destructive actions in the UI now require explicit confirmation:
- **Queue**: Clearing the queue shows a confirmation dialog before deleting all items.
- **Settings**: Restarting the player, saving settings with restart, and triggering a full metadata rescan all prompt for confirmation, preventing accidental data loss or unintended restarts.

### Bug Fixes

- **Random playback mode**: Fixed a bug where random/shuffle mode could select incorrect tracks under certain queue states.

### Platform Support

- Added RISC-V 64-bit (`riscv64gc`) build target in CI/CD pipeline and Cross.toml configuration.
- Fedora, Arch Linux, and Debian packaging continue to be supported.

---

## v1.9.5 — 2026-03-12

### New Features & Improvements

#### EBU R128 Loudness Normalization
Per-song loudness normalization based on the EBU R128 integrated loudness standard is now available.

- **Toggleable in Settings**: Enable/disable normalization and configure the target loudness level (LUFS) on the Settings page under the new loudness normalization section.
- **Background Analysis**: Each song is measured once using the EBU R128 standard. Analysis runs automatically in a dedicated background thread pool (capped at half the available CPU cores) only while playback is stopped, so it never competes with audio output.
- **Persistent Storage**: Loudness values are stored in a dedicated sled database (`loudness.db`) separately from the main metadata store. Results survive restarts and rescans — each file is only measured once.
- **Gain Applied via DSP**: At playback time, the per-song gain is applied through the existing CamillaDSP pipeline, composing correctly with any user EQ filters.

#### Library Statistics Page
A new **Library Statistics** page is available at `#/library/stats` (accessible from the library navigation menu via the bar chart icon).

- **Library summary**: Total songs, albums, artists, and cumulative library duration.
- **Playback stats**: Total play count, unique songs played, and liked songs count.
- **Loudness analysis progress**: Shows how many songs have been analysed with a progress bar and percentage.
- **Top Genres**: Horizontal bar chart of the most represented genres in your library.
- **Albums by Decade**: Horizontal bar chart of album distribution across decades.

#### UI Readability
- **Semi-transparent dark backdrop** added to the Settings and Library Statistics pages so all labels, headings, and text remain legible when an album cover is displayed in the background behind them.
- **Adaptive track title font size** on the player page: shorter titles use a larger font (`is-1`) and long titles scale down (`is-2` / `is-3`) to avoid overflow.

---

## v1.9.0 — 2026-03-08

### New Features & Improvements

- **Library Playlists Page Revamp**: 
  - **Categorized Playlists**: The Static Playlists page now automatically groups your library into categorized carousels by "Genre" and "Decade".
  - **Collapsible Lazy-Loaded Sections**: To improve page load performance and reduce memory usage on large libraries, all playlist categories are now organized into collapsible sections. The core sections (Recently Added, New Releases, Favorites, Saved) remain expanded by default, while Genre and Decade sections display the total album count but remain collapsed. The album data is only fetched and the carousel attached when the user explicitly expands the section, saving significant initial bandwidth.
  - **Genre Normalization and Sanitization**: To avoid fragmenting the library with near-duplicate genres, a comprehensive genre normalization step has been added:
    - Consolidates differing cases (e.g., "electronic", "Electronic", "ELECTRONIC").
    - Translates numeric ID3v1 genre codes (e.g., "(17)", "(20)") into proper display names ("Rock", "Alternative").
    - Automatically filters out junk/unclassified metadata (e.g., "Other", "Unknown genre", "misc").
    - Applies title casing to ensure a clean, consistent display.
  - **Decade Sanitization**: Decades are now strictly validated (only valid 4-digit years >= 1950 are shown) to avoid cluttering the view with malformed or ancient release date data.

### Platform Support (From v1.8.x)
- **Fedora and Arch Linux**: Native package building, installation scripts, and platform support have been expanded to include Fedora (RPM) and Arch Linux.

---

## v1.8.6 — 2026-03-04

### Bug Fixes

- **Queue — "Play Now" on directory causes high CPU/memory and queue.db bloat**: When clicking
  "Play Now" on a high-level directory in the file tree, the queue service was performing a full
  scan of the song database (`get_all_iterator()`) and deserializing every song into memory before
  filtering. For large libraries this spiked RAM and CPU. In addition, each song was added to the
  priority queue via a separate sled read-modify-write cycle, producing O(N²) write amplification
  that caused `queue.db` to grow to hundreds of megabytes. Fixed by:
  - Replacing the full-scan + in-memory filter with `sled::scan_prefix` (new
    `SongRepository::find_songs_by_dir_prefix`), which reads only the matching key range.
  - Batching all priority-queue updates into a single read-modify-write regardless of how many
    songs are added (`add_songs_after_current` in `queue_service.rs`).
  - Applying the same prefix-scan fix to `add_songs_from_dir` and `load_songs_from_dir`.

- **Library artist/album view — name variants grouped separately**: Artists and albums with minor
  tag differences (differing case, extra whitespace, diacritics, or punctuation variants such as
  en-dashes or smart quotes) were stored under separate keys and appeared as duplicate entries in
  the library. Fixed by introducing a `normalize_name` function applied to all album and artist
  grouping keys at scan time and query time. Normalization covers: case folding, whitespace
  collapsing, diacritic stripping (NFD + drop combining marks), and common punctuation variants
  (en/em-dash → `-`, smart quotes → straight quotes). The original display title/artist is
  preserved as the first-seen value, so the library still shows "Pink Floyd" not "pink floyd".
  Backwards-compatible with existing databases: `find_by_id` tries the normalized key first and
  falls back to the verbatim key for records scanned before the fix.

- **Library artist/album view — "QuerySongsByAlbum" returns no results**: After the normalization
  fix, `find_by_id` looked up only the normalized sled key. Existing databases written before the
  fix still stored records under verbatim keys, so lookups returned nothing until a rescan.
  Fixed with a verbatim-key fallback in `find_by_id` so songs are returned immediately without
  requiring a rescan.

---

## v1.8.5 — 2026-03-03

### New Features

#### Media Key Support for Local Browser Playback
When using Local Browser Playback mode, the browser's [Media Session API](https://developer.mozilla.org/en-US/docs/Web/API/Media_Session_API) is now fully integrated.

- **Hardware media keys** (keyboard play/pause, next, previous) control rsplayer directly from the browser tab.
- **OS-level controls** — lock screen controls on Android/iOS, desktop media overlays, and Bluetooth headset buttons — all work out of the box.
- **Track metadata** (title, artist, album, artwork) is pushed to the OS media session so it appears in the system notification shade, lock screen, and connected media displays.
- **Seek support**: scrubbing via OS controls seeks the `<audio>` element directly.

### Improvements

- **Browser Playback — Progress Tracking**: The `<audio>` element now drives playback progress independently of backend `SongTimeEvent` messages. Backend time events are ignored in browser playback mode to prevent drift. Infinite/NaN duration values (radio streams) are handled gracefully.
- **Browser Playback — Playback State**: Pause, resume, and track-end events from the `<audio>` element are now reflected accurately in the UI player state, fixing cases where the UI showed stale state after the browser paused or buffered.
- **Browser Playback — Lyrics Sync**: Synchronized lyrics now track `<audio>` element time directly in browser mode, with ring buffer latency offset correctly zeroed out.
- **Ring Buffer Offset**: When Local Browser Playback is active, the ring buffer latency offset is set to zero (no hardware buffer to compensate for), preventing lyrics and progress from being offset.
- **Auto-advance**: When a track ends in the browser audio player, the next track in the queue is automatically played.

---

## v1.8.0 — 2026-03-02

### New Features

#### Synchronized Lyrics
Real-time synchronized lyrics support has been added via integration with **LRCLIB**.
- **Web UI Lyrics View**: A new lyrics modal (accessible via the alignment icon in the player) displays lyrics in real-time.
- **Auto-Scrolling**: The view automatically scrolls to keep the current line centered and highlighted.
- **Latency Compensation**: Synchronization accounts for the configured audio ring buffer size to ensure lyrics stay perfectly in sync with the audible sound.
- **Fallback**: Plain text lyrics are displayed if synchronized data is unavailable.

#### Local Browser Playback
A new "Local Browser Playback" mode allows you to stream audio directly to your web browser.
- **Listen Anywhere**: Play your music library on the device you're using to control rsplayer (phone, tablet, laptop) rather than the server's hardware output.
- **Full Control**: Volume, seeking, and playback state are synchronized between the browser and the backend.
- **Easy Toggle**: Switch between ALSA, PipeWire, and Browser playback directly from the settings page.

#### PipeWire Integration
Native support for PipeWire has been added for modern Linux distributions.
- **Virtual Card**: PipeWire appears as an available audio interface if `wpctl` is present on the host.
- **Volume Management**: Volume control is handled via `wpctl` for seamless integration with the system's sound server.

### Improvements

- **Metadata & Discovery**: Integration with **last.fm API** for enhanced metadata and improved fuzzy search capabilities in the library.
- **ALSA "Default" Device**: Improved compatibility by allowing the selection of the system's "default" ALSA device.
- **Feature Comparison**: Updated `FEATURE_PARITY.md` to include **Logitech Media Server (LMS)** and reflect new rsplayer capabilities.
- **Backend**: The backend now serves music files directly to the Web UI to support the new local playback feature.

### Bug Fixes

- Fixed various linting issues and removed unnecessary memory allocations (clippy fixes).
- Improved error handling for audio device selection.

---

## v1.7.0 — 2026-03-01

### New Features

#### Priority Queue
A persistent priority queue has been introduced that ensures selected songs or groups of songs play immediately after the current track, without disrupting the rest of the playback order.

- Add a **single song**, a **full album**, an **artist's discography**, a **directory**, or a **static playlist** to play next — directly from any library view
- Add and immediately play any of the above with the new "Add and Play" action
- Priority queue entries survive restarts and are cleared automatically when the queue is replaced or cleared

#### Drag-and-Drop Queue Reordering
Queue items can now be reordered by dragging them to a new position directly in the queue view. A "Play Next" action is also available per queue item to move it immediately after the current song.

#### Home Assistant Integration via WebSocket Custom Component
The backend now exposes a proper WebSocket endpoint suitable for use with a Home Assistant custom component, enabling real-time state streaming to HA without polling.

#### Firmware Power State Events via USB
The USB command channel now handles `PowerState=` messages from the firmware, emitting power state change events that can be acted upon by the rest of the system.

### Improvements

- **Queue view**: Song action menus now include "Add to queue", "Play Next", and "Add and Play" options consistently across the Artists, Files, and Static Playlists library pages
- **Queue clear/replace**: Both operations now also flush the underlying sled database to reclaim disk space from cleared log entries
- **Settings UI**: Power On / Power Off firmware buttons are now styled as small buttons to reduce visual weight
- **Feature parity docs**: Updated comparison table now includes **MPD** and **Navidrome** alongside Volumio and Roon; rsplayer's DSP engine and HA integration are reflected

### Bug Fixes

- Fixed a bug in priority queue processing where stale (already-removed) entries could cause the wrong song to be selected as next
- Fixed priority queue not being cleared when calling `replace_all` or `clear` on the queue service

### Removals

- **MQTT command channel settings** have been removed from the settings model. The USB command channel and the new WebSocket endpoint are the recommended integration paths going forward.

---

## v1.6.0 — 2026-02-23

See git tag `1.6.0` for changes prior to this release.
