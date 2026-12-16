#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| bluetooth::codec::fuzzing::latm(&bluetooth_fuzz::packets(data)));
