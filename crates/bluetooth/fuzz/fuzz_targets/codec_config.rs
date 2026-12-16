#![no_main]

//! Capability and configuration bytes come from the phone (through BlueZ's
//! SelectConfiguration and SetConfiguration). aptX is included only with the
//! `aptx` feature. Without it the codec is a stub.

use bluetooth::CodecKind;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for kind in CodecKind::ALL {
        let codec = kind.codec();
        let _ = codec.select_configuration(data);
        let _ = codec.stream_format(data);
        let _ = codec.describe(data);
        let _ = codec.new_decoder(data);
    }
});
