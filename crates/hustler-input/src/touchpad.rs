//! Capacitive touchpad decoding and gesture handling for PlayStation pads
//! (DualSense / DualSense Edge over USB `0x01` and Bluetooth `0x31`, and
//! DualShock 4 over USB `0x01` and Bluetooth `0x11`).
//!
//! Report layouts follow Linux's `drivers/hid/hid-playstation.c`:
//! - DualSense USB `0x01`: 2 touch points at bytes `33..41` (`1920 x 1080`).
//! - DualSense Bluetooth `0x31`: 2 touch points at bytes `34..42` (`1920 x 1080`).
//! - DualShock 4 USB `0x01`: count at byte `33` (up to 3), 9-byte packets from `34` (`1920 x 943`).
//! - DualShock 4 Bluetooth `0x11`: count at byte `35` (up to 4), 9-byte packets from `36` (`1920 x 943`).
//!
//! Configured by `LARP_DS_TOUCHPAD`:
//! - `0` / `off` / `map`: disable capacitive touchpad features (physical click stays `VIEW`).
//! - `on` / `1` / `auto` (default): gameplay 4-direction D-pad swipes. On the world map they do nothing.
//! - `split`: everything in `on`, plus clicking the right half of the touchpad sends `MENU` while
//!   clicking the left half (or clicking without touch) sends `VIEW`.
//!
//! The map pan/pinch gesture (Beer's `ds_touchpad_map`, `LARP_DS_TOUCHPAD_MAP`, default on)
//! is separate from `LARP_DS_TOUCHPAD`: one finger pans the map, two pinch it.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use crate::pad::{DOWN, LEFT, RIGHT, UP};
use crate::playstation::Sony;

/// A capacitive contact on the pad, as Beer's map pan/pinch reads them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Finger {
    pub(super) id: u8,
    pub(super) at: [f32; 2],
}

pub(super) type Fingers = [Option<Finger>; 2];

/// Touchpad surface dimensions in raw HID counts (`hid-playstation.c`).
pub(super) const DS_WIDTH: u16 = 1920;
pub(super) const DS_HEIGHT: u16 = 1080;
pub(super) const DS4_WIDTH: u16 = 1920;
pub(super) const DS4_HEIGHT: u16 = 943;

/// Virtual D-pad pulse length emitted for a gameplay swipe: long enough to
/// register at 30 fps (33 ms) across 8 ms polls, short enough to stay a tap.
pub(super) const PULSE_DURATION: Duration = Duration::from_millis(80);

/// Gameplay swipe thresholds tuned to reject accidental thumb brushes near sticks.
const SWIPE_MIN_X: f32 = 0.28;
const SWIPE_MIN_Y: f32 = 0.32;
const SWIPE_AXIS_RATIO: f32 = 1.6;
const SWIPE_MAX_DURATION: Duration = Duration::from_millis(450);
const SWIPE_COOLDOWN: Duration = Duration::from_millis(150);

/// Capacitive touchpad behavior (`LARP_DS_TOUCHPAD`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TouchpadMode {
    Off,
    Full,
    Split,
}

impl TouchpadMode {
    pub(super) fn split_click(self) -> bool {
        matches!(self, Self::Split)
    }
}

pub(super) fn parse_mode(raw: Option<&str>) -> TouchpadMode {
    let Some(val) = raw.map(str::trim) else {
        return TouchpadMode::Full;
    };
    if val == "0"
        || val.eq_ignore_ascii_case("off")
        || val.eq_ignore_ascii_case("false")
        || val.eq_ignore_ascii_case("no")
        || val.eq_ignore_ascii_case("map")
    {
        return TouchpadMode::Off;
    }
    if val.eq_ignore_ascii_case("split") {
        return TouchpadMode::Split;
    }
    TouchpadMode::Full
}

/// The menu's override (`ds_touchpad`): 0 none, 1 off, 2 on (full), 3 split.
static OVERRIDE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Sets the touchpad gestures from the menu (`ds_touchpad`), at once. `None`
/// returns to `LARP_DS_TOUCHPAD` and the default (`on`).
pub(super) fn set_mode(mode: Option<TouchpadMode>) {
    OVERRIDE.store(
        match mode {
            None => 0,
            Some(TouchpadMode::Off) => 1,
            Some(TouchpadMode::Full) => 2,
            Some(TouchpadMode::Split) => 3,
        },
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub(super) fn mode() -> TouchpadMode {
    match OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => return TouchpadMode::Off,
        2 => return TouchpadMode::Full,
        3 => return TouchpadMode::Split,
        _ => {}
    }
    static MODE: LazyLock<TouchpadMode> =
        LazyLock::new(|| parse_mode(std::env::var("LARP_DS_TOUCHPAD").ok().as_deref()));
    *MODE
}

/// The menu's override (`ds_touchpad_map`): 0 none, 1 off, 2 on.
static MAP_OVERRIDE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Sets the map pan/pinch gesture (`ds_touchpad_map`) from the menu, at once.
/// `None` returns to `LARP_DS_TOUCHPAD_MAP` and the default (`on`).
pub(super) fn set_map_enabled(on: Option<bool>) {
    MAP_OVERRIDE.store(
        match on {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        std::sync::atomic::Ordering::Relaxed,
    );
}

fn parse_map_enabled(raw: Option<&str>) -> bool {
    !matches!(
        raw.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no" | "disabled")
    )
}

pub(super) fn map_enabled() -> bool {
    match MAP_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    static MAP: LazyLock<bool> =
        LazyLock::new(|| parse_map_enabled(std::env::var("LARP_DS_TOUCHPAD_MAP").ok().as_deref()));
    *MAP
}

/// A one- or two-finger motion between two capacitive reports, as Beer's map
/// pan/pinch reads the DualSense touchpad.
#[derive(Debug, PartialEq)]
enum Motion {
    Pan { from: [f32; 2], to: [f32; 2] },
    Pinch(f32),
}

fn motion(old: Fingers, new: Fingers) -> Option<Motion> {
    // Contact IDs prevent a jump when a fresh finger replaces one in the same slot.
    let mut old = old.into_iter().flatten();
    let mut new = new.into_iter().flatten();
    let (o, n) = (old.next()?, new.next()?);
    match (old.next(), new.next()) {
        (None, None) if o.id == n.id && o.at != n.at => Some(Motion::Pan {
            from: o.at,
            to: n.at,
        }),
        (Some(o2), Some(n2))
            if (o.id == n.id && o2.id == n2.id) || (o.id == n2.id && o2.id == n.id) =>
        {
            let distance = |p: Finger, q: Finger| {
                (p.at[0] - q.at[0]).hypot((p.at[1] - q.at[1]) * (1080.0 / 1920.0))
            };
            let before = distance(o, o2);
            let after = distance(n, n2);
            if before > 0.015 && after > 0.015 && before != after {
                Some(Motion::Pinch((after / before).ln().clamp(-0.35, 0.35)))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn fingers_of(frame: &TouchFrame) -> Fingers {
    let w = f32::from(frame.width.saturating_sub(1).max(1));
    let h = f32::from(frame.height.saturating_sub(1).max(1));
    let norm = |pt: TouchPoint| Finger {
        id: pt.id,
        at: [
            (f32::from(pt.x) / w).min(1.0),
            (f32::from(pt.y) / h).min(1.0),
        ],
    };
    let (first, second) = frame.active_pair();
    [first.map(norm), second.map(norm)]
}

/// One active capacitive finger contact decoded from a 4-byte Sony touch point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TouchPoint {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

/// One touchpad sample containing up to two simultaneous finger contacts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct TouchFrame {
    pub width: u16,
    pub height: u16,
    pub points: [Option<TouchPoint>; 2],
}

impl TouchFrame {
    fn first_active(&self) -> Option<TouchPoint> {
        self.points[0].or(self.points[1])
    }

    fn active_pair(&self) -> (Option<TouchPoint>, Option<TouchPoint>) {
        match self.points {
            [Some(a), Some(b)] => (Some(a), Some(b)),
            [Some(a), None] | [None, Some(a)] => (Some(a), None),
            [None, None] => (None, None),
        }
    }
}

/// Stack-allocated batch of touch frames from a single HID input report
/// (1 frame on DualSense, up to 3 on DualShock 4 USB, up to 4 on DualShock 4 BT).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct TouchPackets {
    frames: [TouchFrame; 4],
    len: usize,
}

impl TouchPackets {
    pub(super) fn as_slice(&self) -> &[TouchFrame] {
        &self.frames[..self.len]
    }

    fn push(&mut self, frame: TouchFrame) {
        if self.len < self.frames.len() {
            self.frames[self.len] = frame;
            self.len += 1;
        }
    }
}

fn decode_point(raw: &[u8], width: u16, height: u16) -> Option<TouchPoint> {
    if raw.len() < 4 || raw[0] & 0x80 != 0 {
        return None;
    }
    let id = raw[0] & 0x7F;
    let x = (u16::from(raw[1]) | (u16::from(raw[2] & 0x0F) << 8)).min(width.saturating_sub(1));
    let y = (u16::from(raw[2] >> 4) | (u16::from(raw[3]) << 4)).min(height.saturating_sub(1));
    Some(TouchPoint { id, x, y })
}

fn decode_pair(raw: &[u8], width: u16, height: u16) -> TouchFrame {
    TouchFrame {
        width,
        height,
        points: [
            decode_point(&raw[0..4], width, height),
            decode_point(&raw[4..8], width, height),
        ],
    }
}

/// Decodes capacitive touchpad frames from a Sony HID input report.
/// Returns an empty batch for short Bluetooth reports or truncated buffers.
pub(super) fn parse_report(pad: Sony, report: &[u8], bluetooth: bool) -> TouchPackets {
    let mut out = TouchPackets::default();
    let Some(&report_id) = report.first() else {
        return out;
    };
    match (pad, report_id, bluetooth) {
        (Sony::DualSense, 0x01, false) if report.len() >= 41 => {
            out.push(decode_pair(&report[33..41], DS_WIDTH, DS_HEIGHT));
        }
        (Sony::DualSense, 0x31, true) if report.len() >= 42 => {
            out.push(decode_pair(&report[34..42], DS_WIDTH, DS_HEIGHT));
        }
        (Sony::DualShock4, 0x01, _) if report.len() >= 43 => {
            let count = usize::from(report[33]).min(3);
            if count == 0 {
                // Full DS4 report with zero touch packets: emit an explicit empty
                // frame so `last_frame` and active gesture state reset cleanly.
                out.push(TouchFrame {
                    width: DS4_WIDTH,
                    height: DS4_HEIGHT,
                    points: [None, None],
                });
            } else {
                for i in 0..count {
                    let off = 34 + i * 9;
                    if off + 9 <= report.len() {
                        // Byte `off` is the DS4 touch packet timestamp; points follow at +1..+9.
                        out.push(decode_pair(&report[off + 1..off + 9], DS4_WIDTH, DS4_HEIGHT));
                    }
                }
            }
        }
        (Sony::DualShock4, 0x11, _) if report.len() >= 45 => {
            let count = usize::from(report[35]).min(4);
            if count == 0 {
                out.push(TouchFrame {
                    width: DS4_WIDTH,
                    height: DS4_HEIGHT,
                    points: [None, None],
                });
            } else {
                for i in 0..count {
                    let off = 36 + i * 9;
                    if off + 9 <= report.len() {
                        out.push(decode_pair(&report[off + 1..off + 9], DS4_WIDTH, DS4_HEIGHT));
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// Actions produced by one HID report's touchpad update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct TouchOutput {
    /// Virtual D-pad button bit triggered by a gameplay swipe, if any.
    pub pulse_buttons: u32,
    /// True when the current context invalidated any active swipe pulse.
    pub clear_pulse: bool,
    /// True when `TouchpadMode::Split` maps the current physical touchpad click to `MENU`.
    pub click_as_menu: bool,
}

#[derive(Clone, Copy, Debug)]
struct SwipeState {
    id: u8,
    start_x: u16,
    start_y: u16,
    started_at: Instant,
    consumed: bool,
}

/// Per-controller capacitive touchpad gesture state machine.
#[derive(Debug, Default)]
pub(super) struct TouchpadTracker {
    last_map_open: bool,
    last_clicked: bool,
    locked_click_right: bool,
    suppress_until_lift: bool,
    was_multitouch: bool,
    last_frame: Option<TouchFrame>,
    swipe: Option<SwipeState>,
    cooldown_until: Option<Instant>,
    map_fingers: Fingers,
}

impl TouchpadTracker {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn reset(&mut self) {
        crate::menumouse::clear_touchpad();
        *self = Self::default();
    }

    pub(super) fn update(
        &mut self,
        mode: TouchpadMode,
        packets: &TouchPackets,
        touchpad_clicked: bool,
        map_open: bool,
        settings_open: bool,
        now: Instant,
    ) -> TouchOutput {
        let mut out = TouchOutput::default();
        let map_gestures = map_open && map_enabled() && !settings_open;
        if mode == TouchpadMode::Off && !map_gestures {
            self.swipe = None;
            self.map_fingers = [None; 2];
            self.last_map_open = map_open;
            self.last_clicked = touchpad_clicked;
            crate::menumouse::clear_touchpad();
            return out;
        }
        if settings_open {
            self.swipe = None;
            self.locked_click_right = false;
            self.last_clicked = touchpad_clicked;
            self.last_map_open = map_open;
            self.suppress_until_lift = true;
            self.map_fingers = [None; 2];
            crate::menumouse::clear_touchpad();
            out.clear_pulse = true;
            return out;
        }

        if map_open != self.last_map_open {
            self.last_map_open = map_open;
            self.swipe = None;
            self.map_fingers = [None; 2];
            crate::menumouse::clear_touchpad();
            // Opening the map with a finger already down (or leaving the map
            // with one down) waits for a fresh touch; opening it while no
            // finger touches it starts listening at once.
            let touching = packets
                .as_slice()
                .last()
                .is_some_and(|f| f.first_active().is_some());
            self.suppress_until_lift = !map_open || touching;
            out.clear_pulse = true;
        }

        if let Some(last) = packets.as_slice().last() {
            self.last_frame = Some(*last);
        }

        // Latch left/right half on physical click press so lifting a finger
        // slightly before releasing the switch never flips VIEW <-> MENU.
        if mode.split_click() {
            if touchpad_clicked && !self.last_clicked {
                self.locked_click_right = self
                    .last_frame
                    .and_then(|f| f.first_active().map(|pt| pt.x >= f.width / 2))
                    .unwrap_or(false);
            } else if !touchpad_clicked {
                self.locked_click_right = false;
            }
            out.click_as_menu = touchpad_clicked && self.locked_click_right;
        } else {
            self.locked_click_right = false;
        }
        self.last_clicked = touchpad_clicked;

        if touchpad_clicked {
            self.swipe = None;
            self.suppress_until_lift = true;
            self.map_fingers = [None; 2];
            crate::menumouse::clear_touchpad();
            return out;
        }

        for &frame in packets.as_slice() {
            let (first, second) = frame.active_pair();
            let Some(p0) = first else {
                // All fingers lifted: re-arm gestures for the next touch.
                self.swipe = None;
                self.suppress_until_lift = false;
                self.was_multitouch = false;
                self.map_fingers = [None; 2];
                continue;
            };

            if self.suppress_until_lift {
                self.map_fingers = [None; 2];
                continue;
            }

            if map_open {
                if map_enabled() {
                    let fingers = fingers_of(&frame);
                    match motion(self.map_fingers, fingers) {
                        Some(Motion::Pan { from, to }) => crate::menumouse::touchpad_pan(from, to),
                        Some(Motion::Pinch(log_ratio)) => crate::menumouse::touchpad_pinch(log_ratio),
                        None => {}
                    }
                    self.map_fingers = fingers;
                } else {
                    self.map_fingers = [None; 2];
                    crate::menumouse::clear_touchpad();
                }
                continue;
            }

            if second.is_some() {
                self.was_multitouch = true;
                self.swipe = None;
            } else if !self.was_multitouch {
                self.handle_gameplay_swipe(frame, p0, now, &mut out);
            }
        }

        out
    }

    fn handle_gameplay_swipe(
        &mut self,
        frame: TouchFrame,
        pt: TouchPoint,
        now: Instant,
        out: &mut TouchOutput,
    ) {
        let w = f32::from(frame.width.saturating_sub(1).max(1));
        let h = f32::from(frame.height.saturating_sub(1).max(1));
        match self.swipe.as_mut() {
            Some(swipe) if swipe.id == pt.id => {
                if swipe.consumed {
                    return;
                }
                if now.saturating_duration_since(swipe.started_at) > SWIPE_MAX_DURATION {
                    swipe.consumed = true;
                    return;
                }
                if self.cooldown_until.is_some_and(|until| now < until) {
                    return;
                }
                let dx = (f32::from(pt.x) - f32::from(swipe.start_x)) / w;
                let dy = (f32::from(pt.y) - f32::from(swipe.start_y)) / h;
                let adx = dx.abs();
                let ady = dy.abs();
                let button = if adx >= SWIPE_MIN_X && adx >= ady * SWIPE_AXIS_RATIO {
                    if dx > 0.0 { RIGHT } else { LEFT }
                } else if ady >= SWIPE_MIN_Y && ady >= adx * SWIPE_AXIS_RATIO {
                    if dy < 0.0 { UP } else { DOWN }
                } else {
                    0
                };
                if button != 0 {
                    out.pulse_buttons |= button;
                    swipe.consumed = true;
                    self.cooldown_until = Some(now + SWIPE_COOLDOWN);
                }
            }
            _ => {
                self.swipe = Some(SwipeState {
                    id: pt.id,
                    start_x: pt.x,
                    start_y: pt.y,
                    started_at: now,
                    consumed: false,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_point(active: bool, id: u8, x: u16, y: u16) -> [u8; 4] {
        [
            (if active { 0 } else { 0x80 }) | (id & 0x7F),
            (x & 0xFF) as u8,
            (((x >> 8) & 0x0F) as u8) | (((y & 0x0F) as u8) << 4),
            ((y >> 4) & 0xFF) as u8,
        ]
    }

    fn ds_usb_report(p0: Option<(u8, u16, u16)>, p1: Option<(u8, u16, u16)>) -> [u8; 64] {
        let mut r = [0u8; 64];
        r[0] = 0x01;
        r[33..37].copy_from_slice(&match p0 {
            Some((id, x, y)) => encode_point(true, id, x, y),
            None => encode_point(false, 0, 0, 0),
        });
        r[37..41].copy_from_slice(&match p1 {
            Some((id, x, y)) => encode_point(true, id, x, y),
            None => encode_point(false, 0, 0, 0),
        });
        r
    }

    fn ds_bt_report(p0: Option<(u8, u16, u16)>, p1: Option<(u8, u16, u16)>) -> [u8; 78] {
        let mut r = [0u8; 78];
        r[0] = 0x31;
        r[34..38].copy_from_slice(&match p0 {
            Some((id, x, y)) => encode_point(true, id, x, y),
            None => encode_point(false, 0, 0, 0),
        });
        r[38..42].copy_from_slice(&match p1 {
            Some((id, x, y)) => encode_point(true, id, x, y),
            None => encode_point(false, 0, 0, 0),
        });
        r
    }

    #[test]
    fn parse_mode_handles_all_values_and_defaults_to_full() {
        assert_eq!(parse_mode(None), TouchpadMode::Full);
        assert_eq!(parse_mode(Some("")), TouchpadMode::Full);
        assert_eq!(parse_mode(Some("auto")), TouchpadMode::Full);
        assert_eq!(parse_mode(Some("1")), TouchpadMode::Full);
        assert_eq!(parse_mode(Some(" 0 ")), TouchpadMode::Off);
        assert_eq!(parse_mode(Some("OFF")), TouchpadMode::Off);
        assert_eq!(parse_mode(Some("map")), TouchpadMode::Off);
        assert_eq!(parse_mode(Some("Split")), TouchpadMode::Split);
    }

    #[test]
    fn parses_dualsense_usb_and_bluetooth_full_reports() {
        let usb = ds_usb_report(Some((7, 1234, 567)), Some((8, 1919, 1079)));
        let packets = parse_report(Sony::DualSense, &usb, false);
        assert_eq!(packets.as_slice().len(), 1);
        let f = packets.as_slice()[0];
        assert_eq!((f.width, f.height), (DS_WIDTH, DS_HEIGHT));
        assert_eq!(f.points[0], Some(TouchPoint { id: 7, x: 1234, y: 567 }));
        assert_eq!(f.points[1], Some(TouchPoint { id: 8, x: 1919, y: 1079 }));

        let bt = ds_bt_report(Some((3, 500, 200)), None);
        let packets_bt = parse_report(Sony::DualSense, &bt, true);
        assert_eq!(packets_bt.as_slice().len(), 1);
        assert_eq!(
            packets_bt.as_slice()[0].points,
            [Some(TouchPoint { id: 3, x: 500, y: 200 }), None]
        );

        // DualSense Bluetooth short 0x01 report carries no touch data.
        assert!(parse_report(Sony::DualSense, &[0x01; 10], true).as_slice().is_empty());
    }

    #[test]
    fn parses_dualshock4_usb_and_bt_multi_packet_reports() {
        let mut usb = [0u8; 64];
        usb[0] = 0x01;
        usb[33] = 2; // 2 touch frames
        usb[35..39].copy_from_slice(&encode_point(true, 1, 100, 200));
        usb[39..43].copy_from_slice(&encode_point(false, 0, 0, 0));
        usb[44..48].copy_from_slice(&encode_point(true, 1, 400, 300));
        usb[48..52].copy_from_slice(&encode_point(true, 2, 1600, 942));

        let packets = parse_report(Sony::DualShock4, &usb, false);
        assert_eq!(packets.as_slice().len(), 2);
        assert_eq!(packets.as_slice()[0].points[0], Some(TouchPoint { id: 1, x: 100, y: 200 }));
        assert_eq!(packets.as_slice()[1].points[0], Some(TouchPoint { id: 1, x: 400, y: 300 }));
        assert_eq!(packets.as_slice()[1].points[1], Some(TouchPoint { id: 2, x: 1600, y: 942 }));

        let mut bt = [0u8; 78];
        bt[0] = 0x11;
        bt[35] = 1;
        bt[37..41].copy_from_slice(&encode_point(true, 5, 1919, 942));
        bt[41..45].copy_from_slice(&encode_point(false, 0, 0, 0));
        let packets_bt = parse_report(Sony::DualShock4, &bt, true);
        assert_eq!(packets_bt.as_slice().len(), 1);
        assert_eq!(packets_bt.as_slice()[0].points[0], Some(TouchPoint { id: 5, x: 1919, y: 942 }));

        // Full DS4 reports with count == 0 emit an explicit empty frame so cached
        // touch state resets; short 10-byte BT 0x01 reports still emit nothing.
        usb[33] = 0;
        assert_eq!(
            parse_report(Sony::DualShock4, &usb, false).as_slice(),
            &[TouchFrame {
                width: DS4_WIDTH,
                height: DS4_HEIGHT,
                points: [None, None],
            }]
        );
        bt[35] = 0;
        assert_eq!(
            parse_report(Sony::DualShock4, &bt, true).as_slice(),
            &[TouchFrame {
                width: DS4_WIDTH,
                height: DS4_HEIGHT,
                points: [None, None],
            }]
        );
        assert!(parse_report(Sony::DualShock4, &[0x01; 10], true).as_slice().is_empty());
    }

    #[test]
    fn ds4_zero_count_clears_stale_right_half_touch_before_split_click() {
        let t0 = Instant::now();

        let ds4_usb = |touch: Option<(u8, u16, u16)>| {
            let mut r = [0u8; 64];
            r[0] = 0x01;
            if let Some((id, x, y)) = touch {
                r[33] = 1;
                r[35..39].copy_from_slice(&encode_point(true, id, x, y));
                r[39..43].copy_from_slice(&encode_point(false, 0, 0, 0));
            }
            r
        };
        let ds4_bt = |touch: Option<(u8, u16, u16)>| {
            let mut r = [0u8; 78];
            r[0] = 0x11;
            if let Some((id, x, y)) = touch {
                r[35] = 1;
                r[37..41].copy_from_slice(&encode_point(true, id, x, y));
                r[41..45].copy_from_slice(&encode_point(false, 0, 0, 0));
            }
            r
        };

        for bluetooth in [false, true] {
            let mut tracker = TouchpadTracker::new();
            let parse = |touch: Option<(u8, u16, u16)>| {
                if bluetooth {
                    parse_report(Sony::DualShock4, &ds4_bt(touch), true)
                } else {
                    parse_report(Sony::DualShock4, &ds4_usb(touch), false)
                }
            };

            // Touch right half without clicking, then lift via a zero-count report.
            let right_touch = parse(Some((1, 1500, 450)));
            assert!(
                !tracker
                    .update(TouchpadMode::Split, &right_touch, false, false, false, t0)
                    .click_as_menu
            );
            let zero_count = parse(None);
            assert!(
                !tracker
                    .update(
                        TouchpadMode::Split,
                        &zero_count,
                        false,
                        false,
                        false,
                        t0 + Duration::from_millis(20),
                    )
                    .click_as_menu
            );

            // Subsequent physical click with no finger down must map to VIEW, not stale MENU.
            assert!(
                !tracker
                    .update(
                        TouchpadMode::Split,
                        &zero_count,
                        true,
                        false,
                        false,
                        t0 + Duration::from_millis(40),
                    )
                    .click_as_menu,
                "bluetooth={bluetooth}: no-touch click after DS4 zero-count lift must stay VIEW"
            );

            // Releasing and clicking with an active right-half finger still maps to MENU.
            tracker.update(
                TouchpadMode::Split,
                &zero_count,
                false,
                false,
                false,
                t0 + Duration::from_millis(60),
            );
            let right_touch2 = parse(Some((2, 1500, 450)));
            assert!(
                tracker
                    .update(
                        TouchpadMode::Split,
                        &right_touch2,
                        true,
                        false,
                        false,
                        t0 + Duration::from_millis(80),
                    )
                    .click_as_menu,
                "bluetooth={bluetooth}: active right-half click should map to MENU"
            );
        }
    }

    #[test]
    fn gameplay_swipes_emit_dpad_pulses_and_reject_brushes_or_slow_drags() {
        let mut tracker = TouchpadTracker::new();
        let t0 = Instant::now();

        let step = |tracker: &mut TouchpadTracker, p0, now| {
            let packets = parse_report(Sony::DualSense, &ds_usb_report(p0, None), false);
            tracker.update(TouchpadMode::Full, &packets, false, false, false, now)
        };

        // Small accidental brush (10% width) does not trigger.
        assert_eq!(step(&mut tracker, Some((1, 200, 500)), t0).pulse_buttons, 0);
        assert_eq!(
            step(&mut tracker, Some((1, 390, 510)), t0 + Duration::from_millis(50)).pulse_buttons,
            0
        );
        // Lift.
        assert_eq!(step(&mut tracker, None, t0 + Duration::from_millis(60)).pulse_buttons, 0);

        // Crisp swipe right triggers RIGHT once, then stays consumed until finger lifts.
        let t1 = t0 + Duration::from_millis(100);
        assert_eq!(step(&mut tracker, Some((2, 300, 500)), t1).pulse_buttons, 0);
        assert_eq!(
            step(&mut tracker, Some((2, 950, 520)), t1 + Duration::from_millis(60)).pulse_buttons,
            RIGHT
        );
        assert_eq!(
            step(&mut tracker, Some((2, 1600, 520)), t1 + Duration::from_millis(100)).pulse_buttons,
            0
        );
        assert_eq!(step(&mut tracker, None, t1 + Duration::from_millis(120)).pulse_buttons, 0);

        // Crisp swipe up after cooldown (Y decreases toward top edge -> UP).
        let t2 = t1 + Duration::from_millis(400);
        assert_eq!(step(&mut tracker, Some((3, 960, 800)), t2).pulse_buttons, 0);
        assert_eq!(
            step(&mut tracker, Some((3, 970, 350)), t2 + Duration::from_millis(70)).pulse_buttons,
            UP
        );
        assert_eq!(step(&mut tracker, None, t2 + Duration::from_millis(90)).pulse_buttons, 0);

        // Slow drag exceeding SWIPE_MAX_DURATION is rejected.
        let t3 = t2 + Duration::from_millis(400);
        assert_eq!(step(&mut tracker, Some((4, 1500, 500)), t3).pulse_buttons, 0);
        assert_eq!(
            step(&mut tracker, Some((4, 400, 500)), t3 + Duration::from_millis(600)).pulse_buttons,
            0
        );
    }

    #[test]
    fn the_map_takes_no_swipes_and_neither_does_a_finger_left_from_it() {
        let mut tracker = TouchpadTracker::new();
        let t0 = Instant::now();
        let at = |x| parse_report(Sony::DualSense, &ds_usb_report(Some((1, x, 500)), None), false);

        tracker.update(TouchpadMode::Full, &parse_report(Sony::DualSense, &ds_usb_report(None, None), false), false, true, false, t0);
        for x in [300, 950, 1600] {
            assert_eq!(tracker.update(TouchpadMode::Full, &at(x), false, true, false, t0).pulse_buttons, 0);
        }
        let closed = tracker.update(TouchpadMode::Full, &at(300), false, false, false, t0);
        assert!(closed.clear_pulse);
        assert_eq!(tracker.update(TouchpadMode::Full, &at(1600), false, false, false, t0).pulse_buttons, 0);
    }

    #[test]
    fn split_click_latches_right_half_as_menu_and_left_half_as_view() {
        let mut tracker = TouchpadTracker::new();
        let t0 = Instant::now();

        // Click on right half -> click_as_menu stays true even if finger slides left while held.
        let right = parse_report(Sony::DualSense, &ds_usb_report(Some((1, 1400, 500)), None), false);
        assert!(tracker.update(TouchpadMode::Split, &right, true, false, false, t0).click_as_menu);

        let slid_left = parse_report(Sony::DualSense, &ds_usb_report(Some((1, 200, 500)), None), false);
        assert!(tracker.update(TouchpadMode::Split, &slid_left, true, false, false, t0).click_as_menu);

        // Release click -> clears.
        assert!(!tracker.update(TouchpadMode::Split, &slid_left, false, false, false, t0).click_as_menu);

        // Click on left half -> stays VIEW (click_as_menu == false).
        assert!(!tracker.update(TouchpadMode::Split, &slid_left, true, false, false, t0).click_as_menu);

        // Full mode never redirects click to MENU even on the right half.
        assert!(!tracker.update(TouchpadMode::Full, &right, true, false, false, t0).click_as_menu);
    }

    #[test]
    fn multitouch_lift_and_settings_menu_suppress_spurious_swipes() {
        let mut tracker = TouchpadTracker::new();
        let t0 = Instant::now();

        // Two fingers down in gameplay -> lifting one finger and moving the
        // remaining finger must not fire a single-finger swipe until full lift.
        let two = parse_report(
            Sony::DualSense,
            &ds_usb_report(Some((1, 400, 500)), Some((2, 1200, 500))),
            false,
        );
        assert_eq!(tracker.update(TouchpadMode::Full, &two, false, false, false, t0).pulse_buttons, 0);

        let one_moved = parse_report(Sony::DualSense, &ds_usb_report(Some((1, 1500, 500)), None), false);
        assert_eq!(
            tracker
                .update(TouchpadMode::Full, &one_moved, false, false, false, t0 + Duration::from_millis(40))
                .pulse_buttons,
            0
        );

        // Opening the settings clears active pulses and suppresses swipes & split-click.
        let out_menu = tracker.update(TouchpadMode::Split, &one_moved, true, false, true, t0 + Duration::from_millis(60));
        assert!(out_menu.clear_pulse);
        assert!(!out_menu.click_as_menu);
        assert_eq!(out_menu.pulse_buttons, 0);
    }

    fn finger(id: u8, x: f32, y: f32) -> Option<Finger> {
        Some(Finger { id, at: [x, y] })
    }

    #[test]
    fn map_pan_uses_only_a_continuing_single_contact() {
        assert_eq!(
            motion([finger(1, 0.2, 0.3), None], [None, finger(1, 0.4, 0.35)]),
            Some(Motion::Pan {
                from: [0.2, 0.3],
                to: [0.4, 0.35]
            })
        );
        assert_eq!(
            motion([finger(1, 0.2, 0.3), None], [finger(2, 0.4, 0.35), None]),
            None
        );
        assert_eq!(
            motion([finger(1, 0.2, 0.3), None], [finger(1, 0.4, 0.35), finger(2, 0.6, 0.3)]),
            None
        );
        assert_eq!(
            motion([finger(1, 0.2, 0.3), finger(2, 0.5, 0.3)], [finger(1, 0.4, 0.35), None]),
            None
        );
    }

    #[test]
    fn map_pinch_uses_distance_regardless_of_slot_order_and_direction() {
        let close = [finger(1, 0.35, 0.5), finger(2, 0.65, 0.5)];
        let wide = [finger(2, 0.7, 0.5), finger(1, 0.3, 0.5)];
        let Some(Motion::Pinch(out)) = motion(close, wide) else {
            panic!("missing pinch")
        };
        let Some(Motion::Pinch(back)) = motion(wide, close) else {
            panic!("missing reverse pinch")
        };
        assert!((out - (4.0_f32 / 3.0).ln()).abs() < 0.0001);
        assert!((out + back).abs() < 0.0001);
    }

    #[test]
    fn map_touchpad_pans_and_pinches_even_with_gestures_off() {
        use crate::menumouse;
        let mut tracker = TouchpadTracker::new();
        let t0 = Instant::now();
        menumouse::clear_touchpad();
        let report = |p0, p1| parse_report(Sony::DualSense, &ds_usb_report(p0, p1), false);

        // Map opens with no finger touching; gestures are Off but map gestures default on.
        tracker.update(TouchpadMode::Off, &report(None, None), false, true, false, t0);
        assert_eq!(menumouse::take_drag(), None);
        // First touch only establishes the contact; the next report pans.
        tracker.update(TouchpadMode::Off, &report(Some((1, 400, 540)), None), false, true, false, t0);
        assert_eq!(menumouse::take_drag(), None);
        tracker.update(TouchpadMode::Off, &report(Some((1, 800, 540)), None), false, true, false, t0);
        let drag = menumouse::take_drag().expect("one-finger pan");
        assert!((drag.prev_norm[0] - 400.0 / 1919.0).abs() < 0.0001);
        assert!((drag.cur_norm[0] - 800.0 / 1919.0).abs() < 0.0001);
        assert_eq!(drag.dy_px, 0);
        assert!(drag.dx_px > 250);
        assert_eq!(menumouse::take_pinch(), 0.0);

        // A second finger turns it into a pinch: moving apart zooms in.
        tracker.update(
            TouchpadMode::Off,
            &report(Some((1, 672, 540)), Some((2, 1247, 540))),
            false,
            true,
            false,
            t0,
        );
        assert_eq!(menumouse::take_pinch(), 0.0);
        tracker.update(
            TouchpadMode::Off,
            &report(Some((1, 576, 540)), Some((2, 1343, 540))),
            false,
            true,
            false,
            t0,
        );
        let pinch = menumouse::take_pinch();
        let expected = ((1343.0_f32 - 576.0) / (1247.0 - 672.0)).ln();
        assert!((pinch - expected).abs() < 0.001, "pinch {pinch} vs {expected}");
        assert!(pinch > 0.0);
        // Lifting all fingers resets contacts and clears the map's press.
        tracker.update(TouchpadMode::Off, &report(None, None), false, true, false, t0);
        menumouse::clear_touchpad();
    }

    #[test]
    fn map_enabled_parses_off_values() {
        assert!(parse_map_enabled(None));
        assert!(parse_map_enabled(Some("on")));
        assert!(parse_map_enabled(Some("1")));
        assert!(!parse_map_enabled(Some("off")));
        assert!(!parse_map_enabled(Some("0")));
        assert!(!parse_map_enabled(Some("false")));
    }
}
