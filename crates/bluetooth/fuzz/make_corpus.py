#!/usr/bin/env python3
"""Seed corpora for the fuzz targets, from ../tests/fixtures (and ffmpeg for
Opus). Each seed is a packet stream as the targets read it: a 16-bit
little-endian length, then that many bytes, repeated."""

import pathlib
import struct
import subprocess
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
FIXTURES = HERE.parent / "tests" / "fixtures"
CORPUS = HERE / "corpus"
PACKETS_PER_SEED = 8


def stream(packets):
    return b"".join(struct.pack("<H", len(p)) + p for p in packets)


def write_seeds(target, packets):
    out = CORPUS / target
    out.mkdir(parents=True, exist_ok=True)
    for i in range(0, len(packets), PACKETS_PER_SEED):
        (out / f"seed-{i // PACKETS_PER_SEED:03}").write_bytes(stream(packets[i : i + PACKETS_PER_SEED]))


def rtp(payload, seq):
    # V=2, PT=96, sequence, timestamp, SSRC 1
    return struct.pack(">BBHII", 0x80, 96, seq & 0xFFFF, seq * 128, 1) + payload


def loas_elements(data):
    out = []
    while len(data) >= 3:
        assert (data[0] << 3) | (data[1] >> 5) == 0x2B7, "LOAS sync"
        length = ((data[1] & 0x1F) << 8) | data[2]
        out.append(data[3 : 3 + length])
        data = data[3 + length :]
    return out


def sbc_frames(data):
    """Split raw SBC into frames (A2DP spec, SBC frame length)."""
    out = []
    while len(data) >= 4:
        assert data[0] == 0x9C, "SBC sync"
        blocks = (4, 8, 12, 16)[(data[1] >> 4) & 3]
        mode = (data[1] >> 2) & 3  # mono, dual, stereo, joint
        subbands = 8 if data[1] & 1 else 4
        bitpool = data[2]
        channels = 1 if mode == 0 else 2
        length = 4 + (4 * subbands * channels) // 8
        if mode in (0, 1):
            length += -(-(blocks * channels * bitpool) // 8)
        elif mode == 2:
            length += -(-(blocks * bitpool) // 8)
        else:
            length += -(-(subbands + blocks * bitpool) // 8)
        out.append(data[:length])
        data = data[length:]
    return out


def ogg_packets(data):
    """Opus packets from an Ogg stream, without the two header packets."""
    packets, current = [], b""
    while data:
        assert data[:4] == b"OggS", "Ogg page"
        segments = data[26]
        table = data[27 : 27 + segments]
        body = data[27 + segments :]
        offset = 0
        for size in table:
            current += body[offset : offset + size]
            offset += size
            if size < 255:
                packets.append(current)
                current = b""
        data = body[offset:]
    return packets[2:]


def main():
    # AAC: each RTP payload is one AudioMuxElement. latm gets the bare
    # elements, decode_aac the RTP packets the session would read.
    elements = loas_elements((FIXTURES / "sine.latm").read_bytes())
    write_seeds("latm", elements)
    write_seeds("decode_aac", elements)

    # SBC: media header (frame count) + up to 4 frames per packet.
    packets = []
    for name in ("sine.sbc", "sine_joint.sbc"):
        frames = sbc_frames((FIXTURES / name).read_bytes())
        packets += [bytes([len(frames[i : i + 4])]) + b"".join(frames[i : i + 4]) for i in range(0, len(frames), 4)]
    write_seeds("decode_sbc", packets)

    # Opus: 48 kHz stereo, 20 ms frames; media header (1 frame) + packet.
    with tempfile.TemporaryDirectory() as tmp:
        ogg = pathlib.Path(tmp) / "sine.opus"
        subprocess.run(
            ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
             "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1",
             "-ac", "2", "-c:a", "libopus", "-b:a", "128k", "-frame_duration", "20", str(ogg)],
            check=True,
        )
        write_seeds("decode_opus", [b"\x01" + p for p in ogg_packets(ogg.read_bytes())])

    # aptX HD: RTP packets of raw codewords (6 bytes per 4 samples).
    hd = (FIXTURES / "sine.aptx_hd").read_bytes()
    write_seeds("decode_aptx", [hd[i : i + 600] for i in range(0, len(hd), 600)])

    # Capabilities / configurations as phones send them.
    out = CORPUS / "codec_config"
    out.mkdir(parents=True, exist_ok=True)
    seeds = {
        "sbc_caps": bytes([0xFF, 0xFF, 2, 53]),
        "sbc_config": bytes([0x21, 0x15, 2, 53]),
        "aac_caps": bytes([0x80, 0x01, 0x8C, 0x84, 0xE2, 0x00]),
        "aac_config": bytes([0x80, 0x01, 0x04, 0x84, 0xE2, 0x00]),
        "opus_caps": bytes([0xE0, 0, 0, 0, 0x01, 0x00, 0x92]),
        "aptx_caps": bytes([0x4F, 0, 0, 0, 0x01, 0x00, 0xFF]),
        "aptx_hd_caps": bytes([0xD7, 0, 0, 0, 0x24, 0x00, 0xFF, 0, 0, 0, 0]),
    }
    for name, data in seeds.items():
        (out / name).write_bytes(data)

    for target in sorted(p.name for p in CORPUS.iterdir()):
        print(f"{target}: {len(list((CORPUS / target).iterdir()))} seeds")


if __name__ == "__main__":
    main()
