//! Controllers, keyboard and mouse of a PC, for the game's own engine.
//!
//! The engine read its pads and its keyboard through the console's library. Here the engine's functions that did so are ours ([`engine`]): they
//! give it one pad, which all pads, keys and mouse are together, and the keyboard's keys, all read once as a frame begins ([`frame`]). Pads
//! are read through XInput ([`xinput`]) or, Sony's, directly ([`playstation`]); keys and mouse become a pad by the player's `bindings.ini`
//! ([`mnk`]), and where the game can take them as they are it gets them so: the camera ([`mouselook`]), the menus and the map
//! ([`menumouse`]), driving ([`vehicle`]), and actions that no pad has a button for ([`native_actions`]).
//!
//! No reading waits: whatever can take time (a pad that has gone, motors, looking for new pads) is a thread's of its own.

mod band;
mod engine;
mod feedback;
mod feel;
mod frame;
mod haptics;
mod joined;
mod keys;
mod menumouse;
pub mod mnk;
mod mouselook;
mod native_actions;
pub mod pad;
mod playstation;
mod ps5_drive;
#[cfg(test)]
mod program_tests;
mod prompts;
mod ps5_trigger;
mod rumble;
mod script;
mod touchpad;
mod vehicle;
mod xinput;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Once, OnceLock};

use larp_loader::LoadedImage;

use feedback::Feedback;
// For a panel that shows and changes the settings in `bindings.ini`, as the rest of [`mnk`]'s public half is.
pub use vehicle::{AutoCenterMode, auto_center_hook_active};

/// Settings for a PlayStation DualSense controller, from the menu (`ds_*` in `settings.ini`). Each takes the chosen value, or `None` to return to
/// its environment variable (`LARP_DS_*`) and the default; a change counts at once, while the game runs.
pub mod dualsense {
    /// `ds_triggers`: send the title's PS5 adaptive-trigger effects, the R2 vehicle notch and the PS5 rumble curve to a DualSense.
    pub fn set_triggers(on: Option<bool>) {
        super::playstation::set_triggers(on);
    }

    /// `ds_trigger_strength`: percent the trigger effects are scaled by: 0 releases the triggers, 100 is the title's own strength.
    pub fn set_trigger_strength(percent: Option<u8>) {
        super::playstation::set_trigger_strength(percent);
    }

    /// `ds_speed_limiter`: the PS5's Adaptive Speed Limiter on a DualSense (hold R2 at the notch to keep to the road's speed limit).
    pub fn set_speed_limiter(on: Option<bool>) {
        super::playstation::set_speed_limiter(on);
    }

    /// `ds_haptics`: play the title's haptic sounds on the DualSense's actuators.
    pub fn set_haptics(on: Option<bool>) {
        super::haptics::set_enabled(on);
    }

    /// `ds_haptics_gain`: loudness of the haptics in dB on top of the title's mix.
    pub fn set_haptics_gain(db: Option<f32>) {
        super::haptics::set_gain_db(db);
    }

    /// `ds_lightbar`: show the title's lightbar colours (off keeps the lightbar dark).
    pub fn set_lightbar(on: Option<bool>) {
        super::playstation::set_lightbar(on);
    }

    /// `ds_touchpad_map`: pan and pinch the map with the touchpad (Beer's
    /// DualSense touchpad map). Independent of `ds_touchpad` gestures.
    pub fn set_touchpad_map(on: Option<bool>) {
        super::touchpad::set_map_enabled(on);
    }

    /// `ds_touchpad`: 0 off, 1 on (D-pad swipes), 2 split (also right-half click as Menu).
    pub fn set_touchpad(mode: Option<u8>) {
        use super::touchpad::TouchpadMode;
        super::touchpad::set_mode(mode.map(|m| match m {
            0 => TouchpadMode::Off,
            2 => TouchpadMode::Split,
            _ => TouchpadMode::Full,
        }));
    }

    /// `ds_speaker`: play the title's route-6 "Pad" sounds on the DualSense's own speaker.
    pub fn set_speaker(on: Option<bool>) {
        super::haptics::set_speaker(on);
    }

    /// `ds_speaker_gain`: loudness of the pad speaker in dB on top of the title's mix.
    pub fn set_speaker_gain(db: Option<f32>) {
        super::haptics::set_speaker_gain_db(db);
    }

    /// `ds_police_radio`: route the PS5 police radio to the controller (speaker when on, else the main output).
    pub fn set_police_radio(on: Option<bool>) {
        super::haptics::set_radio(on);
    }

    /// `ds_ps5_feel`: the PS5 build's finer engine and road shake on DualSense (0 dB haptics gain, PS5 engine haptics and pad shake).
    pub fn set_ps5_feel(on: Option<bool>) {
        super::feel::set_enabled(on);
    }

    /// `ds_trigger_rumble`: 0 vibrate (0x26), 1 wall (0x21), 2 off.
    pub fn set_trigger_rumble(mode: Option<u8>) {
        super::playstation::set_trigger_rumble(mode);
    }
}

/// The main program's mapped image, as the loader told us before the game runs (Beer reads the same two values from its runtime).
pub(crate) mod runtime {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static BASE: AtomicUsize = AtomicUsize::new(0);
    static SIZE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn set(base: usize, size: usize) {
        BASE.store(base, Ordering::Release);
        SIZE.store(size, Ordering::Release);
    }

    pub(crate) fn main_image() -> Option<usize> {
        let base = BASE.load(Ordering::Acquire);
        (base != 0).then_some(base)
    }

    pub(crate) fn image_size(base: usize) -> usize {
        if base == BASE.load(Ordering::Acquire) {
            SIZE.load(Ordering::Acquire)
        } else {
            0
        }
    }
}

/// The one build of the game that this is made for (BLAKE3).
const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// What the input needs from the program around it.
pub struct Host {
    /// The game's program as it is mapped: the pictures of the prompts are changed through it.
    pub image: LoadedImage,
    /// The number of the frame being made: a script of inputs can wait for one.
    pub frame: fn() -> u64,
    /// The world has been drawn: such a script leaves out what was meant for the menus before it.
    pub world_drawn: fn() -> bool,
    /// Pads, keys and mouse are kept from the game: a panel of ours has them. Nothing else may ever do that, no test either: whoever sits there can
    /// always take over. Asked once a frame and for every message.
    pub held_out: fn() -> bool,
}

static HOST: OnceLock<Host> = OnceLock::new();

fn held_out() -> bool {
    HOST.get().is_some_and(|host| (host.held_out)())
}

/// The number of the frame being made, and whether the world has been drawn.
fn progress() -> (u64, bool) {
    HOST.get().map_or((0, false), |host| ((host.frame)(), (host.world_drawn)()))
}

/// Puts ours in the place of the engine's functions that asked the console's library, and begins looking for pads. An error means that nothing
/// was changed. What is only more than the console had (the mouse's camera, the prompts, a pad's haptics) says for itself in the log if it
/// cannot be there.
///
/// # Safety
/// `base` is where the program of this build is mapped, and nothing of it runs yet.
pub unsafe fn install(base: usize, host: Host) -> Result<(), String> {
    let image = host.image.clone();
    if image.base() != base {
        return Err(format!("the program is mapped at {:#x}, not at {base:#x}", image.base()));
    }
    // SAFETY: the caller's promise.
    unsafe { engine::install(base) }?;
    // The engine's functions being ours now, this is the first time.
    let _ = HOST.set(host);
    frame::begin(script::load());
    xinput::start();
    rumble::start();
    let size = image.info().size_of_image as usize;
    runtime::set(base, size);
    // SAFETY: the caller's promise; each compares the program's code before it changes any.
    unsafe {
        prompts::install(&image);
        playstation::install_hook();
        haptics::install();
        mouselook::install_asked(base);
        vehicle::install(base);
        native_actions::install(base);
    }
    tracing::info!("input: pads, keyboard and mouse are ours");
    Ok(())
}

/// Says `what` once; for a panic that must not get into the engine or into Windows.
fn survived<T>(once: &'static Once, what: &str, work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|_| once.call_once(|| tracing::error!("input: {what}"))).ok()
}

/// The window's messages (raw input, keys, wheel, focus): an answer when the message is ours.
pub fn window_message(window: isize, message: u32, wparam: usize, lparam: isize) -> Option<isize> {
    static ONCE: Once = Once::new();
    survived(&ONCE, "a message of the window's was not understood", || {
        keys::window_message(message, wparam, lparam);
        mnk::window_message(window as _, message, wparam, lparam)
    })?
}

/// What all pads together read in this frame, also while [`Host::held_out`] keeps them from the game: for a panel of ours, since nobody else
/// reads the pads.
pub fn pads_now() -> pad::PadState {
    frame::pads_now()
}

/// The title is loading or showing its front end, outside the pause menu. (After Tequila 0.7.2, GPL-3.0-or-later.)
pub fn on_loading_screen() -> bool {
    // SAFETY: the host owns the verified image until the program exits.
    HOST.get().is_some_and(|host| unsafe { mouselook::loading(host.image.base()) })
}

/// How long ago the player last did something in the game's window with a pad, a key or the mouse, in a panel of ours too; `None`: nothing yet. What a script of inputs or a scene presses is nobody's hand.
pub fn untouched_for() -> Option<std::time::Duration> {
    frame::untouched_for()
}

/// What stands in the game's address slot for the library's one function. Nothing of the engine's calls it any more. If something does, the log
/// says so, and the engine stops at once: it has no way to go on without the library.
pub fn imports() -> Vec<(&'static str, &'static str, usize)> {
    vec![("gameinput.dll", "#1", no_library as *const () as usize)]
}

extern "system" fn no_library(library: *mut usize) -> i32 {
    const NOT_THERE: i32 = 0x8000_4001_u32 as i32;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| tracing::error!("input: the engine asked for the console's controller library, which is not here"));
    if !library.is_null() {
        // SAFETY: the caller's place for the library's object.
        unsafe { library.write(0) };
    }
    NOT_THERE
}

/// The end: motors off, the pads' light as it was, triggers released, and nothing turns them on again, whatever the game still asks for. For every
/// way out of the program, while its threads still run; more than once does no harm. A pad that does not answer is waited for a quarter of a
/// second.
pub fn shut_down() {
    haptics::stop();
    rumble::stop();
    playstation::stop_rumble();
}

/// Whether this is the process of its own that `test` (by its path) wants, because it changes for good what other tests need as it was. Anywhere
/// else this makes one for it, with `variables` set, and requires that the test ran there and passed.
#[cfg(test)]
pub(crate) fn alone(test: &str, variables: &[(&str, &dyn AsRef<std::ffi::OsStr>)]) -> bool {
    const ALONE: &str = "HUSTLER_TEST_ALONE";
    if std::env::var(ALONE).is_ok_and(|alone| alone == test) {
        return true;
    }
    let (_, name) = test.split_once("::").unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", name, "--nocapture", "--include-ignored"]).env(ALONE, test);
    for (variable, value) in variables {
        child.env(variable, value);
    }
    let child = child.output().unwrap();
    let said = String::from_utf8_lossy(&child.stdout);
    assert!(child.status.success() && said.contains("1 passed;"), "{said}{}", String::from_utf8_lossy(&child.stderr));
    print!("{said}");
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_is_not_there() {
        let [(library, function, address)] = imports()[..] else { panic!("one function") };
        assert_eq!((library, function), ("gameinput.dll", "#1"));
        assert_ne!(address, 0);
        let mut object = 5;
        assert!(no_library(&mut object) < 0);
        assert_eq!(object, 0);
        assert!(no_library(std::ptr::null_mut()) < 0);
    }

    #[test]
    fn a_panic_stays_here_and_is_said_once() {
        static ONCE: Once = Once::new();
        assert_eq!(survived(&ONCE, "test", || 5), Some(5));
        assert_eq!(survived(&ONCE, "test", || -> i32 { panic!("expected by a test") }), None);
        assert!(ONCE.is_completed());
    }
}
