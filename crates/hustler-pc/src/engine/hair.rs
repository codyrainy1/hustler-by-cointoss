//! Hair in the sun's shadow (`LARP_HAIR_TILE_SHADOWS`, on unless it is said to be off).
//!
//! The sun's shadows are made tile by tile, and a tile goes to the four programs for hair only where it lies in a box around some. The engine adds those
//! boxes when bit 28 of the hair's flags is set, and it sets that from three bytes which say, once at the start, that lamps have traced shadows of a
//! higher level than its own usual one. Without boxes hair with the sun behind it glows through all of it. Here the bit is always set; the three bytes
//! stay as they are, so nothing changes for the lamps. The engine's list of boxes has an end it does not go beyond.
//!
//! Taken from LarpSandwich Native (`crates/hustler-pc/src/engine/hair.rs`), which took it from LMB 0.8.1 (`apps/larp/src/hair.rs`, GPL-3.0-or-later;
//! larp-more-better and those it credits).

use std::sync::atomic::{AtomicU8, Ordering};

/// `cmp byte [..], 0; je; mov cl, [..]; or cl, [..]; mov eax, [rbp-10h]; movzx ecx, cl; and ecx, 1; shl ecx, 1Ch; jmp +5`: the bit from the bytes. Without
/// them the engine goes on at +0x3b10c8, and both ways meet at +0x3b10cd.
const BIT28_AT: usize = 0x3b_10a5;
const BIT28: [u8; 35] = [
    0x80, 0x3d, 0x34, 0x9a, 0x9c, 0x08, 0x00, 0x74, 0x1a, 0x8a, 0x0d, 0x75, 0x8b, 0x9a, 0x08, 0x0a,
    0x0d, 0x6e, 0x8b, 0x9a, 0x08, 0x8b, 0x45, 0xf0, 0x0f, 0xb6, 0xc9, 0x83, 0xe1, 0x01, 0xc1, 0xe1,
    0x1c, 0xeb, 0x05,
];
/// `mov eax, [rbp-10h]; mov ecx, 10000000h; jmp +3b10cd; nop`, over the first three instructions. Nobody comes to the others any more.
const SET_BIT28: [u8; 15] = [
    0x8b, 0x45, 0xf0, 0xb9, 0x00, 0x00, 0x00, 0x10, 0xeb, 0x1e, 0x0f, 0x1f, 0x44, 0x00, 0x00,
];

/// What the F10 setting asks for: 0 nothing, 1 off, 2 on.
static ASKED: AtomicU8 = AtomicU8::new(0);

pub(crate) fn set(on: Option<bool>) {
    ASKED.store(on.map_or(0, |on| 1 + u8::from(on)), Ordering::Release);
}

fn wanted(said: Option<&str>) -> bool {
    match ASKED.load(Ordering::Acquire) {
        0 => !said.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")),
        1 => false,
        _ => true,
    }
}

/// # Safety
/// The program of this build is mapped at `base`, and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) {
    if !wanted(std::env::var("LARP_HAIR_TILE_SHADOWS").ok().as_deref()) {
        return;
    }
    // SAFETY: by contract; the engine enters the block only at its first byte, and whole instructions give way to whole ones.
    let done = unsafe {
        let is = std::slice::from_raw_parts((base + BIT28_AT) as *const u8, BIT28.len());
        if is == BIT28 { super::change(base, BIT28_AT, &BIT28[..SET_BIT28.len()], &SET_BIT28, "hair in the sun's shadow") } else { Err("the code is another one".into()) }
    };
    match done {
        Ok(()) => tracing::info!("the engine: hair is in the sun's shadow"),
        Err(why) => tracing::warn!("the engine: hair in the sun's shadow is left as it is: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_on_unless_somebody_says_no() {
        set(None);
        assert!([None, Some(""), Some("on"), Some("1")].into_iter().all(wanted));
        assert!(![Some("0"), Some(" Off ")].into_iter().any(wanted));
        set(Some(false));
        assert!(!wanted(None));
        assert!(!wanted(Some("1")));
        set(Some(true));
        assert!(wanted(Some("0")));
        set(None);
    }

    #[test]
    fn the_jump_lands_where_the_block_ends() {
        // `jmp rel8` at +8 of the patch: the next instruction's address plus its operand.
        let after_jmp = BIT28_AT + 10;
        assert_eq!(SET_BIT28[8], 0xeb);
        assert_eq!(after_jmp + SET_BIT28[9] as usize, 0x3b_10cd);
        // The title's own `jmp +5` at the end of the block lands there too.
        assert_eq!(BIT28[33], 0xeb);
        assert_eq!(BIT28_AT + BIT28.len() + BIT28[34] as usize, 0x3b_10cd);
    }

    #[test]
    fn the_bytes_replaced_are_whole_instructions() {
        // `cmp byte [rip+d32], 0` (7), `je rel8` (2), `mov cl, [rip+d32]` (6).
        assert_eq!(&BIT28[..2], &[0x80, 0x3d]);
        assert_eq!(BIT28[7], 0x74);
        assert_eq!(&BIT28[9..11], &[0x8a, 0x0d]);
        assert_eq!(SET_BIT28.len(), 7 + 2 + 6);
        // `mov ecx, imm32`: bit 28 alone.
        assert_eq!(SET_BIT28[3], 0xb9);
        assert_eq!(
            u32::from_le_bytes(SET_BIT28[4..8].try_into().unwrap()),
            1 << 28
        );
    }
}
