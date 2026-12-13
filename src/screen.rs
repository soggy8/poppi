//! A picture of the screen for questions about it ("what's this error on
//! my screen?"). Taken only when such a question is sent, through the
//! desktop's screenshot portal, cropped to the window the user was in (or
//! the whole desktop when that is unknown), scaled down to what models read
//! well and kept in memory only: the file the portal saves is deleted at
//! once.

use crate::ai::Picture;
use crate::desktop::{self, Rect};
use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Longest side sent; models scale larger pictures down anyway.
const MAX_SIDE: i32 = 1568;
const JPEG_QUALITY: &str = "85";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
/// Long enough to answer a first-time permission dialog.
const PORTAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// Questions about the screen: "what's on my screen", "explain the error
/// on screen". Plain mentions ("turn off the screen", "screen brightness")
/// are not.
pub fn wanted(question: &str) -> bool {
    let words: Vec<String> = question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.iter().enumerate().any(|(i, word)| {
        if word != "screen" {
            return false;
        }
        let before = |n: usize| i.checked_sub(n).map(|j| words[j].as_str());
        match before(1) {
            Some("my" | "this" | "on") => true,
            Some("the") => matches!(before(2), Some("on" | "at" | "in" | "see")),
            _ => false,
        }
    })
}

/// Where the picture should be cut from a screenshot of `bounds`, scaled
/// to the screenshot's pixels.
pub fn crop_rect(window: Option<Rect>, bounds: Rect, image: (i32, i32)) -> (i32, i32, i32, i32) {
    let (width, height) = image;
    let Some(window) = window else {
        return (0, 0, width, height);
    };
    let scale = width as f64 / bounds.width.max(1) as f64;
    let px = |v: i32| (v as f64 * scale).round() as i32;
    let left = px(window.x - bounds.x).clamp(0, width);
    let top = px(window.y - bounds.y).clamp(0, height);
    let right = px(window.x - bounds.x + window.width).clamp(left, width);
    let bottom = px(window.y - bounds.y + window.height).clamp(top, height);
    if right - left < 16 || bottom - top < 16 {
        return (0, 0, width, height);
    }
    (left, top, right - left, bottom - top)
}

/// Size after scaling `(w, h)` down to fit `MAX_SIDE`.
pub fn fitted(w: i32, h: i32) -> (i32, i32) {
    let longest = w.max(h);
    if longest <= MAX_SIDE {
        return (w, h);
    }
    let f = MAX_SIDE as f64 / longest as f64;
    (
        ((w as f64 * f).round() as i32).max(1),
        ((h as f64 * f).round() as i32).max(1),
    )
}

fn encode(
    path: &std::path::Path,
    window: Option<Rect>,
    bounds: Option<Rect>,
) -> Result<Picture, String> {
    let full = gdk_pixbuf::Pixbuf::from_file(path).map_err(|e| e.to_string())?;
    let size = (full.width(), full.height());
    let (x, y, w, h) = match bounds {
        Some(bounds) => crop_rect(window, bounds, size),
        None => (0, 0, size.0, size.1),
    };
    let cropped = full.new_subpixbuf(x, y, w, h);
    let (fw, fh) = fitted(w, h);
    let scaled = if (fw, fh) == (w, h) {
        cropped
    } else {
        cropped
            .scale_simple(fw, fh, gdk_pixbuf::InterpType::Bilinear)
            .ok_or("could not scale the picture")?
    };
    // JPEG has no transparency.
    let opaque = if scaled.has_alpha() {
        let flat = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, fw, fh)
            .ok_or("out of memory")?;
        scaled.composite(
            &flat,
            0,
            0,
            fw,
            fh,
            0.0,
            0.0,
            1.0,
            1.0,
            gdk_pixbuf::InterpType::Nearest,
            255,
        );
        flat
    } else {
        scaled
    };
    let jpeg = opaque
        .save_to_bufferv("jpeg", &[("quality", JPEG_QUALITY)])
        .map_err(|e| e.to_string())?;
    Ok(Picture {
        jpeg: Arc::new(jpeg),
    })
}

/// Take the picture and hand it to `done` (on the main thread). Call it
/// while the launcher is invisible: it would be in the picture otherwise.
pub fn capture(display: &gdk::Display, done: impl FnOnce(Result<Picture, String>) + 'static) {
    // Test runs have no portal: they bring a picture of their own.
    if let Ok(path) = std::env::var("POPPI_SCREENSHOT_FILE") {
        let picture = encode(std::path::Path::new(&path), None, None);
        glib::idle_add_local_once(move || done(picture));
        return;
    }
    let window = desktop::previous_window().map(|w| w.frame);
    let bounds = desktop::desktop_bounds(display);
    screenshot_file(move |file| {
        let picture = file.and_then(|path| {
            let picture = encode(&path, window, bounds);
            // Saved only to be read here; it was never the user's.
            let _ = std::fs::remove_file(&path);
            picture
        });
        done(picture);
    });
}

/// A screenshot of the whole desktop saved to a file, from the portal or,
/// without one, a screenshot program. The caller deletes the file.
pub fn screenshot_file(done: impl FnOnce(Result<PathBuf, String>) + 'static) {
    portal_screenshot(move |result| match result {
        Ok(path) => done(Ok(path)),
        Err(PortalError::Missing(why)) => command_screenshot(why, done),
        Err(PortalError::Failed(why)) => done(Err(why)),
    });
}

enum PortalError {
    /// No screenshot portal on this desktop: try a program instead.
    Missing(String),
    /// The portal is there but took no picture (refused, cancelled, slow).
    Failed(String),
}

/// The D-Bus errors that mean "there is no such portal".
fn portal_missing(error: &glib::Error) -> bool {
    [
        gio::DBusError::ServiceUnknown,
        gio::DBusError::NameHasNoOwner,
        gio::DBusError::UnknownMethod,
        gio::DBusError::UnknownInterface,
        gio::DBusError::UnknownObject,
        gio::DBusError::SpawnServiceNotFound,
    ]
    .into_iter()
    .any(|code| error.matches(code))
}

/// What the portal's Response signal, `(u a{sv})`, says.
fn portal_response(params: &glib::Variant) -> Result<PathBuf, PortalError> {
    let code = params.try_child_value(0).and_then(|v| v.get::<u32>());
    match code {
        Some(0) => {}
        Some(1) => return Err(PortalError::Failed("the screenshot was cancelled".into())),
        _ => {
            return Err(PortalError::Failed(
                "the screenshot was not allowed or failed".into(),
            ))
        }
    }
    let uri = params
        .try_child_value(1)
        .and_then(|results| glib::VariantDict::new(Some(&results)).lookup_value("uri", None))
        .and_then(|v| v.get::<String>())
        .ok_or_else(|| PortalError::Failed("the desktop returned no screenshot".into()))?;
    glib::filename_from_uri(&uri)
        .map(|(path, _)| path)
        .map_err(|e| PortalError::Failed(e.to_string()))
}

/// The `Screenshot` call's arguments: `(s parent_window, a{sv} options)`.
/// A tuple of `("", dict.end())` would wrap the dict as a variant, `(sv)`,
/// which the portal refuses.
fn portal_arguments(token: &str) -> glib::Variant {
    let options = glib::VariantDict::new(None);
    options.insert_value("handle_token", &token.to_variant());
    options.insert_value("interactive", &false.to_variant());
    glib::Variant::tuple_from_iter(["".to_variant(), options.end()])
}

type PortalDone = Box<dyn FnOnce(Result<PathBuf, PortalError>)>;

/// One screenshot request: the Response subscription and who is waiting.
struct PortalRequest {
    connection: gio::DBusConnection,
    subscription: Cell<Option<gio::SignalSubscriptionId>>,
    done: RefCell<Option<PortalDone>>,
}

impl PortalRequest {
    fn finish(&self, result: Result<PathBuf, PortalError>) {
        self.unsubscribe();
        let done = self.done.borrow_mut().take();
        match (done, result) {
            (Some(done), result) => done(result),
            // Answered after giving up: don't leave the file behind.
            (None, Ok(path)) => {
                let _ = std::fs::remove_file(path);
            }
            (None, Err(_)) => {}
        }
    }

    fn unsubscribe(&self) {
        if let Some(id) = self.subscription.take() {
            #[allow(deprecated)]
            self.connection.signal_unsubscribe(id);
        }
    }

    /// Listen for the Response on `path`, the request's object. The
    /// handler keeps the request alive until it is unsubscribed.
    fn subscribe(self: &Rc<Self>, path: &str) {
        self.unsubscribe();
        let request = self.clone();
        #[allow(deprecated)]
        let id = self.connection.signal_subscribe(
            Some(PORTAL),
            Some("org.freedesktop.portal.Request"),
            Some("Response"),
            Some(path),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, params| request.finish(portal_response(params)),
        );
        self.subscription.set(Some(id));
    }
}

fn portal_screenshot(done: impl FnOnce(Result<PathBuf, PortalError>) + 'static) {
    let connection = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(connection) => connection,
        Err(error) => return done(Err(PortalError::Missing(error.to_string()))),
    };
    let sender = connection
        .unique_name()
        .map(|n| n.trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let token = format!(
        "poppi{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let request = Rc::new(PortalRequest {
        connection: connection.clone(),
        subscription: Cell::new(None),
        done: RefCell::new(Some(Box::new(done))),
    });
    // Subscribe before calling, so a quick Response can't be missed. The
    // portal names the request object from the token; older ones may name
    // it otherwise and say so in the reply.
    let expected = format!("{}/request/{}/{}", PORTAL_PATH, sender, token);
    request.subscribe(&expected);

    let on_reply = request.clone();
    connection.call(
        Some(PORTAL),
        PORTAL_PATH,
        "org.freedesktop.portal.Screenshot",
        "Screenshot",
        Some(&portal_arguments(&token)),
        Some(glib::VariantTy::new("(o)").unwrap()),
        gio::DBusCallFlags::NONE,
        10_000,
        gio::Cancellable::NONE,
        move |result| match result {
            Ok(reply) => {
                let handle = reply
                    .try_child_value(0)
                    .and_then(|v| v.get::<glib::variant::ObjectPath>());
                if let Some(handle) = handle {
                    if handle.as_str() != expected && on_reply.done.borrow().is_some() {
                        on_reply.subscribe(handle.as_str());
                    }
                }
            }
            Err(error) => {
                let why = format!("no screenshot portal: {}", error.message());
                on_reply.finish(Err(if portal_missing(&error) {
                    PortalError::Missing(why)
                } else {
                    PortalError::Failed(why)
                }));
            }
        },
    );
    // Give up if no answer comes (a permission dialog left open).
    glib::timeout_add_local_once(PORTAL_TIMEOUT, move || {
        request.finish(Err(PortalError::Failed(
            "the screenshot took too long".into(),
        )));
    });
}

/// Screenshot programs for desktops without the portal, each with how to
/// save the whole screen to a file.
const PROGRAMS: &[(&str, &[&str])] = &[
    ("grim", &[]),
    ("gnome-screenshot", &["-f"]),
    ("spectacle", &["-b", "-n", "-f", "-o"]),
    ("scrot", &["-o"]),
    ("import", &["-window", "root"]),
];

fn command_screenshot(why: String, done: impl FnOnce(Result<PathBuf, String>) + 'static) {
    let programs: Vec<_> = PROGRAMS
        .iter()
        .filter(|(program, _)| crate::utils::has_command(program))
        .collect();
    if programs.is_empty() {
        return done(Err(format!(
            "{why}; and no screenshot program (grim, gnome-screenshot, spectacle, scrot)"
        )));
    }
    try_programs(programs.into_iter(), why, Box::new(done));
}

/// Run each program until one saves a picture; grim, for one, works only
/// on wlroots desktops.
fn try_programs(
    mut programs: std::vec::IntoIter<&'static (&'static str, &'static [&'static str])>,
    why: String,
    done: Box<dyn FnOnce(Result<PathBuf, String>)>,
) {
    let Some((program, args)) = programs.next() else {
        return done(Err(why));
    };
    let path = glib::user_runtime_dir().join(format!("poppi-screen-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut argv: Vec<&std::ffi::OsStr> = vec![program.as_ref()];
    argv.extend(args.iter().map(|a| std::ffi::OsStr::new(*a)));
    argv.push(path.as_os_str());
    let flags = gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE;
    let process = match gio::Subprocess::newv(&argv, flags) {
        Ok(process) => process,
        Err(error) => {
            let why = format!("{why}; {program}: {}", error.message());
            return try_programs(programs, why, done);
        }
    };
    process.wait_check_async(gio::Cancellable::NONE, move |result| match result {
        Ok(()) if path.exists() => done(Ok(path)),
        result => {
            let _ = std::fs::remove_file(&path);
            let error = result
                .err()
                .map_or("saved no picture".to_string(), |e| e.message().to_string());
            try_programs(programs, format!("{why}; {program}: {error}"), done)
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_about_the_screen() {
        for q in [
            "what's on my screen?",
            "explain the error on screen",
            "what is on the screen right now",
            "can you see the screen? what's wrong",
            "help me with this screen",
        ] {
            assert!(wanted(q), "{q}");
        }
        for q in [
            "turn off the screen",
            "screen brightness",
            "how do I take a screenshot",
            "the screen is too dim",
            "capital of France?",
        ] {
            assert!(!wanted(q), "{q}");
        }
    }

    #[test]
    fn the_window_is_cut_out_in_screenshot_pixels() {
        let bounds = Rect {
            x: 0,
            y: 0,
            width: 3840,
            height: 1080,
        };
        let window = Rect {
            x: 1920,
            y: 35,
            width: 1920,
            height: 1045,
        };
        assert_eq!(
            crop_rect(Some(window), bounds, (3840, 1080)),
            (1920, 35, 1920, 1045)
        );
        // A 2x screenshot of the same desktop.
        assert_eq!(
            crop_rect(Some(window), bounds, (7680, 2160)),
            (3840, 70, 3840, 2090)
        );
        // Off the desktop, or unknown: the whole picture.
        let gone = Rect {
            x: 5000,
            y: 0,
            width: 100,
            height: 100,
        };
        assert_eq!(
            crop_rect(Some(gone), bounds, (3840, 1080)),
            (0, 0, 3840, 1080)
        );
        assert_eq!(crop_rect(None, bounds, (3840, 1080)), (0, 0, 3840, 1080));
    }

    #[test]
    fn the_portal_gets_a_parent_window_and_options() {
        let args = portal_arguments("poppi1_0");
        assert_eq!(args.type_().as_str(), "(sa{sv})");
        assert_eq!(args.child_value(0).get::<String>().as_deref(), Some(""));
        let options = glib::VariantDict::new(Some(&args.child_value(1)));
        assert_eq!(
            options
                .lookup_value("handle_token", None)
                .and_then(|v| v.get::<String>())
                .as_deref(),
            Some("poppi1_0")
        );
        assert_eq!(
            options
                .lookup_value("interactive", None)
                .and_then(|v| v.get::<bool>()),
            Some(false)
        );
    }

    fn response(code: u32, uri: Option<&str>) -> glib::Variant {
        let results = glib::VariantDict::new(None);
        if let Some(uri) = uri {
            results.insert_value("uri", &uri.to_variant());
        }
        glib::Variant::tuple_from_iter([code.to_variant(), results.end()])
    }

    #[test]
    fn the_portal_response_gives_the_file_or_why_not() {
        assert_eq!(
            portal_response(&response(0, Some("file:///tmp/Screenshot%201.png")))
                .ok()
                .as_deref(),
            Some(std::path::Path::new("/tmp/Screenshot 1.png"))
        );
        for (code, uri) in [(0, None), (1, Some("file:///x.png")), (2, None)] {
            assert!(
                matches!(
                    portal_response(&response(code, uri)),
                    Err(PortalError::Failed(_))
                ),
                "{code}"
            );
        }
    }

    /// Takes a real screenshot through the desktop's portal (or a program
    /// when there is none) and deletes it. Not run by default: a
    /// permission dialog may appear the first time.
    /// `cargo test -- --ignored --nocapture real_screenshot`
    #[test]
    #[ignore]
    fn real_screenshot() {
        let main = glib::MainContext::default();
        let _guard = main.acquire().unwrap();
        let result: Rc<RefCell<Option<Result<PathBuf, String>>>> = Rc::new(RefCell::new(None));
        let slot = result.clone();
        let started = std::time::Instant::now();
        screenshot_file(move |r| *slot.borrow_mut() = Some(r));
        while result.borrow().is_none() {
            main.iteration(true);
        }
        let path = result.take().unwrap().expect("screenshot");
        let pixbuf = gdk_pixbuf::Pixbuf::from_file(&path).unwrap();
        println!(
            "screenshot {}x{} in {:?} at {}",
            pixbuf.width(),
            pixbuf.height(),
            started.elapsed(),
            path.display()
        );
        if let Ok(keep) = std::env::var("POPPI_KEEP_SHOT") {
            std::fs::copy(&path, keep).unwrap();
        }
        std::fs::remove_file(&path).unwrap();
        assert!(pixbuf.width() > 100 && pixbuf.height() > 100);
    }

    #[test]
    fn big_pictures_are_scaled_to_fit() {
        assert_eq!(fitted(1920, 1045), (1568, 853));
        assert_eq!(fitted(800, 600), (800, 600));
        assert_eq!(fitted(1000, 4000), (392, 1568));
    }

    #[test]
    fn a_picture_file_becomes_a_jpeg() {
        let dir = std::env::temp_dir().join(format!("poppi-screen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.png");
        let pixbuf =
            gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, true, 8, 2000, 400).unwrap();
        pixbuf.fill(0x336699ff);
        pixbuf.savev(&path, "png", &[]).unwrap();
        let window = Rect {
            x: 1000,
            y: 0,
            width: 1000,
            height: 400,
        };
        let bounds = Rect {
            x: 0,
            y: 0,
            width: 2000,
            height: 400,
        };
        let picture = encode(&path, Some(window), Some(bounds)).unwrap();
        assert_eq!(&picture.jpeg[..2], &[0xff, 0xd8]);
        let loader = gdk_pixbuf::PixbufLoader::new();
        loader.write(&picture.jpeg).unwrap();
        loader.close().unwrap();
        let back = loader.pixbuf().unwrap();
        assert_eq!((back.width(), back.height()), (1000, 400));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
