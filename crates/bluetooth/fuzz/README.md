# Fuzz targets

Everything a phone controls: RTP packets, the decoders (SBC, AAC with our
LATM parser, Opus, aptX HD), and the codec capability and configuration
bytes. Needs nightly Rust and `cargo install cargo-fuzz`.

| Target | Input |
|---|---|
| `latm` | `AudioMuxElement`s, parsed in order |
| `decode_sbc`, `decode_aac`, `decode_opus` | packets, each also run through the RTP parser |
| `decode_aptx` | aptX HD packets. Needs `--features aptx` and libfreeaptx |
| `codec_config` | capability / configuration bytes for every codec |

Packet streams are a 16-bit little-endian length, then that many bytes,
repeated.

```sh
cd crates/bluetooth/fuzz
python3 make_corpus.py   # seeds from ../tests/fixtures (Opus: ffmpeg)
cargo +nightly fuzz run -O --target x86_64-unknown-linux-gnu decode_aac -- -max_total_time=1800
```

`--target` is needed where the default target is not the host's. The
crate exposes its private parsers to these targets through
`codec::fuzzing`, built only with `--cfg fuzzing`.
