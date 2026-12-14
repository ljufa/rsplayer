# Plugins Architecture (Design)

> **Status:** implemented: the plugin protocol, a Rust SDK, and the host that finds, starts and supervises plugins, with the event listener and receiver capabilities (a test-tone receiver in `rsplayer_plugins` exercises the latter). Catalog providers are design only and may change.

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
- The live sink plays PCM that arrives while it plays, through the normal output path (device rate conversion, DSP, VU, software volume). Two clock modes per stream: **paced** for decoders such as librespot (push blocks when 150 ms are queued, samples pass untouched) and **realtime** for network senders on their own clock (jitter buffer, rubato async resampler driven by a slow PI controller on the buffer level, at most 0.3 % speed change). `cargo run -p playback --example live_sink_probe` exercises it on the default device.

The arbiter works with any `InputController`, so a future built-in receiver can use it as well as plugins. For plugins, the server adapts it to the host's `Receivers` trait (`crates/server/src/plugin_receivers.rs`): plugin tracks become songs with `file` = `external:<id>:<uri>`, controls become `receiver.control` messages.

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
| host → plugin | notification | `receiver.control` | `{action: "play" \| "pause" \| "next" \| "prev" \| "seek" \| "yield", position_ms?}` |

- `initialize` is the first message. An error answer, no answer within 10 s, or another `api_version` counts as a failed start.
- Requests from a plugin to a method the host does not know get a `-32601` (method not found) error, so newer plugins can probe.
- Compatibility: a new API version only for breaking changes. Within a version, new optional fields, methods and event types may be added, and both sides ignore what they do not know (the SDK skips unknown event types).

Receiver reports sent before the plugin is in charge (a track announced before its audio starts) are kept and shown when it takes charge. `yield` means RSPlayer took the output back; the plugin should pause on its side, and takes charge again by opening a stream.

Planned: `set_volume` / `volume_changed` for receivers, `browse`, `search`, `resolve` for catalogs, `settings_changed`.

### Audio channel (implemented, receivers)

A TCP connection to the loopback address from `initialize` (`audio.address`), so audio never waits behind JSON and it works the same on Linux, macOS and Windows. The host listens once a receiver is installed.

- The plugin connects and sends one JSON line: `{token, rate, channels, format: "f32le" | "s16le", clock: "paced" | "realtime"}`. The token is a secret per plugin run, so other local processes cannot play. The host answers `ok` or `error: <reason>` (not in charge and refused, for example on a multiroom follower).
- Then interleaved samples until the stream ends. One connection is one stream: the plugin closes it when playback pauses or stops (the output is freed) and connects again to resume or to change format. When RSPlayer takes the output back it closes the connection.
- **Paced** streams (decoders such as librespot) are acknowledged: after each read the host sends the total bytes it has taken so far (8 bytes, little endian), once they are in the live sink's queue, which waits while it is full. The plugin keeps at most 100 ms written but not acknowledged. Socket buffers alone would let it run seconds ahead, and a pause would be heard seconds late. **Realtime** streams get no acknowledgements; the live sink corrects their clock drift instead.
- Throughput is small (44.1 kHz stereo f32 is about 350 KB/s).

## Rust SDK

`crates/plugin_sdk` (`rsplayer_plugin_sdk`): blocking and std-only, so a plugin decides for itself whether it needs an async runtime. Implement the `Plugin` trait (`initialize`, `on_event`, `on_control`, `shutdown`, all optional) and call `rsplayer_plugin_sdk::run(plugin)` from `main`. `Host` (cloneable, usable from any thread) sends notifications and, for receivers, `now_playing`, `playback_state`, `position`, `activate`, `release`, and opens audio streams: `open_audio(rate, channels, format, clock)` returns an `AudioWriter` (`write_f32` / `write_s16`, flow control included) that ends the stream when dropped and fails once RSPlayer took the output back. The SDK handles the handshake, version check, unknown methods and unknown events.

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

- **Install:** a plugin is a directory in `plugins/` of the data directory (the server's working directory). It runs unless disabled in settings.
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

1. **Manual:** unpack a plugin directory into `plugins/`. Works now.
2. **Plugin index (planned):** a JSON file in a GitHub repository listing plugins, versions, per-target archive URLs and SHA-256 checksums. Settings can install and update from it. Inclusion is a light review (it builds, it does what it says), not an endorsement.

Desktop packages: Flatpak and Snap confinement may restrict running downloaded executables and mDNS; expect per-package work.

## Security

A plugin is arbitrary code running as the RSPlayer user. The install UI and the docs must say so. Within reach:

- Checksums in the index; no automatic updates without the user's confirmation.
- A plugin receives only its own settings.
- `secret` settings must be masked whenever settings leave the server (like the Subsonic password) once the settings page exists. Today the whole `Settings` tree, plugin values included, round-trips through `/api/settings`.
- On Linux, optional hardening later (separate user, no access to the music library unless needed).

## Example: Spotify Connect Plugin

Lives in its own repository, not in RSPlayer. Needs the receiver capability.

- librespot with a custom `Sink` that writes PCM to the audio channel.
- Spirc events become `now_playing` and `stream_started` / `stream_stopped`.
- Host `control` and `yield` map to Spirc play, pause, next, previous, seek.
- Volume both ways: Spotify's volume becomes RSPlayer's while it is in charge, and the reverse.
- Zeroconf announcement and login happen inside the plugin. Credentials are cached in its data directory.
- Needs Spotify Premium. Audio is at most 320 kbps Ogg Vorbis. When Spotify breaks librespot, a plugin update fixes it without an RSPlayer release.

## Roadmap

1. **Plugin core (done, 2026-12):** protocol crate, Rust SDK with an example, host (discovery, manifest checks, process supervision, handshake, notifications), event listener capability, plugin settings in `Settings`.
2. **Settings page:** list plugins with their status, enable/disable, render manifest settings, mask secrets, `settings_changed` without a restart.
3. **Receivers (done, 2026-12):** live sink, `ExternalInputs` arbiter, receiver protocol and audio channel in the API, host and SDK, test-tone receiver. Next: volume both ways, then the Spotify plugin in `rsplayer_plugins`.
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
| `crates/api_models/src/plugin.rs` | `PluginSettings`, `PluginStatus`, `PluginState` |
| `crates/server/src/lib.rs` | `start_plugins`: paths, Android/demo exclusion, stop on shutdown |
| `crates/playback/src/rsp/external_input.rs` | `ExternalInputs`: which receiver is in charge, `InputControl`, streams |
| `crates/playback/src/rsp/live_sink.rs` | `LiveSink`: paced and realtime PCM playback, drift controller |
| `crates/server/src/player_commands.rs` | Transport commands to the receiver in charge |

## Open Questions

- Should a plugin be able to send transport commands to the player (a Home Assistant plugin pausing playback)? That needs a permission model: which plugin may control what.
- Does a catalog plugin need to provide artwork and metadata for queued items offline (cached in the host), or is it asked every time?
- Plugin index governance: who reviews submissions, and how a plugin is pulled.
