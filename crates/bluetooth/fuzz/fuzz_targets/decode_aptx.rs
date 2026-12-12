#![no_main]

use bluetooth::CodecKind;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| bluetooth_fuzz::decode(CodecKind::AptxHd, data));
