# Plugins Architecture (Design)

> Plugins are part of RSPlayer since 6.0.0. User documentation: [Plugins](plugins.md).
>
> **Status:** implemented: the plugin protocol, a Rust SDK, the host that finds, starts and supervises plugins (event listener and receiver capabilities), the settings page, and Linux packages for plugins. In `rsplayer_plugins`: the Spotify Connect receiver (beta), the UPnP/DLNA renderer (beta), the AirPlay receiver (beta), plus `event-logger` and `test-tone` as templates. Catalog providers are design only and may change.

Community plugins let RSPlayer support online services and other integrations (Spotify Connect, AirPlay, Bandcamp, Internet Archive, Home Assistant, ...) without putting them in core. The motivating case is a Spotify Connect receiver.

Plugins live in their own repository, `rsplayer_plugins`: a Cargo workspace with one directory per plugin and a packaging script that builds a plugin into the folder layout RSPlayer loads. This repository has the protocol, the SDK and the host.

## Goals and Non-Goals

Goals:

- Third parties can write, publish and update plugins without an RSPlayer release.
- Plugin audio goes through the normal pipeline: resampling, DSP, VU, software volume, multiroom.
- A broken plugin (crash, a service changing its protocol) cannot take the player down.
- Legal and licensing risk of a plugin (unofficial clients, GPL code) stays in the plugin's repository.
- Plugins can be written in any language. Rust gets an SDK.
- Plugins do not depend on RSPlayer's internals, so RSPlayer can change without breaking them.

Non-goals (for now):

- Plugins shipping their own UI. The web UI renders plugin settings and browse results generically.
- Sandboxing. A plugin runs with RSPlayer's permissions (see [Security](#security)).
- Android. Android only runs executables bundled with the APK, so the host does not start there.

## Why Out-of-Process

A plugin is a separate executable that RSPlayer starts, supervises and talks to over a versioned protocol.

| Option | Why not |
|--------|---------|
| Dynamic libraries (`.so`/`.dll`/`.dylib`) | Rust has no stable ABI: plugins would need rebuilding for every RSPlayer and rustc version. A crash or panic across the boundary takes the player down. |
| WASM (wasmtime + WASI) | Good isolation, but receivers need raw sockets, mDNS and an async runtime, which WASI handles poorly today. Cranelift has no 32-bit ARM backend (older Raspberry Pis). |
| Separate process | Any language, crash isolation, independent release cycle and license. Costs one process and a little IPC. |

## Plugin Capabilities

The manifest declares which of these a plugin provides. One plugin may provide several. A host that does not know a declared capability (a plugin newer than the host) does not start the plugin and says so.

### Event Listener (implemented)

The plugin receives player events: track changes, play state, position, volume. Examples: Home Assistant, MQTT, notifications, custom scrobblers.

Plugins do **not** see `StateChangeEvent`. The host translates the few player events into the stable `PlayerEvent` type of the plugin API (`plugin_host/src/events.rs`). UI replies, library scans, VU levels and everything else stay inside. The built-in scrobblers already work from the same events and could become listener plugins once the API has settled.

### Receiver (implemented)

Something else (a phone app, a cloud service) picks what plays and the plugin delivers PCM. Examples: Spotify Connect (librespot), AirPlay, UPnP/DLNA renderer.

Player side (`crates/playback/src/rsp/external_input.rs`, `live_sink.rs`):

- A receiver is **not** the player's `PlaybackSource`. `ExternalInputs` puts it *in charge* of the output on top of local playback: local playback pauses like Pause, and the queue, the player's own source and its resume position stay as they were. Only for display, clients get `PlaybackSource::External { id, name }` (the UI shows "Playing from Spotify" with a Back to queue button).
- While a receiver is in charge, the UI shows the track, state and position it reports, and play, pause, next, previous and seek go to it as `InputControl`s. Its track's `Song::file` is `external:<plugin id>:<uri>`; such tracks are not scrobbled (the service does that itself) and not liked or counted.
- The player does not persist the receiver's state as its own (`PlayerService::pause_for_external` / `end_external`), so Back to queue continues the queue song where it was.
- Starting local playback by any path (play, next, a queue item, a station, Back to queue) runs the player's output-claimed hook first: the receiver gets `InputControl::Yield` and its output is closed before local playback opens it. Joining a multiroom group as a follower does the same (`PlayerService::claim_output`), and a grouped follower refuses receivers.
- Being in charge and holding the device are separate: the receiver opens a stream (`open_stream`, a `LiveSink`) while it plays and closes it when paused, so the device is free in between.
- The live sink plays PCM that arrives while it plays, through the normal output path (device rate conversion, DSP, VU, software volume). Two clock modes per stream: **paced** for decoders such as librespot (push blocks when 150 ms are queued, samples pass untouched) and **realtime** for network senders on their own clock (jitter buffer, rubato async resampler driven by a slow PI controller on the buffer level, at most 0.3 % speed change). A realtime stream opens the output at its first audio and plays silence while it primes, so the device period and delay are known before it starts; it then drops what is beyond the target and starts exactly at it. `LiveSink::latency()` reports the averaged delay (for Bluetooth delay reporting). `cargo run -p playback --example live_sink_probe` exercises it on the default device.

The arbiter works with any `InputController`: the built-in Bluetooth input (`crates/server/src/bluetooth_input/`, see [Bluetooth Input](bluetooth.md)) uses it the same way as plugins, with a realtime `LiveSink`. For plugins, the server adapts it to the host's `Receivers` trait (`crates/server/src/plugin_receivers.rs`): plugin tracks become songs with `file` = `external:<id>:<uri>`, controls become `receiver.control` messages.

Volume goes both ways while a plugin is in charge (`VolumeSync` in `crates/server/src/volume_sync.rs`, shared with the Bluetooth input), in percent of the player's volume range. The plugin's `receiver.volume` reports become `SetVol` system commands (saved and shown like a change from the UI); reports from a plugin not in charge are ignored, so an idle Spotify device never changes the volume. The player's volume changes reach the plugin as a `volume` control, and so does the current volume when it takes charge (read from the device then, since a PipeWire volume can change outside the player), so the phone's slider shows the player's volume. For a second after a plugin's report the player does not send its volume back (those changes are the report's echoes, or earlier steps of a dragged slider), and a report of the value the plugin was just told changes nothing. The player applies the volume (mixer or software gain); plugins must not scale the audio. With volume control off there is no sync.

### Catalog Provider (planned)

The plugin answers browse and search, and RSPlayer plays the result. Examples: Jamendo, Internet Archive, Bandcamp purchases, yt-dlp, possibly Qobuz or Tidal.

- `browse(path)`, `search(query)` return items in a small fixed model: container or playable, id, title, subtitle, artwork URL, duration.
- Playable items are song keys `plugin:<plugin_id>/<item_id>`, so they can go into the queue and playlists like `rs3:` keys do.
- At play time the host calls `resolve(item_id)`, because stream URLs usually expire. The answer is a URL with optional headers, which `HttpRangeSource` streams, or, if a URL is not possible, an encoded byte stream over the audio channel.
- **RSPlayer decodes** with Symphonia. The plugin never touches the audio, so quality, DSP and multiroom are the same as for local files.
- A queued item whose plugin is gone or disabled is skipped with a notification.

## Protocol

Defined in `crates/plugin_api` (`rsplayer_plugin_api`), which depends only on serde. API version: **1**.

### Control channel (implemented)

JSON-RPC 2.0 over the plugin's stdin and stdout, one message per line. Whatever the plugin writes to stderr goes to the RSPlayer log as `[plugin:<id>] ...`. A line on stdout that is not a protocol message is logged and skipped.

| Direction | Kind | Method | Params / result |
|-----------|------|--------|-----------------|
| host → plugin | request | `initialize` | `{api_version, plugin_id, host_version, data_dir, settings, audio?}` → `{api_version}`; `audio` = `{address, token}` for receivers |
| host → plugin | notification | `event` | a `PlayerEvent`, e.g. `{"type": "track_changed", "track": {...}}` (event listeners only) |
| host → plugin | notification | `shutdown` | none; stdin closes right after |
| plugin → host | notification | `notify` | `{level: "info" \| "error", message}`, shown in the web UI |
| plugin → host | notification | `receiver.activate` | none: take charge before audio (optional, opening a stream does it) |
| plugin → host | notification | `receiver.release` | none: the session ended, local playback shows again |
| plugin → host | notification | `receiver.now_playing` | `{track, image_url?}` |
| plugin → host | notification | `receiver.state` | `{state: "playing" \| "paused" \| "stopped"}` |
| plugin → host | notification | `receiver.position` | `{position_ms, duration_ms?}`, about once a second while playing |
| plugin → host | notification | `receiver.volume` | `{percent}`, 0 to 100: the remote side changed the volume |
| host → plugin | notification | `receiver.control` | `{action: "play" \| "pause" \| "next" \| "prev" \| "seek" \| "volume" \| "yield", position_ms?, volume_percent?}` |

- `initialize` is the first message. An error answer, no answer within 10 s, or another `api_version` counts as a failed start.
- Requests from a plugin to a method the host does not know get a `-32601` (method not found) error, so newer plugins can probe.
- Compatibility: a new API version only for breaking changes. Within a version, new optional fields, methods and event types may be added, and both sides ignore what they do not know (the SDK skips unknown event types).

Receiver reports sent before the plugin is in charge (a track announced before its audio starts) are kept and shown when it takes charge. So are its last reports when it yields: a plugin resuming the same track does not announce it again. `yield` means RSPlayer took the output back; the plugin should pause on its side, and takes charge again by opening a stream.

Planned: `browse`, `search`, `resolve` for catalogs, `settings_changed`.

### Audio channel (implemented, receivers)

A TCP connection to the loopback address from `initialize` (`audio.address`), so audio never waits behind JSON and it works the same on Linux, macOS and Windows. The host listens once a receiver is installed.

- The plugin connects and sends one JSON line: `{token, rate, channels, format: "f32le" | "s16le", clock: "paced" | "realtime"}`. The token is a secret per plugin run, so other local processes cannot play. The host answers `ok` or `error: <reason>` (not in charge and refused, for example on a multiroom follower).
- Then interleaved samples until the stream ends. One connection is one stream: the plugin closes it when playback pauses or stops (the output is freed) and connects again to resume or to change format. When RSPlayer takes the output back it closes the connection.
- **Paced** streams (decoders such as librespot) are acknowledged: after each read the host sends the total bytes it has taken so far (8 bytes, little endian), once they are in the live sink's queue, which waits while it is full. The plugin keeps at most 100 ms written but not acknowledged. Socket buffers alone would let it run seconds ahead, and a pause would be heard seconds late. **Realtime** streams get no acknowledgements; the live sink corrects their clock drift instead.
- Throughput is small (44.1 kHz stereo f32 is about 350 KB/s).

## Rust SDK

`crates/plugin_sdk` (`rsplayer_plugin_sdk`): blocking and std-only, so a plugin decides for itself whether it needs an async runtime. Implement the `Plugin` trait (`initialize`, `on_event`, `on_control`, `shutdown`, all optional) and call `rsplayer_plugin_sdk::run(plugin)` from `main`. `Host` (cloneable, usable from any thread) sends notifications and, for receivers, `now_playing`, `playback_state`, `position`, `volume`, `activate`, `release`, and opens audio streams: `open_audio(rate, channels, format, clock)` returns an `AudioWriter` (`write_f32` / `write_s16`, flow control included) that ends the stream when dropped and fails once RSPlayer took the output back. The SDK handles the handshake, version check, unknown methods and unknown events.

Example: `crates/plugin_sdk/examples/event_logger.rs` with its manifest `event_logger.plugin.toml` writes every player event to a file in its data directory. The receiver example is `test-tone` in `rsplayer_plugins`.

## Manifest

`plugin.toml` in the plugin's directory:

```toml
id = "event-logger"              # = directory name; a-z 0-9 - _
name = "Event logger"
version = "0.1.0"
api_version = 1
capabilities = ["event_listener"]
description = "Writes what the player does to a file."
homepage = "https://example.org"

[executable]                     # relative to the plugin's directory
default = "event_logger"
windows = "event_logger.exe"     # optional: linux, macos, windows

[[settings]]
key = "file_name"
label = "Log file"
type = "string"                  # string, secret, bool, int (min, max), enum (values)
default = "events.log"
```

The host refuses a plugin whose id is not its directory name, whose executable is not inside its directory, that needs another API version, or that declares no or unknown capabilities. Such a plugin is listed as invalid with the reason.

## Host

`crates/plugin_host`, started by the server after the HTTP servers (`crates/server/src/lib.rs`):

- **Install:** a plugin is a directory in `plugins/` of the data directory (the server's working directory, `/opt/rsplayer` for the service), or on Linux in `/usr/lib/rsplayer/plugins/`, where plugin packages install. The data directory comes first: a plugin there hides the packaged one with the same name, so a copy installed by hand overrides a package. It runs unless disabled in settings.
- **All off:** `plugin_settings.enabled` (Settings > Plugins > Enable plugins) starts no plugin; they are still listed. `RSPLAYER_PLUGINS=off` in the environment (for the service: `/opt/rsplayer/env`) does the same whatever the settings say, for troubleshooting.
- **Data:** each plugin gets `plugin_data/<id>/`, its working directory and the place for tokens and caches. It is kept when the plugin is replaced by a newer version.
- **Settings:** `Settings.plugin_settings.plugins.<id>` holds `enabled` (default true) and `settings` (values for the manifest's settings). The plugin gets the manifest defaults overridden by these values. Read once at server start.
- **Process:** started in its own process group, so Ctrl-C in a terminal does not kill plugins behind the host's back. No console window on Windows.
- **Supervision:** a plugin that exits or fails to start is restarted after 1 s, doubling up to a minute. A run of a minute resets the count. After five failures in a row it is marked failed, a notification says why, and it is not started again until the server restarts.
- **Stop:** on server shutdown every plugin gets `shutdown`, then stdin closes; a plugin still running after two seconds is killed. All plugins stop in parallel.
- **Status:** each plugin has a `PluginState` (invalid, disabled, starting, running, restarting, failed, stopped), available from `PluginHost::statuses()` for the settings page.
- Not started on Android, nor in demo mode.

## Trying the Example Plugin

```bash
cargo build -p rsplayer_plugin_sdk --example event_logger
mkdir -p .run/plugins/event-logger
cp target/debug/examples/event_logger .run/plugins/event-logger/
cp crates/plugin_sdk/examples/event_logger.plugin.toml .run/plugins/event-logger/plugin.toml
cargo make run_local
```

The log shows `Plugin event-logger running`, the web UI shows the plugin's notification, and playing something appends events to `.run/plugin_data/event-logger/events.log`.

The test-tone receiver, from `rsplayer_plugins` next to this repository:

```bash
cd ../rsplayer_plugins && scripts/package.sh test-tone --install ../rsplayer/.run
```

Five seconds after RSPlayer starts, it takes over: the player page shows "Playing from Test tone" and a 440 Hz "track" (at 10 % level), and play/pause/next/previous/seek control it. Back to queue (or playing anything local) makes it yield.

## Distribution

RSPlayer never downloads plugins: the user installs them, like RSPlayer itself.

1. **Packages (Linux):** each plugin is a deb, rpm and Arch package (`rsplayer-plugin-<id>`) installing into `/usr/lib/rsplayer/plugins/<id>/`, published as release assets of `rsplayer_plugins` and in the apt/dnf repository. They depend on the first RSPlayer version their protocol needs, and restart the service when installed or removed. Plugins have their own versions and releases, so a Spotify protocol change ships without an RSPlayer release.
2. **Archives (macOS, Windows, anywhere):** unpack a plugin directory into `plugins/` of the data directory. `scripts/package.sh` in `rsplayer_plugins` makes them.
3. **Plugin index (maybe later):** a list of plugins and archive URLs with checksums, for installing from the UI.

The SDK and the protocol crate stay in this repository, next to the host they must match. Plugins depend on them by a git dependency pinned to an RSPlayer release tag (later crates.io).

Desktop packages: Flatpak and Snap confinement cannot see `/usr/lib/rsplayer/plugins` and may restrict mDNS; archives in the data directory are the way there.

## Security

A plugin is arbitrary code running as the RSPlayer user. The install UI and the docs must say so. Within reach:

- Checksums in the index; no automatic updates without the user's confirmation.
- A plugin receives only its own settings.
- `secret` settings must be masked whenever settings leave the server (like the Subsonic password) once the settings page exists. Today the whole `Settings` tree, plugin values included, round-trips through `/api/settings`.
- On Linux, optional hardening later (separate user, no access to the music library unless needed).

## Spotify Connect Plugin (implemented, beta)

`plugins/spotify` in `rsplayer_plugins`, built on librespot 0.8 (no audio backend, rustls, the pure Rust mDNS responder, so it has no system library dependencies).

- A custom librespot `Sink` opens a paced f32 stream at 44.1 kHz on `start` (taking charge of the output) and closes it on `stop`. A refused or closed stream is a sink error, on which librespot pauses, so the apps show it paused.
- Player events become `now_playing` (title, artists, album, largest cover), `state` and `position` (librespot reports it every second). `SessionDisconnected` (another device took over) becomes `release`.
- Controls map to Spirc play, pause, next, previous, seek; `yield` pauses.
- A custom librespot `Mixer` does not scale the audio: Spotify volume changes become `receiver.volume`, and RSPlayer's `volume` control becomes `Spirc::set_volume`.
- Discovery announces only the default route's address (Docker bridges and VPNs would be unreachable), on a fixed login port (43210, a setting) so one firewall rule works. Logins come from the apps (zeroconf); librespot caches the credentials in the plugin's data directory.
- Needs Spotify Premium. Audio is at most 320 kbps Ogg Vorbis. When Spotify breaks librespot, a plugin update fixes it without an RSPlayer release.

## UPnP Renderer Plugin (implemented, beta)

`plugins/upnp` in `rsplayer_plugins`: a UPnP AV MediaRenderer:1 on std threads, with its own small SSDP, SOAP and GENA parts.

- The control app sends a URL; the plugin fetches it over HTTP (byte ranges when the server has them), decodes it with Symphonia and opens a paced f32 stream at the file's rate. A decoder thread runs 5 s ahead, because the live sink buffers only a fraction of a second.
- `SetNextAVTransportURI` gives gapless playback: the next track is opened 20 s before the end and written into the same stream when rate and channels match.
- `LiveSink` drops what it has queued when a stream closes, so 400 ms of silence follow the last track.
- Writes run on their own thread: a stuck output device blocks them, and the control app's actions must still be answered.
- UPnP has no "next" towards the control app. RSPlayer's Next plays the announced next track or ends the current one, on which apps that keep the playlist send the following track.
- `release` comes 10 s after a stop, since control apps stop between tracks.
- Only local addresses are served and called back, and only `http(s)` URLs are opened.

## AirPlay Receiver Plugin (implemented, beta)

`plugins/airplay` in `rsplayer_plugins`: classic AirPlay on `shairplay`, without its default `fairplay` feature.

- The phone's clock sets the pace: a realtime f32 stream. Our own 400 ms buffer comes first, because `shairplay` does not request lost packets again; it holds the ones behind a gap for up to 32 packets, then delivers them at once.
- `shairplay` reports a flush only with the next packet, so 0.8 s without audio counts as a pause.
- Play and pause are one toggle on the phone (DACP): it is sent only when it changes the state, and audio still arriving afterwards is ignored until the phone was silent for 0.5 s.
- Covers arrive as bytes and go into `image_url` as a data URL.
- iPhones hang up when RSA encryption (`et=1`) is not offered, which needs the AirPort Express key that `shairplay` contains.

## Roadmap

1. **Plugin core (done, 2026-12):** protocol crate, Rust SDK with an example, host (discovery, manifest checks, process supervision, handshake, notifications), event listener capability, plugin settings in `Settings`.
2. **Settings page (done, 2026-12):** Settings > Plugins lists the plugins (`GET /api/plugins`: status, description, declared settings), with a switch for all of them, one per plugin, and fields generated from the manifest settings (secrets as password fields). Changes apply after a restart; `settings_changed` without a restart is a possible follow-up.
3. **Receivers (done, 2026-12):** live sink, `ExternalInputs` arbiter, receiver protocol and audio channel in the API, host and SDK, test-tone receiver, volume both ways, Spotify Connect plugin in `rsplayer_plugins` (beta, waiting for a test with a Premium account).
4. **Catalog providers:** `plugin:` song keys, `resolve` into `HttpRangeSource`, generic browse/search page.
5. **Plugin index** and install from the UI.

## Code Map

| Location | Responsibility |
|----------|----------------|
| `crates/plugin_api/src/lib.rs` | API version, method names, `InitializeParams`, `PlayerEvent`, `Track`, `NotifyParams` |
| `crates/plugin_api/src/rpc.rs` | JSON-RPC `Message` (one type for all kinds), error codes |
| `crates/plugin_api/src/manifest.rs` | `Manifest`, `Capability`, `SettingSpec`, effective settings |
| `crates/plugin_sdk/src/lib.rs` | `Plugin` trait, `Host`, `run` / `run_with` |
| `crates/plugin_sdk/examples/` | `event_logger` example plugin and its manifest |
| `crates/plugin_host/src/discovery.rs` | Finding plugins, manifest checks |
| `crates/plugin_host/src/supervisor.rs` | One plugin's process: start, `initialize`, events, notifications, restarts, stop |
| `crates/plugin_host/src/events.rs` | `StateChangeEvent` to `PlayerEvent` |
| `crates/plugin_host/src/lib.rs` | `PluginHost`: start all, statuses, stop all |
| `crates/plugin_api/src/receiver.rs` | Receiver methods, `StreamHeader`, `ControlParams`, paced window |
| `crates/plugin_host/src/receiver.rs` | `Receivers` trait, token `Registry`, `AudioServer` (audio connections, acknowledgements) |
| `crates/server/src/plugin_receivers.rs` | `Receivers` on top of `ExternalInputs` |
| `crates/server/src/volume_sync.rs` | `VolumeSync`: the volume shared with the input in charge (plugins and Bluetooth) |
| `crates/server/src/bluetooth_input/` | The built-in Bluetooth input, the other user of `ExternalInputs` |
| `crates/api_models/src/plugin.rs` | `PluginSettings`, `PluginStatus`, `PluginState` |
| `crates/server/src/lib.rs` | `start_plugins`: paths, Android/demo exclusion, stop on shutdown |
| `crates/playback/src/rsp/external_input.rs` | `ExternalInputs`: which receiver is in charge, `InputControl`, streams |
| `crates/playback/src/rsp/live_sink.rs` | `LiveSink`: paced and realtime PCM playback, drift controller |
| `crates/server/src/player_commands.rs` | Transport commands to the receiver in charge |

## Open Questions

- Should a plugin be able to send transport commands to the player (a Home Assistant plugin pausing playback)? That needs a permission model: which plugin may control what.
- Does a catalog plugin need to provide artwork and metadata for queued items offline (cached in the host), or is it asked every time?
- Plugin index governance: who reviews submissions, and how a plugin is pulled.
