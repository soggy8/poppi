//! The keyboard shortcut that opens Poppi, as a GNOME custom shortcut
//! (Poppi does not grab keys itself). Also finds what else a key
//! combination is already bound to, so the setup can warn about clashes.

use std::process::Command;

const MEDIA_KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
const CUSTOM_BASE: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings";
const OUR_NAME: &str = "Poppi Launcher";
/// Schemas holding GNOME's built-in shortcuts.
const BUILT_IN: [&str; 5] = [
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.shell.keybindings",
    "org.gnome.mutter.keybindings",
    "org.gnome.mutter.wayland.keybindings",
    "org.gnome.settings-daemon.plugins.media-keys",
];

fn gsettings(args: &[&str]) -> Result<String, String> {
    let output = Command::new("gsettings")
        .args(args)
        .output()
        .map_err(|e| format!("Could not run gsettings: {}", e))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// True on GNOME, where custom shortcuts can be set from here.
pub fn supported() -> bool {
    gsettings(&["get", MEDIA_KEYS, "custom-keybindings"]).is_ok()
}

/// The strings in a GVariant string array as gsettings prints it:
/// `['/a/', '/b/']` or `@as []`.
fn parse_list(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find('\'') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('\'') else {
            break;
        };
        items.push(after[..end].to_string());
        rest = &after[end + 1..];
    }
    items
}

/// A single gsettings string value without its quotes.
fn parse_string(value: &str) -> String {
    value
        .trim()
        .trim_start_matches('\'')
        .trim_end_matches('\'')
        .to_string()
}

/// Accelerators compare equal however GNOME spelled them:
/// `<Primary>Space` and `<Control>space` are the same keys.
fn normalize(accel: &str) -> String {
    accel
        .to_lowercase()
        .replace("<primary>", "<control>")
        .replace("<ctrl>", "<control>")
}

struct Custom {
    path: String,
    name: String,
    command: String,
    binding: String,
}

fn custom_shortcuts() -> Vec<Custom> {
    let Ok(list) = gsettings(&["get", MEDIA_KEYS, "custom-keybindings"]) else {
        return Vec::new();
    };
    parse_list(&list)
        .into_iter()
        .map(|path| {
            let schema = format!("{}.custom-keybinding:{}", MEDIA_KEYS, path);
            let get = |key: &str| {
                gsettings(&["get", &schema, key])
                    .map(|v| parse_string(&v))
                    .unwrap_or_default()
            };
            Custom {
                name: get("name"),
                command: get("command"),
                binding: get("binding"),
                path,
            }
        })
        .collect()
}

/// The key combination currently bound to Poppi, if any.
pub fn current() -> Option<String> {
    custom_shortcuts()
        .into_iter()
        .find(|c| c.name == OUR_NAME)
        .map(|c| c.binding)
        .filter(|b| !b.is_empty())
}

/// What the built-in shortcut lines (`schema key ['<Super>a', …]`) bind
/// `accel` to, as readable names like "switch input source".
fn built_in_uses(listing: &str, accel: &str) -> Vec<String> {
    let wanted = normalize(accel);
    listing
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, ' ');
            let (_schema, key, value) = (parts.next()?, parts.next()?, parts.next()?);
            let values = if value.trim_start().starts_with('[') || value.starts_with("@as") {
                parse_list(value)
            } else {
                vec![parse_string(value)]
            };
            values
                .iter()
                .any(|v| normalize(v) == wanted)
                .then(|| key.replace('-', " "))
        })
        .collect()
}

/// Everything else `accel` is bound to: built-in GNOME shortcuts and other
/// custom shortcuts (by name or command). Poppi's own is not a clash.
pub fn clashes(accel: &str) -> Vec<String> {
    let mut found = Vec::new();
    for schema in BUILT_IN {
        if let Ok(listing) = gsettings(&["list-recursively", schema]) {
            found.extend(built_in_uses(&listing, accel));
        }
    }
    let wanted = normalize(accel);
    for custom in custom_shortcuts() {
        if custom.name != OUR_NAME && normalize(&custom.binding) == wanted {
            found.push(if custom.name.is_empty() {
                custom.command
            } else {
                format!("{} ({})", custom.name, custom.command)
            });
        }
    }
    found
}

/// Other custom shortcuts on `accel`, as (dconf path, readable label).
pub fn custom_clashes(accel: &str) -> Vec<(String, String)> {
    let wanted = normalize(accel);
    custom_shortcuts()
        .into_iter()
        .filter(|c| c.name != OUR_NAME && normalize(&c.binding) == wanted)
        .map(|c| {
            let label = if c.name.is_empty() { c.command } else { c.name };
            (c.path, label)
        })
        .collect()
}

/// Take the keys away from other custom shortcuts. Each keeps its name
/// and command, so it can be given keys again in GNOME Settings.
pub fn release(paths: &[String]) -> Result<(), String> {
    for path in paths {
        let schema = format!("{}.custom-keybinding:{}", MEDIA_KEYS, path);
        gsettings(&["set", &schema, "binding", ""])?;
    }
    Ok(())
}

/// Launchers that Poppi replaces, by the program their autostart runs.
const OTHER_LAUNCHERS: [&str; 5] = ["albert", "ulauncher", "kupfer", "synapse", "cerebro"];

/// The other launcher's program in a desktop entry's `Exec`, if any.
fn launcher_in_entry(entry: &str) -> Option<&'static str> {
    let disabled = entry.lines().any(|line| {
        let line = line.trim().to_lowercase().replace(' ', "");
        line == "hidden=true" || line == "x-gnome-autostart-enabled=false"
    });
    if disabled {
        return None;
    }
    let exec = entry
        .lines()
        .find_map(|line| line.trim().strip_prefix("Exec="))?;
    let program = exec
        .split_whitespace()
        .next()?
        .rsplit('/')
        .next()?
        .to_lowercase();
    OTHER_LAUNCHERS.into_iter().find(|name| program == *name)
}

/// Another launcher started at login from the user's autostart folder:
/// its entry and program name ("albert").
pub fn other_launcher_autostart() -> Option<(std::path::PathBuf, &'static str)> {
    let dir = dirs::config_dir()?.join("autostart");
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "desktop") {
            return None;
        }
        let text = std::fs::read_to_string(&path).ok()?;
        launcher_in_entry(&text).map(|name| (path, name))
    })
}

/// Stop an autostart entry from running at login, the way GNOME's own
/// tools do: it stays in place, marked hidden, and can be turned back on.
pub fn disable_autostart_entry(path: &std::path::Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| {
            let key = line.split('=').next().unwrap_or("").trim();
            key != "Hidden" && key != "X-GNOME-Autostart-enabled"
        })
        .map(String::from)
        .collect();
    // Keys belong to the [Desktop Entry] group, right after its header.
    let at = lines
        .iter()
        .position(|line| line.trim() == "[Desktop Entry]")
        .map(|i| i + 1)
        .unwrap_or(0);
    lines.insert(at, "X-GNOME-Autostart-enabled=false".to_string());
    lines.insert(at, "Hidden=true".to_string());
    crate::utils::write_atomically(path, &(lines.join("\n") + "\n"), None)
        .map_err(|e| e.to_string())
}

/// The first free `customN` slot path, given the paths in use.
fn free_slot(paths: &[String]) -> String {
    (0..)
        .map(|n| format!("{}/custom{}/", CUSTOM_BASE, n))
        .find(|candidate| !paths.contains(candidate))
        .unwrap_or_default()
}

fn variant_list(paths: &[String]) -> String {
    let quoted: Vec<String> = paths.iter().map(|p| format!("'{}'", p)).collect();
    format!("[{}]", quoted.join(", "))
}

/// Bind `accel` to `command`, reusing Poppi's custom shortcut if there is
/// one; other custom shortcuts are left alone.
pub fn bind(accel: &str, command: &str) -> Result<(), String> {
    let shortcuts = custom_shortcuts();
    let path = match shortcuts.iter().find(|c| c.name == OUR_NAME) {
        Some(ours) => ours.path.clone(),
        None => {
            let mut paths: Vec<String> = shortcuts.iter().map(|c| c.path.clone()).collect();
            let path = free_slot(&paths);
            paths.push(path.clone());
            gsettings(&[
                "set",
                MEDIA_KEYS,
                "custom-keybindings",
                &variant_list(&paths),
            ])?;
            path
        }
    };
    let schema = format!("{}.custom-keybinding:{}", MEDIA_KEYS, path);
    gsettings(&["set", &schema, "name", OUR_NAME])?;
    gsettings(&["set", &schema, "command", command])?;
    gsettings(&["set", &schema, "binding", accel])?;
    Ok(())
}

/// What the shortcut and autostart should run: the plain name when this
/// binary is installed system-wide, its full path otherwise. GNOME runs
/// both with the session's PATH, which usually lacks ~/.local/bin, so a
/// bare name installed there would not start.
pub fn launch_command() -> String {
    let Some(exe) = std::env::current_exe().ok() else {
        return "poppi_launcher".to_string();
    };
    let exe = exe.canonicalize().unwrap_or(exe);
    command_for(&exe)
}

fn command_for(exe: &std::path::Path) -> String {
    const SYSTEM_DIRS: [&str; 4] = ["/usr/bin", "/usr/local/bin", "/bin", "/app/bin"];
    let system_wide = exe
        .parent()
        .is_some_and(|dir| SYSTEM_DIRS.iter().any(|d| dir == std::path::Path::new(d)));
    if system_wide && exe.file_name().is_some_and(|n| n == "poppi_launcher") {
        "poppi_launcher".to_string()
    } else {
        let path = exe.to_string_lossy();
        // The shortcut command is split like a shell would; keep spaces.
        if path.contains(char::is_whitespace) {
            crate::utils::shell_quote(&path)
        } else {
            path.into_owned()
        }
    }
}

/// The XDG autostart entry that starts Poppi in the background at login.
fn autostart_path() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join("autostart").join("com.poppi.launcher.desktop"))
}

pub fn autostart_enabled() -> bool {
    autostart_path().is_some_and(|p| p.exists())
}

fn autostart_entry(command: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Poppi Launcher\n\
         Comment=Start Poppi in the background so it opens instantly\n\
         Exec={} --daemon\nIcon=com.poppi.launcher\nNoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        command
    )
}

/// Start Poppi at login, or stop doing so.
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let path = autostart_path().ok_or("No config directory")?;
    if !enabled {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, autostart_entry(&launch_command())).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_runs_in_the_background() {
        let entry = autostart_entry("/opt/poppi/poppi_launcher");
        assert!(entry.contains("Exec=/opt/poppi/poppi_launcher --daemon\n"));
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
    }

    #[test]
    fn gsettings_values_parse() {
        assert_eq!(
            parse_list("['/a/custom0/', '/a/custom1/']"),
            vec!["/a/custom0/", "/a/custom1/"]
        );
        assert!(parse_list("@as []").is_empty());
        assert_eq!(parse_string("'albert toggle'"), "albert toggle");
    }

    #[test]
    fn accelerators_compare_by_meaning() {
        assert_eq!(normalize("<Primary>Space"), normalize("<Control>space"));
        assert_ne!(normalize("<Super>space"), normalize("<Control>space"));
    }

    #[test]
    fn built_in_clashes_are_named() {
        let listing = "\
org.gnome.desktop.wm.keybindings switch-input-source ['<Super>space', 'XF86Keyboard']
org.gnome.desktop.wm.keybindings always-on-top @as []
org.gnome.shell.keybindings toggle-overview ['<Super>s']";
        assert_eq!(
            built_in_uses(listing, "<Super>Space"),
            vec!["switch input source"]
        );
        assert!(built_in_uses(listing, "<Control>space").is_empty());
    }

    #[test]
    fn commands_use_full_paths_outside_system_dirs() {
        use std::path::Path;
        assert_eq!(
            command_for(Path::new("/usr/bin/poppi_launcher")),
            "poppi_launcher"
        );
        assert_eq!(
            command_for(Path::new("/home/me/.local/bin/poppi_launcher")),
            "/home/me/.local/bin/poppi_launcher"
        );
        assert_eq!(
            command_for(Path::new("/home/me/my apps/poppi_launcher")),
            "'/home/me/my apps/poppi_launcher'"
        );
    }

    #[test]
    fn other_launchers_are_found_in_autostart_entries() {
        let albert = "[Desktop Entry]\nName=Albert\nExec=albert\nType=Application\n";
        assert_eq!(launcher_in_entry(albert), Some("albert"));
        assert_eq!(
            launcher_in_entry("[Desktop Entry]\nExec=/usr/bin/ulauncher --hide-window\n"),
            Some("ulauncher")
        );
        assert_eq!(launcher_in_entry("[Desktop Entry]\nExec=albertine\n"), None);
        assert_eq!(
            launcher_in_entry("[Desktop Entry]\nExec=remmina -i\n"),
            None
        );
        assert_eq!(launcher_in_entry(&format!("{}Hidden=true\n", albert)), None);

        let path =
            std::env::temp_dir().join(format!("poppi-albert-{}.desktop", std::process::id()));
        std::fs::write(&path, format!("{}X-GNOME-Autostart-enabled=true\n", albert)).unwrap();
        disable_autostart_entry(&path).unwrap();
        let disabled = std::fs::read_to_string(&path).unwrap();
        assert!(disabled.starts_with(
            "[Desktop Entry]\nHidden=true\nX-GNOME-Autostart-enabled=false\nName=Albert\n"
        ));
        assert!(!disabled.contains("enabled=true"));
        assert_eq!(launcher_in_entry(&disabled), None);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn new_shortcuts_take_the_first_free_slot() {
        let used = vec![
            format!("{}/custom0/", CUSTOM_BASE),
            format!("{}/custom2/", CUSTOM_BASE),
        ];
        assert_eq!(free_slot(&used), format!("{}/custom1/", CUSTOM_BASE));
        assert_eq!(
            variant_list(&used[..1]),
            format!("['{}/custom0/']", CUSTOM_BASE)
        );
    }
}

#[cfg(test)]
mod live_tests {
    /// Reads (never writes) the real GNOME shortcuts:
    /// `cargo test real_clashes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_clashes() {
        for accel in [
            "<Control>space",
            "<Super>space",
            "<Super>d",
            "<Control><Alt>p",
        ] {
            println!("{accel}: {:?}", super::clashes(accel));
            println!("  custom: {:?}", super::custom_clashes(accel));
        }
        println!("other launcher: {:?}", super::other_launcher_autostart());
        println!("current: {:?}", super::current());
        println!("command: {}", super::launch_command());
    }
}
