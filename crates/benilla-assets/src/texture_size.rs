//! The sizes that make a texture under ClassicAPI's layer (the `classicapi` feature).
//!
//! 1.12.1's device path takes powers of two from 8 to 512
//! ([`benilla_formats::makes_device_texture`]). The DLL lets any width and any height through that
//! the graphics device holds, for every load of a file, the login screen's included.
//!
//! Deviation: a BLP file of more than 2 MiB draws, because the read buffer whose size leaves it
//! blank in the DLL has no counterpart here.
//!
//! Follows ClassicAPI's `texture/DimensionGate.cpp`.

use std::sync::atomic::{AtomicU32, Ordering};

/// The largest side of a 2D texture on this device. The value before the device is known is what
/// wgpu's default limits promise.
static LARGEST_SIDE: AtomicU32 = AtomicU32::new(8192);

/// Tell the size rule what the graphics device holds, as the asset store opens.
pub fn set_largest_texture_side(side: u32) {
    LARGEST_SIDE.store(side, Ordering::Relaxed);
}

/// Whether the device holds a texture of this size: no side is 0 or over its largest.
pub(crate) fn device_holds(width: u32, height: u32) -> bool {
    let sides = 1..=LARGEST_SIDE.load(Ordering::Relaxed);
    sides.contains(&width) && sides.contains(&height)
}

/// The size a `.tga`'s header makes a texture at, or `None` where it makes none and the next
/// candidate is tried.
pub(crate) fn tga_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if cfg!(feature = "classicapi") {
        benilla_formats::tga_header_size(bytes).filter(|&(w, h)| device_holds(w, h))
    } else {
        benilla_formats::tga_texture_size(bytes)
    }
}

#[cfg(all(test, feature = "classicapi"))]
mod tests {
    use super::*;

    fn header(width: u16, height: u16) -> Vec<u8> {
        let mut out = vec![0u8; 18];
        out[2] = 2;
        out[12..14].copy_from_slice(&width.to_le_bytes());
        out[14..16].copy_from_slice(&height.to_le_bytes());
        out[16] = 32;
        out
    }

    /// The documentation's own examples load: a 397x385 photo, a 1919x1079 screenshot and a
    /// 32x1024 strip. A side of 0 or over the device's largest makes no texture.
    #[test]
    fn any_size_the_device_holds_makes_a_texture() {
        for (w, h) in [
            (397, 385),
            (1919, 1079),
            (32, 1024),
            (1, 1),
            (4, 4),
            (8192, 8),
        ] {
            assert_eq!(
                tga_size(&header(w, h)),
                Some((u32::from(w), u32::from(h))),
                "{w}x{h}"
            );
        }
        for (w, h) in [(0, 8), (8, 0), (8193, 8), (8, 8193)] {
            assert_eq!(tga_size(&header(w, h)), None, "{w}x{h}");
        }
        assert_eq!(tga_size(&[0; 17]), None, "a header that does not open");
    }
}
