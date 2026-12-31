# Plugins

> Plugins need RSPlayer 6.0.0 or newer.

Plugins add services to RSPlayer, such as Spotify Connect, without making them part of RSPlayer itself. A plugin is a separate program: when an online service changes, an update of the plugin fixes it, without a new RSPlayer release. Plugins live in their own repository, [rsplayer_plugins](https://github.com/ljufa/rsplayer_plugins).

| Plugin | What it does |
|:---|:---|
| [Spotify](https://github.com/ljufa/rsplayer_plugins/tree/main/plugins/spotify) | Spotify Connect: RSPlayer shows up as a speaker in the Spotify apps (Premium needed) |
| [UPnP](https://github.com/ljufa/rsplayer_plugins/tree/main/plugins/upnp) | UPnP/DLNA renderer: control apps on the network play to RSPlayer |
| [AirPlay](https://github.com/ljufa/rsplayer_plugins/tree/main/plugins/airplay) | AirPlay receiver: RSPlayer shows up as a speaker on iPhones, iPads and Macs |

Plugins run on Linux, macOS and Windows, not in the Android app.

## Installing a plugin

RSPlayer never downloads plugins: you install the ones you want. **A plugin runs with RSPlayer's permissions, so install only plugins you trust.**

**Linux packages.** Each plugin is a deb and rpm package named `rsplayer-plugin-<name>`, attached to the [plugin releases](https://github.com/ljufa/rsplayer_plugins/releases). It works with the RSPlayer server and the desktop app (installed from deb or rpm), installs into `/usr/lib/rsplayer/plugins/`, and restarts the RSPlayer service:

```bash
sudo apt install ./rsplayer-plugin-spotify_0.1.0_arm64.deb     # Raspberry Pi OS, Debian, Ubuntu
sudo dnf install ./rsplayer-plugin-spotify-0.1.0-1.x86_64.rpm  # Fedora
```

Restart the desktop app after installing. Removing the package removes the plugin. If you installed RSPlayer with `install.sh` (from RSPlayer's apt/dnf repository), plugins come from there too and update with the system: `sudo apt install rsplayer-plugin-spotify` or `sudo dnf install rsplayer-plugin-spotify`.

**Archives (any system).** Unpack the plugin's archive into the `plugins` folder of RSPlayer's data directory and restart RSPlayer. The data directory is `/opt/rsplayer` for the Linux server. A plugin there takes precedence over an installed package with the same name. The Flatpak and Snap desktop apps cannot see `/usr/lib/rsplayer/plugins`, so use archives there.

## Settings

Settings, Plugins lists the installed plugins with their state:

- **Running**, **Off**, **Failed** or **Cannot run**, with the reason when there is one (for example a plugin made for a newer RSPlayer).
- A switch per plugin, and the plugin's own settings (for Spotify: the name shown in the apps, quality, and network options).
- **Enable plugins** turns all of them off at once, without uninstalling anything.

Plugins read their settings when they start: after a change, use "Restart now".

When something misbehaves and you want to rule plugins out, set `RSPLAYER_PLUGINS=off` in RSPlayer's environment (for the service, add it to `/opt/rsplayer/env` and restart). No plugin runs then, whatever the settings say, and the Plugins section shows a warning. RSPlayer's log shows each plugin's messages as `[plugin:<name>]` lines.

## Spotify Connect

With the Spotify plugin installed, RSPlayer appears as a speaker (named "RSPlayer", changeable in its settings) in the Spotify apps on the same network. **Spotify Premium is needed.**

1. In a Spotify app (phone, desktop or web), open the device list and pick RSPlayer. The app logs the device in; the login is saved, so RSPlayer stays in the device list after a restart.
2. Spotify plays through RSPlayer: your output device, DSP equalizer and volume control apply. The player page shows "Playing from Spotify" with the track and cover.
3. RSPlayer's buttons control Spotify (play, pause, next, previous, seek), and RSPlayer's volume and the app's volume slider follow each other.
4. Your queue stays where it was. Playing anything in RSPlayer itself, or pressing "Back to queue", pauses Spotify; pressing play in the Spotify app takes over again.

Spotify tracks are not scrobbled by RSPlayer (Spotify does that itself) and do not count as plays in your library. A room that follows a multiroom group does not play Spotify; the group's leading room can. The plugin is built on [librespot](https://github.com/librespot-org/librespot), which is not affiliated with Spotify. Audio is Ogg Vorbis, at most 320 kbit/s.

### When the Spotify app does not show RSPlayer

The apps find RSPlayer with mDNS (UDP port 5353) and log it in on TCP port 43210 (changeable in the plugin's settings). Allow both in a firewall, for example with firewalld:

```bash
sudo firewall-cmd --permanent --add-service=mdns --add-port=43210/tcp && sudo firewall-cmd --reload
```

- The phone must be on the same network, not a guest network that isolates devices.
- On a machine with several networks (Docker, VPN), the plugin announces the address of the default route. If that is the wrong one, set "Network address to announce" in the plugin's settings.
- To log out, delete `plugin_data/spotify/credentials.json` in RSPlayer's data directory and restart RSPlayer.

## UPnP/DLNA renderer

With the UPnP plugin installed, RSPlayer appears as a player (a "renderer", named "RSPlayer", changeable in its settings) in UPnP/DLNA control apps on the same network. The app picks the music, for example from a media server such as MiniDLNA or a NAS, and RSPlayer fetches, decodes and plays it.

- Your output device, DSP equalizer and volume control apply, and the player page shows the track with its cover. RSPlayer's volume and the app's follow each other.
- Play, pause, seek and "previous" (back to the start of the track) work from RSPlayer too. "Next" goes to the next track if the app announced one; otherwise it ends the track, on which most apps send the following one.
- Your queue stays where it was. Playing anything in RSPlayer itself pauses the app's track. Ten seconds after the app stops, RSPlayer shows its own queue again.
- Formats: FLAC, ALAC, WAV, AIFF, MP3, AAC, Ogg Vorbis and raw PCM, without gaps between tracks when the app announces the next one.

Apps find RSPlayer with SSDP (UDP port 1900) and control it on TCP port 49494 (changeable in the plugin's settings). Allow both in a firewall, for example with firewalld:

```bash
sudo firewall-cmd --permanent --add-port=1900/udp --add-port=49494/tcp && sudo firewall-cmd --reload
```

UPnP has no login: anyone on your local network can play to the renderer.

## AirPlay

With the AirPlay plugin installed, RSPlayer appears as a speaker (named "RSPlayer", changeable in its settings) on iPhones, iPads and Macs on the same network. On an iPhone, open Control Center, tap the AirPlay icon and pick it.

- Your output device, DSP equalizer and volume control apply. The device's volume slider sets RSPlayer's volume; iPhones ignore changes in the other direction.
- Play, pause, next and previous work from RSPlayer too, seeking only on the device. Title and cover appear when the app sends them.
- Your queue stays where it was. Playing anything in RSPlayer itself pauses the device.
- It is classic AirPlay (AirPlay 1): lossless 44.1 kHz/16-bit stereo, without AirPlay 2's multi-room and without video. Poor Wi-Fi causes short dropouts.

Devices find RSPlayer with mDNS (UDP port 5353), connect on TCP port 5000 (changeable in the plugin's settings) and send audio to changing UDP ports. In a firewall, allow your local network, for example with firewalld (use your own network's address):

```bash
sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 accept' && sudo firewall-cmd --reload
```

There is no password: anyone on your local network can play to RSPlayer. The plugin is built on [shairplay](https://github.com/metaneutrons/shairplay-rust) and not affiliated with Apple; its [README](https://github.com/ljufa/rsplayer_plugins/tree/main/plugins/airplay#licenses-and-the-airport-key) explains the AirPort key it uses.

## Writing a plugin

Plugins are usually written in Rust with the RSPlayer plugin SDK, but any program that speaks the protocol (JSON lines on standard input and output) works. Start from a template in `rsplayer_plugins`, and see [Plugins Architecture](plugins_architecture.md) for the protocol.
