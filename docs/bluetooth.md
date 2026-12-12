# Bluetooth Input

RSPlayer can work as a Bluetooth speaker. Phones, tablets and computers connect to it and play through its audio output, with the same EQ, volume and visualizer as local playback. While a phone plays, the player page shows its track, the codec and the position, and RSPlayer's buttons control the phone.

**Bluetooth input is in beta.** It has been tested with few phones and machines (see [Limits](#limits)). Please report what works and what doesn't.

Bluetooth input is available in the headless server on Linux with BlueZ. The deb, rpm and Arch packages and the release binaries include it. A server built from source needs the `bluetooth` feature, for example `cargo build --release -p rsplayer --features bluetooth`. It is not available in the desktop app, where the system's own audio server (PipeWire or PulseAudio) already receives Bluetooth audio. It is also not available in the Android app, on macOS or on Windows. macOS has no way for a program to receive Bluetooth audio, Windows plays received Bluetooth audio itself instead of handing it to a program, and on Android it is reserved for the system.

## Requirements

- Linux, a Bluetooth adapter and BlueZ (the `bluez` package) with `bluetoothd` running, reached over the system D-Bus. On systems with systemd, check with `systemctl status bluetooth`. The Raspberry Pi 3, 4, 5 and Zero W/2 W have an adapter built in, other machines need a USB dongle. In a container, see [Docker](#docker).
- The adapter must not be blocked. If `rfkill list` shows "Soft blocked: yes" for it, run `sudo rfkill unblock bluetooth`.
- No other Bluetooth audio receiver on the same machine. BlueALSA and the Bluetooth support of PulseAudio or PipeWire register their own receiver, and phones may connect to that one instead. See [Other Bluetooth audio receivers](#other-bluetooth-audio-receivers).
- For aptX and aptX HD, libfreeaptx. Without it, phones use AAC or SBC.
- A free audio device. When RSPlayer uses a `hw:` device, no other program can play to it at the same time.

The packages per distribution. The deb and rpm packages of RSPlayer recommend libfreeaptx and suggest BlueZ. The Arch package lists both as optional.

| Distribution | BlueZ | aptX (optional) |
|---|---|---|
| Debian, Raspberry Pi OS, Ubuntu | `bluez` | `libfreeaptx0` |
| Fedora | `bluez` | `libfreeaptx` from the RPM Fusion free repository |
| Arch | `bluez` (and `bluez-utils` for `bluetoothctl`) | `libfreeaptx` |

The service user needs access to BlueZ over D-Bus. The deb, rpm and Arch packages add the `rsplayer` user to the `bluetooth` group when that group exists. If you install BlueZ after RSPlayer, add it yourself:

```bash
sudo usermod -a -G bluetooth rsplayer
sudo systemctl restart rsplayer
```

### Docker

The container talks to the host's BlueZ through the host's system D-Bus socket. Without that socket the settings do not offer Bluetooth input. Mount it, and on hosts with AppArmor (Ubuntu, Debian 13 and others) lift Docker's default AppArmor profile, which blocks every D-Bus call:

```yaml
services:
  rsplayer:
    volumes:
      - /run/dbus/system_bus_socket:/run/dbus/system_bus_socket
    security_opt:
      - apparmor=unconfined
```

With `docker run`, add `-v /run/dbus/system_bus_socket:/run/dbus/system_bus_socket --security-opt apparmor=unconfined`. BlueZ runs on the host, and the other requirements above apply to the host. The image runs RSPlayer as root, which the host's BlueZ D-Bus policy allows. The image has no libfreeaptx, so phones use AAC or SBC. If the log shows "An AppArmor policy prevents this sender", the AppArmor option is missing.

## Turning it on

In the settings, section **Bluetooth Input**:

1. Switch on **Play from phones over Bluetooth**.
2. If you like, set the **Name shown on phones**, for example "Living room". If it stays empty, the adapter keeps its current name.
3. Press **Restart RSPlayer**. Changes in this section take effect after a restart, except the pairing window.

The section then shows whether the service runs (and if not, why), which phone is connected with which codec, and how long new phones can still pair.

Problems with Bluetooth never stop RSPlayer or local playback. If BlueZ is not running or the adapter is missing, RSPlayer shows a notification once and waits. It starts Bluetooth input as soon as BlueZ and the adapter are there, for example after `bluetoothd` was started or a USB dongle was plugged in. After a restart of `bluetoothd` it registers again by itself. [When something is missing](#when-something-is-missing) lists each case.

## Pairing a phone

New phones can find and pair with the player only during a pairing window, 180 seconds by default.

1. In the settings under **Bluetooth Input**, press **Pair new phone**. The section counts down how long new phones can still pair. The window closes as soon as a phone has paired or connected, and **Stop** ends it early.
2. On the phone, open the Bluetooth settings, search for new devices and pick the player's name.
3. Play something on the phone.

As long as no device is paired with the machine, the window also opens when RSPlayer starts, so the first phone can pair right away.

The pairing is accepted without a code. A phone that paired once can reconnect any time, also outside the window. When BlueZ asks RSPlayer about a connection, RSPlayer allows only audio. Other Bluetooth services, such as keyboards or network connections, are refused.

**Security:** During the pairing window anyone within Bluetooth range can pair and play. Open it only when you pair a phone. Outside the window the player is not visible to new devices and refuses new pairings.

**Other Bluetooth devices on the same machine:** While Bluetooth input is on, RSPlayer registers as the system's default Bluetooth agent, the program BlueZ asks when a device wants to pair or connect. So outside the pairing window, pairing a keyboard or a remote control the usual way is refused, and a device that is not trusted can only connect to audio. To pair such a device, run `bluetoothctl` and enter `agent on` and `default-agent` to take over pairing for the session, then `pair <address>` and `trust <address>`. A trusted device reconnects without asking RSPlayer.

On Android, open the device's Bluetooth settings (the gear icon next to the device) and choose **Speaker** as the device type. Headphone features such as spatial audio then stay off.

## While a phone plays

- The player page shows "Playing from" the phone's name, and the phone's track, album, position and codec, for example "aptX HD (Bluetooth) - 24 / 48000 Hz". **Back to queue** pauses the phone and continues the queue where it was, as for Spotify.
- **Play/pause, previous and next** in RSPlayer control the phone, also while it is paused. Seeking is not available: Bluetooth has no command for it, and RSPlayer says so.
- **Volume** is shared. The phone's volume buttons move RSPlayer's volume, and RSPlayer's volume moves the phone's slider. The phone sends the audio at full level and RSPlayer applies the volume with its configured volume control. When a phone starts playing, it takes over RSPlayer's current volume. A phone that only connects does not change it.
- **Starting something in RSPlayer**, such as a song, the queue, a radio station or a podcast episode, pauses the phone and plays that instead. Pressing play on the phone takes over again and stops RSPlayer's own playback. If the phone ignores the pause and keeps playing, it takes over again as soon as RSPlayer's own playback stops. When the phone disconnects, RSPlayer shows what it played before the phone, stopped, and play continues it where it was. Sounds the phone sends while its music is paused, such as notifications or the short sound when Bluetooth connects, are not played while RSPlayer plays something itself, and they don't stop it.
- EQ (DSP), the visualizer and resampling work as for local playback. Loudness normalization does not, because there is no file to measure.
- Songs from the phone are never scrobbled, liked or counted as plays. If the phone scrobbles by itself, that still works.

## Codecs

The phone picks a codec from the ones RSPlayer offers, usually the best one it supports.

| Codec | Quality | Notes |
|-------|---------|-------|
| aptX HD | 24-bit, 48 kHz | needs libfreeaptx |
| aptX | 16-bit, 44.1/48 kHz | needs libfreeaptx |
| AAC | 16-bit, 44.1/48 kHz | on Android, "HD audio: AAC" in the device's Bluetooth settings must be on |
| SBC | 16-bit, 44.1/48 kHz | every phone supports it |
| Opus | 48 kHz | off by default, see below |

RSPlayer decodes SBC, AAC and Opus itself, in Rust. **aptX and aptX HD are the exception.** They are decoded by libfreeaptx, a C library on the system that RSPlayer loads when it starts. There is no public aptX specification, and libfreeaptx is the decoder that Linux distributions ship. libfreeaptx is the open-source implementation that PipeWire uses too. It is based on FFmpeg's aptX code.

**Codecs** in the settings limits what is offered. Opus is off by default, and the settings show a warning when it is on. Offered next to other codecs, Opus made both Android phones tested switch codec about a second after a stream started. The audio then stops for about a second and continues with the new codec, with the usual delay. A Pixel 9a picked aptX HD and switched to Opus at every stream start. A Pixel 10 Pro XL stayed on aptX HD where aptX was offered, and without aptX it picked Opus and switched to AAC. Other phones may behave differently. With Opus as the only codec the Pixel 10 Pro XL stayed on Opus, but then devices without Opus cannot connect.

## Delay

Audio from the phone plays a fraction of a second late: RSPlayer keeps about 150 ms of audio in a buffer to ride out gaps in the radio link, plus about two and a half periods of the audio device, for its own buffer. On a Raspberry Pi 3B+ with a HiFiBerry Digi (86 ms period) that makes 0.37 seconds. A device with a shorter period has less delay. The delay is right from the start of a stream. The phone's clock never runs at exactly the speed of the DAC's clock, so RSPlayer plays the phone's audio up to 0.3 % faster or slower, which you can't hear. That way the buffer neither runs empty nor grows, however long the phone plays.

RSPlayer tells the phone the delay. Phones can use it to delay the picture of videos by as much, but not all do. The value is measured once a second and smoothed, so the phone sees the slow changes and not the short swings of the measurement. A new value is only sent when it differs from the last one by 20 ms or more, since a smaller error in the picture goes unnoticed. The Pixel 10 Pro XL accepts the value and keeps its own timing. Reporting the delay needs BlueZ 5.79 or newer. RSPlayer finds the version by running `bluetoothd --version` when it starts. With an older BlueZ, or if the version cannot be found, for example when RSPlayer runs in a container, the delay is not reported and the phone uses its own default.

On phones that use the reported delay, if the picture still runs ahead, for example because the amplifier or DAC adds its own delay, raise **Extra output delay**. The new value is used for the next connection after a restart.

## Settings

- **Play from phones over Bluetooth** turns the Bluetooth service on.
- **Name shown on phones** is the adapter's Bluetooth name while RSPlayer runs. If it is empty, the current name stays. The name applies to every program on the machine.
- **Pairing window** is how many seconds new phones can pair after **Pair new phone**, from 30 to 3600, 180 by default. After the window the adapter takes no new pairings. When the RSPlayer service stops, for example with `systemctl stop rsplayer`, at shutdown or when the package is removed, it restores the adapter's previous pairing settings and name. **Restart RSPlayer** in the settings exits at once and leaves them as they are. Phones paired with RSPlayer stay paired in BlueZ. Remove them with `bluetoothctl remove <address>`. A change applies to the next window without a restart.
- **Extra output delay (ms)** is added to the delay reported to phones, from 0 to 2000.
- **Codecs** are the codecs offered to phones. At least one stays checked.

RSPlayer uses the adapter `hci0`. To use another one, such as `hci1`, set `bluetooth_settings.adapter` through the settings API.

## Other Bluetooth audio receivers

Only one program on a machine should receive Bluetooth audio. If another one is registered, phones may connect to it instead of RSPlayer, or RSPlayer cannot start its service and logs "RegisterEndpoint ... failed". When RSPlayer starts its service and finds another receiver, it warns in the log and in a notification ("another program already receives Bluetooth audio on this adapter").

**BlueALSA:** Stop and disable it.

```bash
sudo systemctl disable --now bluealsa
```

Some systems start BlueALSA again whenever a Bluetooth audio device connects. To keep it from starting at all:

```bash
sudo mkdir -p /etc/systemd/system/bluealsa.service.d
printf '[Unit]\nConditionPathExists=/nonexistent\n' | sudo tee /etc/systemd/system/bluealsa.service.d/rsplayer.conf
sudo systemctl daemon-reload
sudo systemctl stop 'bluealsa-aplay@*' bluealsa
```

To undo this, delete `/etc/systemd/system/bluealsa.service.d/rsplayer.conf` and run `sudo systemctl daemon-reload`.

**PipeWire (WirePlumber):** Keep it from registering its own Bluetooth receiver. Create `/etc/wireplumber/wireplumber.conf.d/90-no-a2dp-sink.conf` with the content below, then restart WirePlumber. For a PipeWire that runs as a user, the same file under that user's `~/.config/` works too.

```
monitor.bluez.properties = {
  bluez5.roles = [ a2dp_source bap_source hfp_hf hfp_ag hsp_hs hsp_ag ]
}
```

**PulseAudio:** Comment out the line `load-module module-bluetooth-discover` in `/etc/pulse/default.pa`, or in the user's `~/.config/pulse/default.pa`, and restart PulseAudio.

**The audio device** is shared as with any other player. When RSPlayer uses a `hw:` device, no other program can play to it at the same time. See [Troubleshooting](troubleshooting.md#audio-wont-play-while-another-player-eg-squeezelite-is-running).

## Device class

Phones show the player as a computer unless the adapter reports itself as an audio device. To show it as a hi-fi device, add this to `/etc/bluetooth/main.conf`:

```ini
[General]
Class = 0x000428
```

Then run `sudo systemctl restart bluetooth` and restart RSPlayer. The class `0x000414` would show it as a loudspeaker.

## Limits

- One phone plays at a time.
- In multiroom, audio from a phone plays only in the room the phone is connected to. It is not sent to grouped rooms. While a room plays as a follower in a group, a phone that plays there is paused and RSPlayer shows a notification. A room that joins a group pauses the phone.
- The sleep timer pauses the phone after a number of minutes. **End of track** is not available while a phone plays, because RSPlayer cannot tell where the phone's tracks end.
- Seeking from RSPlayer is not available. Seek on the phone.
- Tested with a Pixel 10 Pro XL (Android 17) on a Raspberry Pi 3B+ with Debian 13 (trixie, BlueZ 5.82) and on an x86_64 laptop with Ubuntu 24.04 (BlueZ 5.72), and with a Pixel 9a on Fedora (BlueZ 5.88). Other phones may behave differently, for example with absolute volume.

## Troubleshooting

Check the log for lines about Bluetooth:

```bash
journalctl -u rsplayer.service -n 300 | grep -i bluetooth
```

- **"Not running" in the settings, or a notification "Bluetooth input: ..."**: A part is missing. See [When something is missing](#when-something-is-missing) for each message. If the log shows "AccessDenied", RSPlayer may not talk to BlueZ. Add `rsplayer` to the `bluetooth` group as described under [Requirements](#requirements).
- **"org.bluez.Error.Busy" in the log**: Another program, such as the desktop's Bluetooth settings, changed the adapter at the same moment. RSPlayer tries again a few times. If the notification stays, close the other program's Bluetooth settings and press **Pair new phone** again.
- **The phone connects, but the sound comes from somewhere else or not at all**: Another Bluetooth receiver took the connection. See [Other Bluetooth audio receivers](#other-bluetooth-audio-receivers).
- **The phone does not find the player**: No pairing window is open. Press **Pair new phone** in the settings and search again.
- **The phone shows an old name**: Phones keep the name the player had when they paired. Forget the player in the phone's Bluetooth settings and pair again, or rename it on the phone.
- **aptX is not offered**: Install libfreeaptx (see [Requirements](#requirements)) and restart RSPlayer. The log line "Bluetooth input ready on hci0, codecs: ..." lists what is offered, and "aptX not offered: ..." says why.
- **Dropouts, and a notification "... leaves out audio"**: The radio link can't carry the codec's bit rate, so the phone leaves out audio before sending it. This happens most with aptX HD, at a distance or through walls. Move the phone closer, or turn off aptX HD (or the codec the notification names) under **Codecs**. The phone then picks a codec with a lower bit rate the next time it connects.
- **Dropouts with aptX HD from a Linux computer**: PipeWire fills each aptX HD packet up to the maximum size. When the radio link uses the slower 2 Mbps packets, every audio packet needs three radio packets and the link can't keep up. Choose aptX or SBC-XQ in the computer's Bluetooth settings. The Pixel 10 Pro XL sends smaller packets and was not affected.
- **No sound and an output error**: Another program holds the audio device, or the device does not support 44.1 or 48 kHz. The same fixes as for local playback apply.

### When something is missing

In every case below RSPlayer and local playback keep running. Messages in quotes are in the log. When Bluetooth input can't run, the reason is also shown once as a notification and in the settings under **Bluetooth Input** until it runs.

| Situation | What RSPlayer does |
|---|---|
| No system D-Bus, for example Docker without the host's socket | The settings don't offer Bluetooth input. One warning in the log. |
| BlueZ not installed | "BlueZ is not installed (package bluez)". Bluetooth input starts by itself once BlueZ is installed and running. |
| `bluetoothd` stopped or masked | "BlueZ (bluetoothd) does not run, start the bluetooth service". Bluetooth input starts within seconds after `sudo systemctl start bluetooth`. While the service is enabled, D-Bus starts a stopped `bluetoothd` again as soon as a program asks for it, such as RSPlayer, PipeWire or `bluetoothctl`. To keep it off, disable or mask it. |
| `bluetoothd` restarted | The stream stops, RSPlayer registers again within a second, phones can connect again. |
| The system D-Bus restarted while RSPlayer runs (rare, usually only during an upgrade) | "the connection to the system D-Bus closed, restart RSPlayer to use Bluetooth input again". Local playback goes on. |
| No adapter | "no Bluetooth adapter hci0, waiting for it". Bluetooth input starts as soon as the adapter appears, for example a USB dongle. |
| Adapter blocked when RSPlayer starts | "powering adapter ... is it blocked, see rfkill?". Bluetooth input starts right after `sudo rfkill unblock bluetooth`. |
| Adapter blocked or switched off while RSPlayer runs | The stream stops and "adapter hci0 is off (switched off, or blocked: see rfkill list)" is shown. Once it is on again, phones can connect without a restart. |
| libfreeaptx missing | aptX and aptX HD are not offered, the log says "aptX not offered: ...". Phones use AAC or SBC. |
| Another Bluetooth audio receiver | "another program already receives Bluetooth audio on this adapter". Bluetooth input starts anyway, but phones may connect to the other receiver. See [Other Bluetooth audio receivers](#other-bluetooth-audio-receivers). |
| Audio device busy or missing | An output error in the log, tried again every 2 seconds while the phone plays. |
