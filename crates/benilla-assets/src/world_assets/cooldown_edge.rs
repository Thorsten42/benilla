//! The line along a ClassicAPI cooldown's hand, the texture `interface\cooldown\edge.blp`: no 1.12
//! archive has it, and ClassicAPI's addon has no file of it either, as the DLL makes it from
//! texels of its own (`texture/Builtin.cpp`).
//!
//! Deviation: the picture is our own, a gold line of 32 texels a side where the DLL's is the later
//! client's at 16, because that one is not ours to ship.

/// The texture's game path, normalized.
pub(super) const PATH: &str = "interface\\cooldown\\edge.blp";

const SIDE: usize = 32;

/// How much of the row's alpha each column has, from the line's left texel to its right one.
const ACROSS: [(usize, u32); 4] = [(14, 1), (15, 3), (16, 3), (17, 1)];

/// The file: a palette BLP2 with 8 bits of alpha. The line stands on the middle of the picture and
/// runs up to its top edge, brightest there.
pub(super) fn file() -> Vec<u8> {
    const PALETTE: usize = 148;
    const TEXELS: usize = PALETTE + 256 * 4;
    let mut out = vec![0u8; TEXELS + 2 * SIDE * SIDE];
    let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, b"BLP2");
    put(4, &1u32.to_le_bytes());
    // Palettized, 8 bits of alpha, no mipmaps.
    put(8, &[1, 8, 8, 0]);
    put(12, &(SIDE as u32).to_le_bytes());
    put(16, &(SIDE as u32).to_le_bytes());
    put(20, &(TEXELS as u32).to_le_bytes());
    put(84, &(2 * (SIDE * SIDE) as u32).to_le_bytes());
    // Every texel is palette entry 0, blue first.
    put(PALETTE, &[0x28, 0xd4, 0xff, 0]);
    let half = SIDE / 2;
    for row in 0..half {
        let alpha = 255 * (half - row) as u32 / half as u32;
        for (column, share) in ACROSS {
            let at = TEXELS + SIDE * SIDE + row * SIDE + column;
            put(at, &[(alpha * share / 3) as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It decodes, to a line up from the middle that is gone below it.
    #[test]
    fn the_edge_is_a_line_from_the_middle_to_the_top() {
        let (w, h, rgba) = super::super::decode_by_name(PATH, &file()).expect("decodes");
        assert_eq!((w as usize, h as usize), (SIDE, SIDE));
        let texel = |x: usize, y: usize| &rgba[(y * SIDE + x) * 4..][..4];
        assert_eq!(texel(15, 0), [0xff, 0xd4, 0x28, 0xff]);
        assert_eq!(texel(16, 0), texel(15, 0));
        assert!(texel(15, 8)[3] < 0xff && texel(15, 8)[3] > 0);
        assert!((SIDE / 2..SIDE).all(|y| texel(15, y)[3] == 0));
        assert!((0..SIDE).all(|y| texel(12, y)[3] == 0 && texel(19, y)[3] == 0));
    }
}
