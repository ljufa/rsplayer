# Configuration

To configure `rsplayer`, navigate to the settings page in the web UI. Settings are organized into collapsible sections. Here is an overview of the available settings.

?> **First launch:** RSPlayer picks working playback defaults for your platform, so sound works before you ever open Settings. On Windows and macOS it plays through the system default output device with `Software` volume control. On desktop Linux (including the Flatpak and Snap apps) it plays through the `Pipewire` virtual card and controls the system default sink volume directly (falling back to `Software` gain when no `wpctl`/`pactl` is available). On a headless Linux server it plays through the default ALSA device with `Software` volume control. All of this can be changed in Settings at any time — the defaults apply only until you save your own.

![Settings Overview](/_assets/settings_main.png)

## Appearance

![Appearance Settings](/_assets/settings_appearance.png)

- **Theme:** Select a visual theme for the web UI. Available themes: Dark, Light, Synthwave, Dracula, Nord, Dim, Aqua, Coffee, Caramel, and Black.
- **Album art background:** Shows the cover of the current song as the page background. Off by default on a new Android installation.
- **Download missing covers:** Looks up covers missing from your files in the [Cover Art Archive](https://coverartarchive.org), found through [MusicBrainz](https://musicbrainz.org) (sending artist and album, or for radio artist and song title). Your music files are never changed. Off: only covers embedded in your music files or stored next to them (`cover.jpg`, `folder.jpg`, ...) are shown and nothing is sent to these services. Off by default on a new Android installation.

## Desktop App

Shown only in the desktop app (Linux, Windows, macOS).

- **Minimize to tray on close:** On by default. Closing the window hides RSPlayer to the system tray and playback continues; the tray menu has **Show RSPlayer**, **Previous**, **Play/Pause**, **Next** and **Quit**. Launching RSPlayer again while it is hidden brings the window back instead of starting a second copy. Turn this off to make closing the window quit the app.
- **Compact title bar** (Linux only): On by default. The desktop's title bar is removed and the navigation bar takes its place: drag its empty space to move the window, double-click it to maximize, and use the minimize / maximize / close buttons on its right. Turn it off to get the desktop's own title bar back; the change applies immediately.

?> **Linux:** the tray icon needs `libayatana-appindicator3` (recommended by the deb and rpm packages, an optional dependency of the Arch package). Without it there is no tray and closing the window quits, whatever the setting. Stock GNOME shows no tray icons unless the *AppIndicator and KStatusNotifierItem Support* extension is installed; turn the setting off there, or install the extension. The Flatpak and Snap apps have no tray icon yet.


## Remote Access

Shown in the desktop app and on Android.

- **Allow access from other devices:** Lets phones, tablets and browsers on the same network open RSPlayer; the address appears at the bottom of the Settings page. Off: the player listens only on the device itself (`127.0.0.1`). There is no login, so with this on anyone on the network can control playback, change settings and download your music. Off by default on Android (including existing installations), on in the desktop app. Takes effect after **Restart RSPlayer**. Multiroom uses its own connection (UDP 47800) and works either way. The headless server ignores this setting and always listens on the network; `BIND_ADDR` overrides both.

## Playback

![Playback Settings](/_assets/settings_playback.png)

- **Audio interface:** Selects the primary audio device for playback. The available options depend on your platform:
  - **Linux:** your ALSA hardware cards, a `Pipewire` virtual card (if `wpctl` is installed on the host), or `Local Browser Playback`.
  - **Windows:** the WASAPI output devices (the default host) and, on builds that include the `asio` feature, any installed **ASIO** drivers — shown as `… (ASIO)`. ASIO gives exclusive, low-latency, bit-perfect output; its buffer size and sample rate are set in the driver's own control panel, not in RSPlayer.
  - **macOS:** your CoreAudio output devices.
  - `Local Browser Playback` (all platforms) streams audio directly to your device's web browser instead of playing on the host.
- **PCM output device:** Choose the specific PCM device for the selected audio interface (hidden if Local Browser Playback is selected).

?> **Device list is captured at startup.** RSPlayer enumerates audio devices once when it starts and reuses that list, because probing some backends (notably Windows ASIO, whose drivers are exclusive) while audio is playing can briefly interrupt the output stream. If you connect a new DAC or install a new ASIO driver after launch, restart RSPlayer for it to appear in the list.
- **Auto-resume playback on startup:** If enabled, `rsplayer` will automatically resume playback of the last track when it starts.

### Advanced

These settings are hidden under the **Advanced** collapsible inside the Playback section. Defaults work well for most setups.

- **Input buffer (MB):** The size of the buffer for audio data read from disk or network, in megabytes (1-200). (Hidden if Local Browser Playback is selected).
- **Ring buffer (ms):** The size of the ring buffer between the decoder and the ALSA output stream, in milliseconds (100-10000). (Hidden if Local Browser Playback is selected).
- **Thread priority (1-99):** The real-time priority of the player thread, from 1 to 99. Higher values reduce the risk of audio dropouts on loaded systems. (Hidden if Local Browser Playback is selected).
- **Fixed output sample rate:** When set, RSPlayer resamples all audio to this rate regardless of the source or device capabilities. Leave at "Auto (recommended)" unless your DAC requires a fixed clock rate.
- **ALSA buffer size (frames, 0=default):** Manually override the ALSA hardware buffer frame size. (Hidden if Local Browser Playback is selected).

## Volume Control

![Volume Control Settings](/_assets/settings_volume_control.png)

- **Volume control type:** Select the volume backend used by RSPlayer. Available options are platform-dependent:
  - Linux with ALSA support: `Off`, `Alsa`, `Pipewire`, `Software`
  - Non-ALSA/non-Linux builds: `Off`, `Software`
- **ALSA mixer:** When using an ALSA audio interface, selects the specific mixer control used for volume adjustment.
- **Volume step:** The amount to increase or decrease the volume with each step.

?> **Software volume mode:** In `Software` volume mode, RSPlayer applies a perceptual gain curve in the output path, so volume changes are immediate and independent of hardware mixer support.

## Visualization & Normalization

![Audio Processing Settings](/_assets/settings_audio_processing.png)

- **Enable visualization:** Displays a real-time visualization on the player page during playback. When enabled, a visualizer button appears on the player controls. Press **V** or click the button to cycle through 13 different styles (NeonBar, Spectrum, Wave, Circular, Lissajous, Particles, Mirror, Starfield, DNA, Plasma, Tunnel, Bounce, Analog). Analog shows two needle VU meters (left and right) above the track info; the others are drawn behind the player. All styles follow the volume setting, so turning the volume down lowers the display too (with no volume control configured they show the level of the music itself). Your preferred visualizer is saved automatically.
- **Enable loudness normalization (EBU R128):** When enabled, playback volume is automatically adjusted to match a target loudness level using the EBU R128 standard. Loudness analysis runs in the background while playback is stopped — each song is measured once and the result is stored permanently. Progress can be tracked on the Library Statistics page.
- **Normalization source:** Selects where the gain value comes from. Only visible when loudness normalization is enabled.
  - **Auto** *(default)*: Uses the track gain from file tags if present; otherwise RSPlayer's own EBU R128 measurement. Best choice for mixed libraries.
  - **FileTagsTrack**: Uses only `REPLAYGAIN_TRACK_GAIN` or `R128_TRACK_GAIN` from the file. Works for files already tagged by an external tool (rsgain, foobar2000, beets, MusicBrainz Picard, etc.). Files without the tag are not normalized.
  - **FileTagsAlbum**: Uses only `REPLAYGAIN_ALBUM_GAIN` or `R128_ALBUM_GAIN` from the file, which keeps the loudness differences between the tracks of an album. Files without the tag are not normalized.
  - **Calculated**: Ignores gain tags and normalizes RSPlayer's own background measurement (EBU R128 integrated loudness) to the target loudness.
- **Target LUFS:** The loudness that RSPlayer's own measurements are normalized to, from -40 to 0 LUFS (default: -18). Only visible when the normalization source is **Auto** or **Calculated**. It does not change gains that come from file tags: those bring a track to the level it was tagged for, normally -18 LUFS. `R128_*_GAIN` tags are defined relative to -23 LUFS, so RSPlayer adds 5 dB to match ReplayGain tags. With **Auto**, keep the target at -18 so tagged and untagged songs play equally loud.
- **Clipping protection:** If a file has ReplayGain peak tags (`REPLAYGAIN_TRACK_PEAK`, `REPLAYGAIN_ALBUM_PEAK`), a positive gain is lowered where needed so that the peak stays within full scale. Files without peak tags get the full gain.

## DSP Settings

The DSP (Digital Signal Processing) section provides a parametric equalizer for fine-tuning audio output. You can add multiple filters, each applied to specific channels or all channels.

Available filter types:

| Filter | Parameters |
|--------|------------|
| Peaking | Freq, Gain, Q |
| Low Shelf | Freq, Gain, Q/Slope |
| High Shelf | Freq, Gain, Q/Slope |
| Low Pass | Freq, Q |
| High Pass | Freq, Q |
| Band Pass | Freq, Q |
| Notch | Freq, Q |
| All Pass | Freq, Q |
| Low Pass FO | Freq |
| High Pass FO | Freq |
| Low Shelf FO | Freq, Gain |
| High Shelf FO | Freq, Gain |
| Gain | Gain |

DSP also supports loading built-in presets and importing CamillaDSP configuration files (.yml/.yaml).

## Music Library

![Music Library Settings](/_assets/settings_music_library.png)

The Music Sources section manages where rsplayer looks for your music files. You can combine multiple local directories and network shares.

Supported file extensions: `.flac`, `.wav`, `.aiff`, `.aif`, `.ape`, `.mp3`, `.mp2`, `.mp1`, `.m4a`, `.ogg`, `.oga`, `.opus`, `.caf`, `.mka`, `.weba`, `.dsf`, `.dff`, `.iso` (SACD disc images)

**Cue sheets:** an album ripped to one audio file with a `.cue` sheet (for example `Album.flac` + `Album.cue`, or `CDImage.ape` + `CDImage.ape.cue`) shows up as its separate tracks, with titles, artists and track numbers from the sheet. The album file itself is not listed. Sheets embedded in the file's `CUESHEET` tag work too. The sheet's `FILE` line may name a different extension than the actual file (a sheet written for `CD.wav` next to `CD.flac` is fine), and sheets in non-UTF-8 encodings such as Windows-1250 are read correctly. A sheet whose audio file is missing is ignored. When the folder already holds one file per track and the sheet just lists them (as EAC writes for split rips), the files are used as normal songs with their own tags; if a sheet places a track's start inside its file (a pregap at the start of the file), the tracks come from the sheet and the pregap is cut off. Cue sheets in remote (S3) libraries are not supported yet.

### Local Directories

- **Add Local Directory:** Click **Browse folders…** to pick a folder on the machine RSPlayer runs on. The browser starts from the usual places (your Music folder, removable drives, mounted shares; on Android the shared Music folder, internal storage and SD cards) and shows how many sub-folders and audio files each folder holds. Open folders until you reach your library, then click **Use this folder**. You can still type a full path and click "Add".
- The desktop and Android apps add your Music folder automatically on first start.
- **Remove:** Remove a directory from the music sources. No files are deleted on disk.
- After adding or removing directories, click **Update library** to scan for new tracks, or **Full rescan** to rebuild the entire library.

### Network Mounts

The Network Mounts section (collapsible) lets you mount remote SMB/CIFS or NFS shares directly from rsplayer.

- **Add Network Mount:** Provide a name (optional — auto-derived from share path if blank), type (SMB or NFS), server address, and share path. For SMB shares, you can optionally provide a username, password, and Windows domain. Clicking "Mount" creates the mount at `/mnt/rsplayer/<name>` and automatically registers it as a music directory.
- **Mount/Unmount:** Toggle mounting of saved network shares. Status indicators show whether each share is accessible (Read/Write, Read only, Not mounted, Not accessible).
- **At startup:** Saved shares are mounted automatically. If one cannot be reached yet, the server keeps trying every 15 seconds until it can (the desktop app stops after three tries).
- **Remove:** Unmounts (if rsplayer-managed) and removes the share from the saved list.
- **Detected Network Mounts:** Network filesystems already mounted on the system (e.g., via `/etc/fstab` or manually) are automatically detected and listed. Click "Save" to add them as music sources without re-mounting.

?> Network mount management is available only on Linux builds. On non-Linux builds the Network Mounts UI is hidden.

?> **Desktop app:** the desktop deb/rpm/arch packages ship a small privileged helper (`rsplayer-mount-helper`) so mounting works from the unprivileged desktop app, and depend on `pkexec` to run it. Authorization is handled by polkit: users with an active local session are authorized automatically, no password prompt, so no polkit authentication agent is needed (minimal window managers such as openbox work too). If you installed the package without its dependencies and mounting fails with "pkexec is not installed", install `pkexec` (Debian, Ubuntu, Raspberry Pi OS) or `polkit` (Fedora, Arch). The Flatpak and Snap desktop builds are sandboxed and cannot manage mounts; mount shares via the system (e.g. `/etc/fstab`) instead and they will appear under Detected Network Mounts.

## Multiroom

Synchronized playback across multiple RSPlayer devices on the same network. See the dedicated [Multiroom Playback](multiroom.md) page for setup, usage, and how it works.

- **Enable multiroom (synchronized playback):** Turns the feature on and makes this device discoverable by other RSPlayer instances. Requires a restart.
- **Room name:** The name other devices see for this instance (e.g. "Living room"). Defaults to the hostname.
- **Sync buffer (ms):** How far ahead audio is scheduled (default 750). Higher values are more robust against network jitter and slow CPUs; lower values react faster to play/seek. This delays all rooms equally — it does not shift rooms relative to each other.
- **Output latency trim (ms):** Per-room constant offset applied when this device plays as a follower. Positive values delay this room. Only needed for audio drivers that misreport their output latency; leave at 0 otherwise.

## Bluetooth Input

Lets phones and tablets play through RSPlayer like a Bluetooth speaker. In beta. Available in the Linux server packages and release binaries, with BlueZ. The section is hidden where Bluetooth input is not available. The [Bluetooth Input](bluetooth.md) page covers the requirements, pairing and other Bluetooth audio receivers on the same machine. Changes in this section take effect after Restart RSPlayer, except the pairing window.

- **Play from phones over Bluetooth:** Turns the Bluetooth service on. Off by default.
- **Name shown on phones:** The adapter's Bluetooth name while RSPlayer runs. Empty by default: the current name stays.
- **Pairing window (seconds):** How long new phones can pair after **Pair new phone**, from 30 to 3600, 180 by default. Anyone nearby can pair during the window. A change applies to the next window.
- **Extra output delay (ms):** Added to the delay reported to phones, for video sync with an amplifier or DAC that adds its own delay. From 0 to 2000, 0 by default.
- **Codecs:** The codecs offered to phones: aptX HD, aptX, Opus, AAC and SBC. aptX needs libfreeaptx, a C library (see [Requirements](bluetooth.md#requirements)). The other codecs are decoded in Rust. By default all of them except Opus, and aptX only if libfreeaptx is installed. With Opus offered next to other codecs, the Android phones tested switched codec about a second after a stream started in most setups, which interrupts the audio for about a second (see [Codecs](bluetooth.md#codecs)). The settings show a warning when it is on.
- **Adapter:** `hci0` by default. Not in the settings page: set `bluetooth_settings.adapter` through the settings API to use another adapter, such as `hci1`.

## Plugins

Lists the installed plugins, such as Spotify Connect, with their state: **Running**, **Off**, **Failed** or **Cannot run**, and the reason when there is one. See the [Plugins](plugins.md) page for installing them. Not in the Android app.

- **Enable plugins:** Turns all plugins on or off at once, without uninstalling them. On by default.
- **A switch per plugin**, and the plugin's own settings (for Spotify: the name shown in the apps, quality and network options).

Plugins read their settings when they start: changes apply after **Restart now**. `RSPLAYER_PLUGINS=off` in RSPlayer's environment (`/opt/rsplayer/env` for the service) keeps every plugin off whatever the settings say.

## Scrobbling

Reports what you play to [ListenBrainz](https://listenbrainz.org) and/or [Last.fm](https://www.last.fm). Both are off by default and can be turned on separately; changes take effect right away.

What is sent: artist, title, album (and album artist, track number, duration and MusicBrainz ids when your files have them), plus the time you started listening. Radio stations and podcast episodes are never scrobbled. A track is shown as "now playing" when it starts and counts as a scrobble once half of it, or 4 minutes, has been played (tracks of 30 seconds or less never count). Skipped-over parts (seeking forward) do not count as listened.

If a service cannot be reached, scrobbles are kept (up to 1000 per service, also across restarts) and sent later. "Now playing" updates are not kept.

### ListenBrainz

1. Log in at [listenbrainz.org](https://listenbrainz.org), open **Settings** and copy your **User token**.
2. In RSPlayer, paste it into **User token**, press **Test** (it shows the user the token belongs to) and turn **ListenBrainz** on.
3. **Server URL** stays at `https://api.listenbrainz.org` for the public service. For a self-hosted ListenBrainz or a compatible server such as [Maloja](https://github.com/krateng/maloja), enter its API address instead (for Maloja: `http://<maloja host>/apis/listenbrainz`) and the token that server gives you.

### Last.fm

Last.fm needs an API account of your own (scrobbling requests must be signed with its secret):

1. While logged in to Last.fm, open [last.fm/api/account/create](https://www.last.fm/api/account/create). Enter any application name (for example "RSPlayer at home"); the callback URL and homepage can stay empty.
2. Copy the **API key** and **Shared secret** into RSPlayer.
3. Press **Connect**, then **Allow access on Last.fm**: a Last.fm page opens where you allow access for your account.
4. Back in RSPlayer press **Finish connecting**. It then shows **Connected as** your user name and Last.fm is turned on.

**Disconnect** forgets the session (you can also revoke it on Last.fm under Settings, Applications). If Last.fm reports the session as invalid, RSPlayer disconnects, keeps the pending scrobbles and asks you to connect again.

?> Scrobbling works when RSPlayer plays the audio itself. In browser playback mode, and on a device that plays as a multiroom follower (the leader scrobbles), nothing is sent.

## Hardware

![RSPlayer Firmware (Control Board) USB Link](/_assets/settings_hardware.png)

- **Enable USB command channel:** Enables communication over a USB serial connection with custom rsplayer firmware control boards.
- **(When enabled):** Provides quick action buttons to **Power Off** or **Power On** the connected firmware hardware.

?>**Note:** The Alsa mixer and Volume step fields are hidden when the USB firmware link is enabled — volume is managed by the firmware in that case. On Linux, the control method is set automatically based on the selected audio interface; on non-Linux builds firmware integration is not available.

For DIY enthusiasts looking to integrate `rsplayer` with custom hardware, hardware designs and firmware are available in separate repositories:

- **Hardware Designs & KiCad Files:** [rsplayer_hardware](https://github.com/ljufa/rsplayer_hardware)
- **Firmware:** [rsplayer_firmware](https://github.com/ljufa/rsplayer_firmware)

## Sleep Timer

When the [sleep timer](usage.md?id=sleep-timer) ends, playback is always paused first. This section adds optional steps after the pause (both off by default, both may be on):

- **Power off (firmware control channel):** the same as the **Power Off** button under Hardware. Shown only when the USB command channel is enabled.
- **Shut down the system:** the same as the **Shutdown** button under System.

The choice is read when the timer ends, so a change applies to a timer that is already running. The steps also run when the timer ends while playback is already paused. The section is hidden in the desktop app, on Android and in demo mode, like the System buttons; on non-Linux servers the shutdown step is skipped.

## System

![System Settings](/_assets/settings_system.png)

| Button | Action |
|--------|--------|
| Restart RSPlayer | Restart the player process without rebooting |
| Restart system | Reboot the device |
| Shutdown system | Power off the device |

The current RSPlayer version is displayed at the bottom of this section.

> **Note:** When DSP or other settings that require restart are changed, RSPlayer will prompt you to restart. If you navigate away from Settings with unapplied changes, a confirmation dialog will warn you.

?> On non-Linux builds, system restart and shutdown actions are not supported and return a UI error notification.
