//! What GNOME tells us about screens and windows: the primary screen
//! (Mutter's display config) and where windows are (the window-calls
//! extension, which the window switcher uses too). On Wayland an app may
//! not place its own window or see others', so this is the only way to open
//! on the primary screen or to know which window a question is about.
//! Everything here fails softly: without GNOME or the extension the
//! launcher just behaves as before.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use serde::Deserialize;

const WINDOWS_PATH: &str = "/org/gnome/Shell/Extensions/Windows";
const WINDOWS_IFACE: &str = "org.gnome.Shell.Extensions.Windows";
const CALL_TIMEOUT_MS: i32 = 300;

/// A rectangle in desktop (logical) coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    fn centre(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    fn of_monitor(monitor: &gdk::Monitor) -> Self {
        let g = monitor.geometry();
        Rect {
            x: g.x(),
            y: g.y(),
            width: g.width(),
            height: g.height(),
        }
    }
}

fn call(
    bus: &str,
    path: &str,
    iface: &str,
    method: &str,
    parameters: Option<&glib::Variant>,
) -> Option<glib::Variant> {
    let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    connection
        .call_sync(
            Some(bus),
            path,
            iface,
            method,
            parameters,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
        )
        .ok()
}

fn windows_call(method: &str, parameters: Option<&glib::Variant>) -> Option<String> {
    let reply = call(
        "org.gnome.Shell",
        WINDOWS_PATH,
        WINDOWS_IFACE,
        method,
        parameters,
    )?;
    reply.try_child_value(0)?.str().map(str::to_string)
}

#[derive(Debug, Deserialize)]
struct ListedWindow {
    id: u32,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    wm_class: Option<String>,
    #[serde(default)]
    window_type: u32,
    #[serde(default = "yes")]
    in_current_workspace: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct Details {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    #[serde(default)]
    minimized: bool,
}

/// Windows bottom first, as window-calls lists them.
fn list() -> Option<Vec<ListedWindow>> {
    serde_json::from_str(&windows_call("List", None)?).ok()
}

fn details(id: u32) -> Option<Details> {
    serde_json::from_str(&windows_call("Details", Some(&(id,).to_variant()))?).ok()
}

/// Origin of the primary screen, from Mutter.
fn primary_origin() -> Option<(i32, i32)> {
    let state = call(
        "org.gnome.Mutter.DisplayConfig",
        "/org/gnome/Mutter/DisplayConfig",
        "org.gnome.Mutter.DisplayConfig",
        "GetCurrentState",
        None,
    )?;
    // (serial, monitors, logical_monitors a(iiduba(ssss)a{sv}), properties)
    let logical = state.try_child_value(2)?;
    (0..logical.n_children()).find_map(|i| {
        let monitor = logical.child_value(i);
        let primary = monitor.try_child_value(4)?.get::<bool>()?;
        let x = monitor.try_child_value(0)?.get::<i32>()?;
        let y = monitor.try_child_value(1)?.get::<i32>()?;
        primary.then_some((x, y))
    })
}

fn monitors(display: &gdk::Display) -> Vec<Rect> {
    let list = display.monitors();
    (0..list.n_items())
        .filter_map(|i| list.item(i)?.downcast::<gdk::Monitor>().ok())
        .map(|m| Rect::of_monitor(&m))
        .collect()
}

/// Where a window at `window` should go to sit on `primary` the way it sat
/// on `current`: same offset from the screen's centre. `None` when it is
/// already on the primary screen.
pub fn position_on(window: Rect, current: Rect, primary: Rect) -> Option<(i32, i32)> {
    if current == primary {
        return None;
    }
    let (wx, wy) = window.centre();
    let (cx, cy) = current.centre();
    let (px, py) = primary.centre();
    let mut x = px + (wx - cx) - window.width / 2;
    let mut y = py + (wy - cy) - window.height / 2;
    // Keep it on the screen, even when that one is smaller.
    x = x.clamp(
        primary.x,
        (primary.x + primary.width - window.width).max(primary.x),
    );
    y = y.clamp(
        primary.y,
        (primary.y + primary.height - window.height).max(primary.y),
    );
    Some((x, y))
}

/// Our own window titled `title`, if the extension can see it.
fn own_window(title: &str) -> Option<u32> {
    let pid = std::process::id();
    list()?
        .into_iter()
        .find(|w| w.pid == Some(pid) && w.title.as_deref() == Some(title))
        .map(|w| w.id)
}

/// Whether the extension lists our window titled `title` yet.
pub fn is_listed(title: &str) -> bool {
    own_window(title).is_some()
}

/// Move our window titled `title` onto the primary screen, if it is on
/// another one. Returns whether it was moved.
pub fn move_to_primary(display: &gdk::Display, title: &str) -> bool {
    let screens = monitors(display);
    if screens.len() < 2 {
        return false;
    }
    let Some((px, py)) = primary_origin() else {
        return false;
    };
    let Some(primary) = screens.iter().find(|r| r.x == px && r.y == py).copied() else {
        return false;
    };
    let Some(id) = own_window(title) else {
        return false;
    };
    let Some(at) = details(id) else {
        return false;
    };
    let window = Rect {
        x: at.x,
        y: at.y,
        width: at.width,
        height: at.height,
    };
    let (wx, wy) = window.centre();
    let Some(current) = screens.iter().find(|r| r.contains(wx, wy)).copied() else {
        return false;
    };
    let Some((x, y)) = position_on(window, current, primary) else {
        return false;
    };
    windows_call("Move", Some(&(id, x, y).to_variant())).is_some()
}

/// The window the user was in before the launcher opened: the topmost
/// normal window of another app on this workspace.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviousWindow {
    pub class: String,
    pub frame: Rect,
}

pub fn previous_window() -> Option<PreviousWindow> {
    let pid = std::process::id();
    let windows = list()?;
    windows
        .iter()
        .rev()
        .filter(|w| w.pid != Some(pid) && w.window_type == 0 && w.in_current_workspace)
        .find_map(|w| {
            let at = details(w.id).filter(|d| !d.minimized)?;
            Some(PreviousWindow {
                class: w.wm_class.clone().unwrap_or_default(),
                frame: Rect {
                    x: at.x,
                    y: at.y,
                    width: at.width,
                    height: at.height,
                },
            })
        })
}

/// The whole desktop's bounds: what a full screenshot shows.
pub fn desktop_bounds(display: &gdk::Display) -> Option<Rect> {
    let screens = monitors(display);
    let left = screens.iter().map(|r| r.x).min()?;
    let top = screens.iter().map(|r| r.y).min()?;
    let right = screens.iter().map(|r| r.x + r.width).max()?;
    let bottom = screens.iter().map(|r| r.y + r.height).max()?;
    Some(Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_window_keeps_its_place_on_the_primary_screen() {
        let left = rect(0, 0, 1920, 1080);
        let right = rect(1920, 0, 1920, 1080);
        // Centred on the right screen: centred on the left one.
        let window = rect(1920 + 528, 310, 864, 460);
        assert_eq!(position_on(window, right, left), Some((528, 310)));
        // Already there: stays.
        assert_eq!(position_on(rect(528, 310, 864, 460), left, left), None);
    }

    #[test]
    fn screens_of_other_sizes_keep_it_inside() {
        let big = rect(0, 0, 2560, 1440);
        let small = rect(2560, 200, 1280, 720);
        let window = rect(848, 490, 864, 460);
        let (x, y) = position_on(window, big, small).unwrap();
        assert_eq!((x, y), (2560 + 208, 200 + 130));
        // Taller than the screen: its top stays on it.
        let tall = rect(848, 100, 864, 1000);
        let (_, y) = position_on(tall, big, small).unwrap();
        assert_eq!(y, 200);
    }

    #[test]
    fn listed_windows_parse() {
        let json = r#"[{"in_current_workspace":true,"wm_class":"kitty","title":"t","pid":5,"id":7,"window_type":0,"focus":true}]"#;
        let windows: Vec<ListedWindow> = serde_json::from_str(json).unwrap();
        assert_eq!(windows[0].id, 7);
        assert_eq!(windows[0].wm_class.as_deref(), Some("kitty"));
        let details: Details = serde_json::from_str(
            r#"{"x":0,"y":35,"width":1920,"height":1045,"minimized":false,"title":"x"}"#,
        )
        .unwrap();
        assert_eq!(
            (details.x, details.y, details.width, details.height),
            (0, 35, 1920, 1045)
        );
    }
}
