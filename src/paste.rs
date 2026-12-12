//! Pasting into the window the launcher was opened over.
//!
//! GNOME lets no app type into another one, and has no `wtype` or
//! `xdotool`. What it does take is a keyboard: the launcher puts the text on
//! the clipboard and a short-lived virtual keyboard (`/dev/uinput`, which
//! systemd gives the logged-in user) presses Ctrl+V once focus is back in
//! that window. Where `/dev/uinput` cannot be opened the text simply stays
//! on the clipboard and the caller says so.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Time for the compositor to pick up a new input device.
const DEVICE_SETTLE: Duration = Duration::from_millis(2500);
/// Time for the app to read the clipboard before the device goes away.
const AFTER_KEYS: Duration = Duration::from_millis(60);

const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const SYN_REPORT: u16 = 0;
const KEY_LEFTCTRL: u16 = 29;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_V: u16 = 47;
const KEY_LAST_ORDINARY: u16 = 248;

// ioctl numbers from <linux/uinput.h>.
const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;
const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const UI_DEV_DESTROY: libc::c_ulong = 0x5502;
const BUS_VIRTUAL: u16 = 0x06;

#[repr(C)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
struct UinputSetup {
    id: InputId,
    name: [u8; 80],
    ff_effects_max: u32,
}

/// Which keys paste in the target window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteKeys {
    CtrlV,
    /// Terminals keep Ctrl+V for the program running in them.
    CtrlShiftV,
}

impl PasteKeys {
    /// The keys for a window of this class (`kitty`, `org.gnome.Ptyxis`…).
    pub fn for_class(class: &str) -> Self {
        let class = class.to_lowercase();
        const TERMINALS: [&str; 12] = [
            "kitty",
            "terminal",
            "ptyxis",
            "konsole",
            "alacritty",
            "foot",
            "wezterm",
            "tilix",
            "terminator",
            "xterm",
            "ghostty",
            "console",
        ];
        if TERMINALS.iter().any(|t| class.contains(t)) {
            PasteKeys::CtrlShiftV
        } else {
            PasteKeys::CtrlV
        }
    }
}

/// A virtual keyboard that only ever presses the paste keys.
struct Keyboard {
    file: File,
}

impl Keyboard {
    fn create() -> Result<Self, String> {
        let file = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uinput")
            .map_err(|e| format!("cannot open /dev/uinput: {}", e))?;
        let fd = file.as_raw_fd();
        let ioctl = |request: libc::c_ulong, arg: libc::c_ulong| {
            // SAFETY: plain integer ioctls on a uinput descriptor we own.
            if unsafe { libc::ioctl(fd, request as _, arg) } < 0 {
                Err(format!("uinput: {}", std::io::Error::last_os_error()))
            } else {
                Ok(())
            }
        };
        ioctl(UI_SET_EVBIT, EV_KEY as libc::c_ulong)?;
        // udev only calls it a keyboard (and the compositor only listens to
        // it) when it has the ordinary keys, Esc to D at least.
        for key in 1..=KEY_LAST_ORDINARY {
            ioctl(UI_SET_KEYBIT, key as libc::c_ulong)?;
        }
        let mut setup = UinputSetup {
            id: InputId {
                bustype: BUS_VIRTUAL,
                vendor: 0x1209,
                product: 0x0f0f,
                version: 1,
            },
            name: [0; 80],
            ff_effects_max: 0,
        };
        let name = b"Poppi Launcher paste";
        setup.name[..name.len()].copy_from_slice(name);
        // SAFETY: UI_DEV_SETUP reads one `struct uinput_setup`, laid out as above.
        if unsafe { libc::ioctl(fd, UI_DEV_SETUP as _, &setup as *const UinputSetup) } < 0 {
            return Err(format!("uinput: {}", std::io::Error::last_os_error()));
        }
        ioctl(UI_DEV_CREATE, 0)?;
        Ok(Self { file })
    }

    fn event(&mut self, kind: u16, code: u16, value: i32) -> Result<(), String> {
        // struct input_event: a zero timeval (the kernel stamps it), then
        // type, code and value.
        let mut bytes = [0u8; std::mem::size_of::<libc::timeval>() + 8];
        let at = std::mem::size_of::<libc::timeval>();
        bytes[at..at + 2].copy_from_slice(&kind.to_ne_bytes());
        bytes[at + 2..at + 4].copy_from_slice(&code.to_ne_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&value.to_ne_bytes());
        self.file
            .write_all(&bytes)
            .map_err(|e| format!("uinput: {}", e))
    }

    fn key(&mut self, code: u16, down: bool) -> Result<(), String> {
        self.event(EV_KEY, code, down as i32)?;
        self.event(EV_SYN, SYN_REPORT, 0)?;
        // Some apps miss modifiers that arrive in the same instant.
        std::thread::sleep(Duration::from_millis(8));
        Ok(())
    }

    fn press(&mut self, keys: PasteKeys) -> Result<(), String> {
        let modifiers: &[u16] = match keys {
            PasteKeys::CtrlV => &[KEY_LEFTCTRL],
            PasteKeys::CtrlShiftV => &[KEY_LEFTCTRL, KEY_LEFTSHIFT],
        };
        for &m in modifiers {
            self.key(m, true)?;
        }
        let result = self.key(KEY_V, true).and_then(|()| self.key(KEY_V, false));
        // Always let go of the modifiers, even if V failed.
        for &m in modifiers.iter().rev() {
            let _ = self.key(m, false);
        }
        result
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        // SAFETY: integer ioctl on our own descriptor.
        unsafe {
            libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY as _, 0);
        }
    }
}

/// The keyboard, once made, and when.
static KEYBOARD: Mutex<Option<(Keyboard, Instant)>> = Mutex::new(None);

/// Make the keyboard now, in the background, so that it is ready by the
/// time something is pasted. Does nothing where uinput is not available.
pub fn prepare() {
    // UI tests run in a headless compositor, but this keyboard would be a
    // real one, typing into the real desktop.
    if cfg!(feature = "ui-test") {
        return;
    }
    std::thread::Builder::new()
        .name("poppi-keyboard".into())
        .spawn(|| {
            let mut slot = KEYBOARD.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                match Keyboard::create() {
                    Ok(keyboard) => *slot = Some((keyboard, Instant::now())),
                    Err(error) => eprintln!("poppi: no pasting into apps: {}", error),
                }
            }
        })
        .ok();
}

/// Press the paste keys in whatever window has focus. Blocks until the
/// keyboard is ready (only the first time) and the keys are sent: call it
/// off the main thread, once the launcher has hidden and focus is back in
/// the window below.
pub fn press_paste(keys: PasteKeys) -> Result<(), String> {
    if cfg!(feature = "ui-test") {
        eprintln!("UI-TEST paste keys={:?}", keys);
        return Ok(());
    }
    let mut slot = KEYBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some((Keyboard::create()?, Instant::now()));
    }
    let (keyboard, made) = slot.as_mut().expect("just made");
    if let Some(wait) = DEVICE_SETTLE.checked_sub(made.elapsed()) {
        std::thread::sleep(wait);
    }
    keyboard.press(keys)?;
    std::thread::sleep(AFTER_KEYS);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_paste_with_shift() {
        assert_eq!(PasteKeys::for_class("kitty"), PasteKeys::CtrlShiftV);
        assert_eq!(
            PasteKeys::for_class("org.gnome.Ptyxis"),
            PasteKeys::CtrlShiftV
        );
        assert_eq!(
            PasteKeys::for_class("org.gnome.Console"),
            PasteKeys::CtrlShiftV
        );
        assert_eq!(
            PasteKeys::for_class("app.zen_browser.zen"),
            PasteKeys::CtrlV
        );
        assert_eq!(
            PasteKeys::for_class("org.gnome.TextEditor"),
            PasteKeys::CtrlV
        );
        assert_eq!(PasteKeys::for_class(""), PasteKeys::CtrlV);
    }

    #[test]
    fn the_setup_struct_matches_the_kernel() {
        // _IOW('U', 3, struct uinput_setup) encodes the struct's size.
        assert_eq!(std::mem::size_of::<UinputSetup>(), 92);
        assert_eq!((UI_DEV_SETUP >> 16) & 0x3fff, 92);
    }
}
