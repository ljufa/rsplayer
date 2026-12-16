//! Shared helpers for the fuzz targets.

use bluetooth::CodecKind;

/// Split fuzz input into packets: a 16-bit little-endian length, then that
/// many bytes (fewer at the end of the input).
pub fn packets(mut data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while let [lo, hi, rest @ ..] = data {
        let len = usize::from(u16::from_le_bytes([*lo, *hi])).min(rest.len());
        out.push(&rest[..len]);
        data = &rest[len..];
    }
    out
}

/// Feed every packet to the RTP parser and to a decoder for `kind`, set up
/// with the configuration our own capabilities select (as with a phone that
/// offers exactly what we offer).
pub fn decode(kind: CodecKind, data: &[u8]) {
    let codec = kind.codec();
    let config = codec
        .select_configuration(&codec.capabilities())
        .expect("our own capabilities select a configuration");
    let mut decoder = codec.new_decoder(&config).expect("decoder for our own configuration");
    let mut out = Vec::new();
    for packet in packets(data) {
        bluetooth::codec::fuzzing::rtp(packet);
        out.clear();
        let _ = decoder.decode(packet, &mut out);
    }
}
