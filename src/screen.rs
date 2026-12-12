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
use std::rc::Rc;
use std::sync::Arc;

/// Longest side sent; models scale larger pictures down anyway.
const MAX_SIDE: i32 = 1568;
const JPEG_QUALITY: &str = "85";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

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
    type Done = Box<dyn FnOnce(Result<Picture, String>)>;
    let done: Rc<RefCell<Option<Done>>> = Rc::new(RefCell::new(Some(Box::new(done))));
    let finish = {
        let done = done.clone();
        move |result: Result<Picture, String>| {
            if let Some(done) = done.borrow_mut().take() {
                done(result);
            }
        }
    };

    let connection = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(connection) => connection,
        Err(error) => return finish(Err(error.to_string())),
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
    let request_path = format!("{}/request/{}/{}", PORTAL_PATH, sender, token);

    let subscription: Rc<Cell<Option<gio::SignalSubscriptionId>>> = Rc::new(Cell::new(None));
    let on_response = {
        let finish = finish.clone();
        let subscription = subscription.clone();
        let connection = connection.clone();
        move |_: &gio::DBusConnection,
              _: &str,
              _: &str,
              _: &str,
              _: &str,
              params: &glib::Variant| {
            if let Some(id) = subscription.take() {
                #[allow(deprecated)]
                connection.signal_unsubscribe(id);
            }
            let code = params.try_child_value(0).and_then(|v| v.get::<u32>());
            let uri = params
                .try_child_value(1)
                .and_then(|results| {
                    glib::VariantDict::new(Some(&results)).lookup_value("uri", None)
                })
                .and_then(|v| v.get::<String>());
            let result = match (code, uri) {
                (Some(0), Some(uri)) => match glib::filename_from_uri(&uri) {
                    Ok((path, _)) => {
                        let picture = encode(&path, window, bounds);
                        // The portal saved it in Pictures; it was never the user's.
                        let _ = std::fs::remove_file(&path);
                        picture
                    }
                    Err(error) => Err(error.to_string()),
                },
                (Some(1), _) => Err("the screenshot was not allowed".to_string()),
                _ => Err("the desktop took no screenshot".to_string()),
            };
            finish(result);
        }
    };
    #[allow(deprecated)]
    let id = connection.signal_subscribe(
        Some(PORTAL),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&request_path),
        None,
        gio::DBusSignalFlags::NONE,
        on_response,
    );
    subscription.set(Some(id));

    let options = glib::VariantDict::new(None);
    options.insert_value("handle_token", &token.to_variant());
    options.insert_value("interactive", &false.to_variant());
    let parameters = ("", options.end()).to_variant();
    let failed = {
        let finish = finish.clone();
        let subscription = subscription.clone();
        let connection = connection.clone();
        move |error: String| {
            if let Some(id) = subscription.take() {
                #[allow(deprecated)]
                connection.signal_unsubscribe(id);
            }
            finish(Err(error));
        }
    };
    connection.call(
        Some(PORTAL),
        PORTAL_PATH,
        "org.freedesktop.portal.Screenshot",
        "Screenshot",
        Some(&parameters),
        None,
        gio::DBusCallFlags::NONE,
        10_000,
        gio::Cancellable::NONE,
        move |result| {
            if let Err(error) = result {
                failed(format!("no screenshot portal: {}", error.message()));
            }
        },
    );
    // Give up if no answer comes (a permission dialog left open).
    glib::timeout_add_local_once(std::time::Duration::from_secs(20), move || {
        finish(Err("the screenshot took too long".to_string()));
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
