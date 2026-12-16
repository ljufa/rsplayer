//! RTP (RFC 3550) as used by A2DP: each read from the transport socket is
//! exactly one RTP packet. The payload format is codec-specific.

#[derive(Debug, PartialEq, Eq)]
pub struct RtpPacket<'a> {
    pub sequence: u16,
    pub timestamp: u32,
    pub marker: bool,
    pub payload: &'a [u8],
}

pub fn parse(packet: &[u8]) -> Option<RtpPacket<'_>> {
    if packet.len() < 12 {
        return None;
    }
    let version = packet[0] >> 6;
    let padding = packet[0] & 0x20 != 0;
    let extension = packet[0] & 0x10 != 0;
    let csrc_count = (packet[0] & 0x0f) as usize;
    if version != 2 {
        return None;
    }
    let marker = packet[1] & 0x80 != 0;
    let sequence = u16::from_be_bytes([packet[2], packet[3]]);
    let timestamp = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);

    let mut offset = 12 + 4 * csrc_count;
    if extension {
        let ext = packet.get(offset..offset + 4)?;
        let words = u16::from_be_bytes([ext[2], ext[3]]) as usize;
        offset += 4 + 4 * words;
    }
    let mut end = packet.len();
    if padding {
        end = end.checked_sub(*packet.last()? as usize)?;
    }
    let payload = packet.get(offset..end)?;
    Some(RtpPacket {
        sequence,
        timestamp,
        marker,
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_packet() {
        let mut p = vec![0x80, 0xe0, 0x00, 0x2a, 0, 0, 0x01, 0x00, 1, 2, 3, 4];
        p.extend_from_slice(&[0x05, 0x9c, 0xbd, 0x35]);
        let r = parse(&p).unwrap();
        assert_eq!(r.sequence, 42);
        assert_eq!(r.timestamp, 256);
        assert!(r.marker);
        assert_eq!(r.payload, &[0x05, 0x9c, 0xbd, 0x35]);
    }

    #[test]
    fn skips_csrc_extension_and_padding() {
        let mut p = vec![0xb1, 0x60, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]; // P=1, X=1, CC=1
        p.extend_from_slice(&[9, 9, 9, 9]); // one CSRC
        p.extend_from_slice(&[0xbe, 0xde, 0, 1, 7, 7, 7, 7]); // extension, 1 word
        p.extend_from_slice(&[0x01, 0x9c, 0x00]);
        p.extend_from_slice(&[0, 2]); // 2 bytes padding
        assert_eq!(parse(&p).unwrap().payload, &[0x01, 0x9c, 0x00]);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(&[0u8; 20]).is_none()); // version 0
        assert!(parse(&[0x80; 5]).is_none());
    }
}
