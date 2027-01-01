//! Notices that the user took the mouse or the keyboard, so that a job can step back until they are done.
//! Nothing is watched in the background: the pointer and the keys are looked at only between two steps.
use std::time::Duration;

/// Less is a bump of the table.
const MOVED: i32 = 40;
/// How long their hands must be still before the job goes on.
pub const QUIET: Duration = Duration::from_secs(2);

/// The user writes in our bar.
static IN_BAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn writing_in_bar(on: bool) {
    IN_BAR.store(on, std::sync::atomic::Ordering::Release);
}

/// The keys belong to the user now. A box that was left open stops nothing for long.
pub(crate) fn bar_has_keys() -> bool {
    IN_BAR.load(std::sync::atomic::Ordering::Acquire) && platform::idle() < Duration::from_secs(8)
}

#[derive(Debug, Default)]
pub struct Hands {
    /// Where the pointer was after our last step.
    anchor: Option<(i32, i32)>,
}

fn is_moved(from: (i32, i32), to: (i32, i32)) -> bool {
    let (dx, dy) = (i64::from(to.0 - from.0), i64::from(to.1 - from.1));
    dx * dx + dy * dy > i64::from(MOVED) * i64::from(MOVED)
}

/// How long nobody touched the mouse or the keyboard.
pub(crate) fn idle() -> Duration {
    platform::idle()
}

/// Whether Ctrl, Alt or the Windows key is down.
pub(crate) fn holds_command() -> bool {
    platform::holds_command()
}

/// Writing keys pressed since the last call.
pub fn typed_keys() -> usize {
    platform::keys_pressed()
}

/// The left mouse button is down now.
pub fn button_down() -> bool {
    crate::panel::left_down()
}

/// How long nobody touched the mouse or the keyboard.
pub fn untouched_for() -> Duration {
    platform::idle()
}

impl Hands {
    /// What was moved or pressed until now does not count: it was us, or an answer to our question.
    pub fn rest(&mut self) {
        self.anchor = crate::input::cursor_pos();
        platform::keys_pressed();
    }

    /// Whether the user moved the mouse or typed since the last `rest`, and still did a moment ago.
    pub fn are_busy(&mut self) -> bool {
        if bar_has_keys() { return true; }
        // The first step of a job never waits.
        let Some(anchor) = self.anchor else {
            self.rest();
            return false;
        };
        let Some(now) = crate::input::cursor_pos() else { return false };
        // One key may be a shortcut for us, or left over from before.
        let busy = (is_moved(anchor, now) || platform::keys_pressed() > 1)
            && platform::idle() < QUIET && !platform::is_over_our_window(now);
        if !busy {
            self.rest();
        }
        busy
    }

    /// Whether the mouse and the keyboard are still by now.
    pub fn are_still(&self) -> bool {
        platform::idle() >= QUIET
    }
}

#[cfg(windows)]
mod platform {
    use std::time::Duration;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, WindowFromPoint};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount() -> u32;
    }

    /// How many writing keys were pressed since the last call. Escape, Ctrl, Alt and the like do not count.
    pub fn keys_pressed() -> usize {
        // Backspace, Tab, Enter, Space to Down, Delete, digits, letters, numbers at the right, signs.
        [0x08..=0x09, 0x0D..=0x0D, 0x20..=0x28, 0x2E..=0x2E, 0x30..=0x39, 0x41..=0x5A, 0x60..=0x6F, 0xBA..=0xC0, 0xDB..=0xDE]
            .into_iter().flatten()
            .filter(|key| unsafe { GetAsyncKeyState(*key) } & 1 != 0)
            .count()
    }

    /// Since the last movement or key of anybody, also ours.
    pub fn idle() -> Duration {
        let mut last = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        if !unsafe { GetLastInputInfo(&mut last) }.as_bool() {
            return Duration::MAX;
        }
        Duration::from_millis(u64::from(unsafe { GetTickCount() }.wrapping_sub(last.dwTime)))
    }

    pub fn holds_command() -> bool {
        [0x11, 0x12, 0x5B, 0x5C].into_iter().any(|key| unsafe { GetAsyncKeyState(key) } < 0)
    }

    /// Reading in the notch or pressing its buttons is not work of their own.
    pub fn is_over_our_window((x, y): (i32, i32)) -> bool {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(WindowFromPoint(POINT { x, y }), Some(&mut process)) };
        process == std::process::id()
    }
}

/// Not built for the Mac yet: there a job goes on as before.
#[cfg(not(windows))]
mod platform {
    pub fn keys_pressed() -> usize { 0 }
    pub fn idle() -> std::time::Duration { std::time::Duration::MAX }
    pub fn holds_command() -> bool { false }
    pub fn is_over_our_window(_: (i32, i32)) -> bool { false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bump_is_not_the_user_taking_the_mouse() {
        assert!(!is_moved((500, 500), (520, 530)) && !is_moved((500, 500), (500, 500)));
        assert!(is_moved((500, 500), (541, 500)) && is_moved((-1900, 20), (1900, 900)));
        // The first look only remembers the place, so that the first step never waits.
        let mut hands = Hands::default();
        assert!(!hands.are_busy());
    }
}
