//! Runtime binding to the system's aptX library: `libfreeaptx` (preferred)
//! or `libopenaptx`, which share the same C API. Both are LGPL-2.1+. Loading
//! the shared library at runtime keeps this crate MIT and needs no headers
//! or dev package at build time. On Debian / Raspberry Pi OS:
//! `apt install libfreeaptx0`.
//!
//! The library is loaded once and kept for the life of the process.

use std::ffi::{c_int, c_uchar, c_void};
use std::sync::OnceLock;

use libloading::Library;

const CANDIDATES: [&str; 2] = ["libfreeaptx.so.0", "libopenaptx.so.0"];

type InitFn = unsafe extern "C" fn(hd: c_int) -> *mut c_void;
type FinishFn = unsafe extern "C" fn(ctx: *mut c_void);
type DecodeSyncFn = unsafe extern "C" fn(
    ctx: *mut c_void,
    input: *const c_uchar,
    input_size: usize,
    output: *mut c_uchar,
    output_size: usize,
    written: *mut usize,
    synced: *mut c_int,
    dropped: *mut usize,
) -> usize;

pub struct AptxLib {
    pub name: &'static str,
    init: InitFn,
    finish: FinishFn,
    decode_sync: DecodeSyncFn,
    _lib: Library,
}

static LIB: OnceLock<Result<AptxLib, String>> = OnceLock::new();

/// The loaded library, or why it could not be loaded.
pub fn get() -> Result<&'static AptxLib, &'static str> {
    LIB.get_or_init(load).as_ref().map_err(String::as_str)
}

fn load() -> Result<AptxLib, String> {
    let mut errors = Vec::new();
    for name in CANDIDATES {
        // SAFETY: loading a well-known system library whose initialisers have
        // no special requirements.
        match unsafe { Library::new(name) } {
            Ok(lib) => {
                // SAFETY: the signatures match freeaptx.h / openaptx.h.
                let symbols = unsafe {
                    (|| -> Result<(InitFn, FinishFn, DecodeSyncFn), libloading::Error> {
                        Ok((
                            *lib.get::<InitFn>(b"aptx_init\0")?,
                            *lib.get::<FinishFn>(b"aptx_finish\0")?,
                            *lib.get::<DecodeSyncFn>(b"aptx_decode_sync\0")?,
                        ))
                    })()
                };
                match symbols {
                    Ok((init, finish, decode_sync)) => {
                        log::debug!("aptX library: {name}");
                        return Ok(AptxLib {
                            name,
                            init,
                            finish,
                            decode_sync,
                            _lib: lib,
                        });
                    }
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
            }
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    Err(format!("no aptX library found ({}); install libfreeaptx", errors.join("; ")))
}

/// One decoder context (`struct aptx_context`), freed on drop.
pub struct Context {
    lib: &'static AptxLib,
    ctx: *mut c_void,
}

// SAFETY: a context is plain heap state with no thread affinity, and `&mut
// self` on every use keeps access exclusive.
unsafe impl Send for Context {}

/// Result of one `decode_sync` call.
pub struct Decoded {
    /// Bytes of 24-bit stereo PCM written (LLLRRR, little-endian).
    pub written: usize,
    pub synced: bool,
    /// Input bytes skipped while resynchronising after a parity error.
    pub dropped: usize,
}

impl Context {
    pub fn new(lib: &'static AptxLib, hd: bool) -> anyhow::Result<Self> {
        // SAFETY: aptx_init allocates and returns a context or NULL.
        let ctx = unsafe { (lib.init)(c_int::from(hd)) };
        if ctx.is_null() {
            anyhow::bail!("aptx_init failed");
        }
        Ok(Self { lib, ctx })
    }

    /// `output` must hold `input.len() / codeword * 24 + 24` bytes
    /// (`aptx_decode_sync` writes up to one extra sample group).
    pub fn decode_sync(&mut self, input: &[u8], output: &mut [u8]) -> Decoded {
        let (mut written, mut synced, mut dropped) = (0usize, 0 as c_int, 0usize);
        // SAFETY: the context is valid, and the buffers are valid for the given lengths.
        unsafe {
            (self.lib.decode_sync)(
                self.ctx,
                input.as_ptr(),
                input.len(),
                output.as_mut_ptr(),
                output.len(),
                &raw mut written,
                &raw mut synced,
                &raw mut dropped,
            );
        }
        Decoded {
            written: written.min(output.len()),
            synced: synced != 0,
            dropped,
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the context came from aptx_init and is freed exactly once.
        unsafe { (self.lib.finish)(self.ctx) };
    }
}
