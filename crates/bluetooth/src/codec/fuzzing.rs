//! Entry points for the fuzz targets in `fuzz/`, for parsers that are not
//! public. Only built with `--cfg fuzzing` (cargo-fuzz). Not an API.

use super::latm::LatmParser;

/// Parse `AudioMuxElement`s in order, as the AAC decoder does (the parser
/// keeps the last `StreamMuxConfig`).
pub fn latm(elements: &[&[u8]]) {
    let mut parser = LatmParser::default();
    for element in elements {
        let _ = parser.parse(element);
    }
}

pub fn rtp(packet: &[u8]) {
    let _ = crate::rtp::parse(packet);
}
