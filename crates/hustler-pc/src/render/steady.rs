//! Steady indirect light: Beer's newer temporal GI resolve runs in place of the pack's own compute program
//! `34fb51b8a0312e82` when it declares the same bindings (from VODKA via Darner / Volteone's GI Experimental
//! release; see `shaders/gi_steady.hlsl` and `NOTICE` in the README). It smooths indirect light in dark
//! places and glossy light on far ceilings while the view rests, and blends a whole history over a longer
//! run when the view moves.
//!
//! Chosen once when the pack is opened: the pipelines are made with it, so a menu change waits for the
//! next start. `LARP_STEADY_LIGHT=0` turns it off as the startup default; the `steady_light` setting and
//! menu entry override that.
use std::sync::atomic::{AtomicBool, AtomicI8, Ordering};

use super::desc::Stage;

const RESOLVE: u64 = 0x34fb_51b8_a031_2e82;
const TABLED: &[u8] = include_bytes!("../../shaders/gi_steady_tabled.dxil");
const LISTS: &[u8] = include_bytes!("../../shaders/gi_steady_lists.dxil");

// -1 no menu value (environment/default), 0 off, 1 on.
static ASKED: AtomicI8 = AtomicI8::new(-1);
static FROZEN: AtomicBool = AtomicBool::new(true);
static LOCKED: AtomicBool = AtomicBool::new(false);
static LOGGED: AtomicBool = AtomicBool::new(false);

fn env_on() -> bool {
    !matches!(
        std::env::var("LARP_STEADY_LIGHT")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Ok("0" | "off" | "false" | "no" | "disabled")
    )
}

/// The player's `steady_light` choice. `None` returns to `LARP_STEADY_LIGHT`, then on.
pub(crate) fn ask(on: Option<bool>) {
    ASKED.store(
        match on {
            None => -1,
            Some(false) => 0,
            Some(true) => 1,
        },
        Ordering::Relaxed,
    );
}

/// The program selection is fixed when the renderer opens its pack (at startup, after the settings are read).
pub(crate) fn freeze() {
    if !LOCKED.swap(true, Ordering::AcqRel) {
        let on = match ASKED.load(Ordering::Acquire) {
            -1 => env_on(),
            0 => false,
            _ => true,
        };
        FROZEN.store(on, Ordering::Release);
    }
}

fn enabled() -> bool {
    FROZEN.load(Ordering::Acquire)
}

/// The DXBC container part named `name`.
pub(super) fn part<'a>(code: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let count = u32_at(code, 28)? as usize;
    for i in 0..count.min(64) {
        let at = u32_at(code, 32 + 4 * i)? as usize;
        if code.get(at..at + 4)? == name {
            let len = u32_at(code, at + 4)? as usize;
            return code.get(at + 8..at + 8 + len);
        }
    }
    None
}

pub(super) fn u32_at(code: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(code.get(at..at + 4)?.try_into().ok()?))
}

/// The resource declarations of a shader's `PSV0` part: `[kind, space, register, register]` each, sorted.
pub(super) fn declared(code: &[u8]) -> Option<Vec<[u32; 4]>> {
    let d = part(code, b"PSV0")?;
    let list = 4 + u32_at(d, 0)? as usize;
    let count = u32_at(d, list)? as usize;
    let size = u32_at(d, list + 4)? as usize;
    if size < 16 {
        return None;
    }
    let end = list.checked_add(8)?.checked_add(count.checked_mul(size)?)?;
    if end > d.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for n in 0..count {
        let at = list + 8 + n * size;
        out.push([
            u32_at(d, at)?,
            u32_at(d, at + 4)?,
            u32_at(d, at + 8)?,
            u32_at(d, at + 12)?,
        ]);
    }
    out.sort_unstable();
    Some(out)
}

fn pick(code: &[u8]) -> Option<&'static [u8]> {
    let want = declared(code)?;
    [TABLED, LISTS].into_iter().find(|form| declared(form).as_deref() == Some(want.as_slice()))
}

/// A newer steady-light program for the pack's `code` of `hash`/`stage`, if it declares just what the pack's does.
pub(super) fn replace(hash: u64, stage: Stage, code: &[u8]) -> Option<&'static [u8]> {
    if hash != RESOLVE || stage != Stage::Compute || !enabled() {
        return None;
    }
    let picked = pick(code)?;
    if !LOGGED.swap(true, Ordering::Relaxed) {
        tracing::info!("PC renderer: steady indirect light resolves in place of the pack's program");
    }
    Some(picked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(decl: &[[u32; 4]], kind: u32, space: u32, register: u32) -> bool {
        decl.iter().any(|r| r[..3] == [kind, space, register])
    }

    #[test]
    fn the_two_forms_declare_their_own_bindings() {
        let tabled = declared(TABLED).expect("tabled PSV0");
        let lists = declared(LISTS).expect("lists PSV0");
        // Root constants b128..b131 and textures in space 2: the tabled pack translation.
        assert!(has(&tabled, 2, 1, 131) && has(&tabled, 3, 2, 19));
        assert!(!has(&tabled, 4, 1, 253));
        // Slot lists and their shifts: the plain translation.
        assert!(has(&lists, 4, 1, 253) && !has(&lists, 2, 1, 128));
        assert_ne!(tabled, lists);
    }

    #[test]
    fn a_pack_with_the_same_bindings_picks_its_form() {
        // A pack's program declaring these bindings picks the tabled steady form; the other form does not match it.
        assert!(pick(TABLED).is_some_and(|f| f == TABLED));
        assert!(pick(LISTS).is_some_and(|f| f == LISTS));
        assert!(pick(b"not a DXBC container").is_none());
    }
}
