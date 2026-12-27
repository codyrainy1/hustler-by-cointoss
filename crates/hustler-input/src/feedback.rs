//! In-game "Vibration & Haptics Strength" gate (#17).
//!
//! The title scales its own rumble, adaptive trigger, and `PadHaptics` levels
//! for positions 1..=10, but at 0 it can still submit nonzero GameInput rumble,
//! trigger effects, and `PadHaptics` audio. Mute all three at 0 and discard any
//! queued audio/trigger/motor requests without applying a second gain curve at
//! positions 1..=10.
//!
//! Beer's own Controller vibration option (`pad_vibration`, F10 and the
//! launcher) scales rumble, trigger rumble and haptics audio on top of that,
//! for any pad: 100% leaves the game's levels as they are, Off stops them all.
//!
//! `LARP_PAD_STEADY_STOP` (seconds, off unless set): a motor level or a
//! trigger rumble level the game holds unchanged that long is stopped until
//! the game changes it. The game sets a level and leaves it there (an idling
//! engine, a held state); on a pad whose motors are stronger at low levels
//! than the console's (a DualSense) that reads as a vibration that never
//! ends. The game's own trigger effects (resistance) are left as they are.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{haptics, playstation};

/// Beer's Controller vibration, 0.0 to 1.0, as f32 bits (1.0 until set).
static STRENGTH: AtomicU32 = AtomicU32::new(0x3F80_0000);
/// The rumble thread still has to send the pads one stop after Controller
/// vibration is turned off, even when the game sends no further motor levels.
static STOP_PENDING: AtomicBool = AtomicBool::new(false);

/// Even generations are audible; odd generations are muted. Incrementing on
/// every edge prevents stale queued requests from replaying after a mute/unmute
/// cycle between worker ticks.
static GENERATION: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Feedback(u32);

impl Feedback {
    pub(super) const FIRST: Self = Self(0);

    pub(super) fn current() -> Self {
        Self(GENERATION.load(Ordering::Acquire))
    }

    pub(super) fn enabled(self) -> bool {
        self.0 & 1 == 0
    }

    pub(super) fn allows(self) -> bool {
        self.enabled() && self == Self::current()
    }

    fn with_strength(self, strength: u32) -> Self {
        if strength <= 10 && (strength != 0) != self.enabled() {
            Self(self.0.wrapping_add(1))
        } else {
            self
        }
    }

    pub(super) fn motors(self, low: u16, high: u16) -> Motors {
        if !self.enabled() {
            return Motors::default();
        }
        // Even generation leaves bit 32 available as the pending flag.
        Motors((u64::from(self.0 | 1) << 32) | (u64::from(low) << 16) | u64::from(high))
    }
}

/// Called from `settings::applying` when the title applies its settings block
/// (in-game "Vibration & Haptics Strength" slider, `0..=10` at `block+0x230`).
/// Hardware I/O stays on the output threads even if the title stops issuing
/// new rumble/effect requests.
pub(crate) fn set_feedback_strength(strength: u32) {
    let previous = Feedback::current();
    let next = previous.with_strength(strength);
    if previous != next {
        GENERATION.store(next.0, Ordering::Release);
        if !next.enabled() {
            playstation::clear_triggers();
            haptics::clear_pending();
        }
        tracing::info!(
            strength,
            muted = !next.enabled(),
            "controller feedback: applied in-game Vibration & Haptics Strength"
        );
    }
}

/// Controller vibration, 0.0 to 1.0.
pub(super) fn strength() -> f32 {
    f32::from_bits(STRENGTH.load(Ordering::Acquire))
}

/// A strength from the option's value: 0.0 to 1.0, the game's own (1.0) for
/// anything else.
fn strength_of(value: f32) -> f32 {
    if value.is_finite() { value.clamp(0.0, 1.0) } else { 1.0 }
}

/// Sets Controller vibration (`pad_vibration`): live, from the settings
/// file or F10. Turned off, the pads are stopped as for a mute.
pub(crate) fn set_strength(value: f32) {
    let new = strength_of(value);
    let old = f32::from_bits(STRENGTH.swap(new.to_bits(), Ordering::AcqRel));
    if old == new {
        return;
    }
    if new == 0.0 {
        STOP_PENDING.store(true, Ordering::Release);
        playstation::clear_triggers();
        haptics::clear_pending();
    }
    tracing::info!(strength = new, "controller feedback: Controller vibration applied");
}

/// Takes the one stop owed to the pads since the last mute.
pub(super) fn take_stop() -> bool {
    STOP_PENDING.swap(false, Ordering::AcqRel)
}

fn scaled(low: u16, high: u16, strength: f32) -> (u16, u16) {
    let scale = |level: u16| (f32::from(level) * strength).round() as u16;
    (scale(low), scale(high))
}

/// `frames` (the game's haptics audio) at Controller vibration: untouched at
/// 100%.
pub(super) fn scale_frames(frames: &mut [[f32; 2]]) {
    scale_frames_by(frames, strength());
}

fn scale_frames_by(frames: &mut [[f32; 2]], strength: f32) {
    if strength < 1.0 {
        for frame in frames {
            *frame = [frame[0] * strength, frame[1] * strength];
        }
    }
}

/// How long a level may stay unchanged before it is stopped
/// (`LARP_PAD_STEADY_STOP`, 0.5 to 60 seconds; unset, 0 or anything else: never).
fn steady_limit() -> Option<Duration> {
    static LIMIT: OnceLock<Option<Duration>> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        let limit = limit_of(std::env::var("LARP_PAD_STEADY_STOP").ok().as_deref());
        if let Some(limit) = limit {
            tracing::info!(seconds = limit.as_secs_f32(), "controller feedback: a rumble held unchanged that long is stopped (LARP_PAD_STEADY_STOP)");
        }
        limit
    })
}

fn limit_of(text: Option<&str>) -> Option<Duration> {
    let seconds: f32 = text?.trim().parse().ok()?;
    (0.5..=60.0).contains(&seconds).then(|| Duration::from_secs_f32(seconds))
}

/// A level the game holds: what it is, since when, and whether the steady
/// stop has stopped it.
type Held<T> = Option<(T, Instant, bool)>;

/// One step of the steady stop for a level: `new` is the level the game set
/// now (`None`: it set nothing), `zero` the level that is no rumble. What to
/// send, if anything.
fn steady_step<T: PartialEq + Copy>(held: &mut Held<T>, now: Instant, new: Option<T>, zero: T, limit: Duration) -> Option<T> {
    match (new, held.as_mut()) {
        (Some(level), Some((last, since, stopped))) if *last == level => {
            if *stopped {
                None
            } else if level != zero && now.duration_since(*since) >= limit {
                *stopped = true;
                Some(zero)
            } else {
                Some(level)
            }
        }
        (Some(level), _) => {
            *held = Some((level, now, false));
            Some(level)
        }
        (None, Some((last, since, stopped))) if !*stopped && *last != zero && now.duration_since(*since) >= limit => {
            *stopped = true;
            Some(zero)
        }
        (None, _) => None,
    }
}

/// The motor levels to send this rumble tick for pad `slot`: `set` is what the
/// game set since the last tick, `None` if nothing. Without
/// `LARP_PAD_STEADY_STOP` that is `set` as it is.
pub(super) fn steady_motors(slot: usize, set: Option<(u16, u16)>) -> Option<(u16, u16)> {
    let Some(limit) = steady_limit() else { return set };
    static HELD: Mutex<[Held<(u16, u16)>; crate::pad::PADS]> = Mutex::new([None; crate::pad::PADS]);
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    steady_step(&mut held[slot], Instant::now(), set, (0, 0), limit)
}

/// The trigger rumble levels to send (the game's levels as effects, read at
/// every report): stopped once they have stayed unchanged past the limit.
pub(super) fn steady_triggers(levels: playstation::Triggers) -> playstation::Triggers {
    let Some(limit) = steady_limit() else { return levels };
    static HELD: Mutex<Held<playstation::Triggers>> = Mutex::new(None);
    static SENT: Mutex<Option<playstation::Triggers>> = Mutex::new(None);
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let mut sent = SENT.lock().unwrap_or_else(|e| e.into_inner());
    // Read at every report: a step's `None` (stopped, nothing new) keeps what was last sent.
    if let Some(now_sent) = steady_step(&mut held, Instant::now(), Some(levels), playstation::Triggers::default(), limit) {
        *sent = Some(now_sent);
    }
    sent.unwrap_or(levels)
}

/// Latest motor request for a pad slot. Zero is an empty mailbox, distinct from
/// an explicit `(0, 0)` stop. Any stale or muted request resolves to `(0, 0)`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Motors(pub(super) u64);

impl Motors {
    pub(super) const NONE: Self = Self(0);

    /// The motor levels to send now, scaled by Controller vibration.
    pub(super) fn speeds(self) -> (u16, u16) {
        let (low, high) = self.at(Feedback::current());
        scaled(low, high, strength())
    }

    fn at(self, now: Feedback) -> (u16, u16) {
        if now.enabled() && (self.0 >> 32) as u32 == (now.0 | 1) {
            ((self.0 >> 16) as u16, self.0 as u16)
        } else {
            (0, 0)
        }
    }

    pub(super) fn needs_send(self, previous: &mut Feedback, now: Feedback) -> bool {
        let changed = *previous != now;
        *previous = now;
        changed || self.0 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonzero_strength_preserves_title_levels_and_invalid_values_do_nothing() {
        let initial = Feedback::default();
        let request = initial.motors(0x9876, 0xabcd);
        for strength in 1..=10 {
            assert_eq!(
                request.at(initial.with_strength(strength)),
                (0x9876, 0xabcd)
            );
        }
        let muted = initial.with_strength(0);
        assert_eq!(muted.with_strength(0), muted);
        assert_eq!(muted.with_strength(11), muted);
        assert_eq!(initial.with_strength(u32::MAX), initial);
    }

    #[test]
    fn queued_and_held_requests_cannot_replay_after_mute() {
        let initial = Feedback::default();
        let request = initial.motors(1, u16::MAX);
        let muted = initial.with_strength(0);
        let resumed = muted.with_strength(1);
        assert_eq!(request.at(muted), (0, 0));
        assert_eq!(request.at(resumed), (0, 0));
        assert_eq!(muted.motors(1, 1).at(resumed), (0, 0));
        assert_eq!(resumed.motors(1, 2).at(resumed), (1, 2));
    }

    #[test]
    fn worker_sends_one_stop_even_without_another_title_request() {
        let mut seen = Feedback::default();
        let muted = seen.with_strength(0);
        let empty = Motors::default();
        assert!(empty.needs_send(&mut seen, muted));
        assert_eq!(empty.at(muted), (0, 0));
        assert!(!empty.needs_send(&mut seen, muted));
        let resumed = muted.with_strength(10);
        assert!(empty.needs_send(&mut seen, resumed));
        assert!(resumed.motors(0, 0).needs_send(&mut seen, resumed));
    }

    #[test]
    fn vibration_scales_the_motors_and_off_stops_them() {
        assert_eq!(scaled(0xFFFF, 0x8000, 1.0), (0xFFFF, 0x8000));
        assert_eq!(scaled(0xFFFF, 0x8000, 0.5), (0x8000, 0x4000));
        assert_eq!(scaled(0xFFFF, 0x8000, 0.0), (0, 0));
        assert_eq!(strength_of(0.25), 0.25);
        assert_eq!(strength_of(3.0), 1.0);
        assert_eq!(strength_of(-1.0), 0.0);
        assert_eq!(strength_of(f32::NAN), 1.0);
    }

    #[test]
    fn a_steady_level_stops_after_the_limit_and_a_change_brings_it_back() {
        let limit = Duration::from_secs(3);
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut held: Held<(u16, u16)> = None;
        assert_eq!(steady_step(&mut held, at(0), Some((100, 200)), (0, 0), limit), Some((100, 200)));
        assert_eq!(steady_step(&mut held, at(2), Some((100, 200)), (0, 0), limit), Some((100, 200)), "within the limit");
        assert_eq!(steady_step(&mut held, at(2), None, (0, 0), limit), None, "nothing set, within the limit");
        assert_eq!(steady_step(&mut held, at(3), None, (0, 0), limit), Some((0, 0)), "held past the limit: stopped");
        assert_eq!(steady_step(&mut held, at(4), None, (0, 0), limit), None, "stopped once");
        assert_eq!(steady_step(&mut held, at(5), Some((100, 200)), (0, 0), limit), None, "the same level stays stopped");
        assert_eq!(steady_step(&mut held, at(6), Some((150, 200)), (0, 0), limit), Some((150, 200)), "a change is sent");
        assert_eq!(steady_step(&mut held, at(9), Some((150, 200)), (0, 0), limit), Some((0, 0)), "and stops again in time");
        // Control: zero is never "stopped" into anything.
        let mut quiet: Held<(u16, u16)> = None;
        assert_eq!(steady_step(&mut quiet, at(0), Some((0, 0)), (0, 0), limit), Some((0, 0)));
        assert_eq!(steady_step(&mut quiet, at(10), None, (0, 0), limit), None);
    }

    #[test]
    fn the_limit_is_read_in_seconds_and_off_otherwise() {
        assert_eq!(limit_of(Some("3")), Some(Duration::from_secs(3)));
        assert_eq!(limit_of(Some(" 1.5 ")), Some(Duration::from_millis(1500)));
        for off in [None, Some(""), Some("0"), Some("off"), Some("0.1"), Some("600")] {
            assert_eq!(limit_of(off), None, "{off:?}");
        }
    }

    #[test]
    fn haptics_audio_is_scaled_below_full_and_left_alone_at_full() {
        let mut frames = [[0.5, -0.5], [1.0, 0.25]];
        scale_frames_by(&mut frames, 1.0);
        assert_eq!(frames, [[0.5, -0.5], [1.0, 0.25]]);
        scale_frames_by(&mut frames, 0.5);
        assert_eq!(frames, [[0.25, -0.25], [0.5, 0.125]]);
        scale_frames_by(&mut frames, 0.0);
        assert_eq!(frames, [[0.0, 0.0], [0.0, 0.0]]);
    }
}
