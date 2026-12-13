//! Small built-in tools: media player controls (MPRIS), SSH hosts and
//! ending processes.

use crate::matching::Matcher;
use crate::utils;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
pub enum Extra {
    Media {
        command: MediaCommand,
        player: Player,
    },
    Ssh(SshHost),
    /// Connect to a host typed after `ssh` that is not in the lists.
    SshTyped(String),
    /// A process to end, and how many of the other matching processes
    /// run under it (a browser's tabs, an Electron app's helpers).
    Kill(Process, usize),
    /// Keep the computer awake (`minutes`: for how long, `None` until
    /// turned off), or allow sleep again when it is on.
    Caffeine {
        on: bool,
        minutes: Option<u32>,
    },
}

impl Extra {
    pub fn icon(&self) -> &'static str {
        match self {
            Extra::Media { command, player } => command.icon(player.playing),
            Extra::Ssh(_) | Extra::SshTyped(_) => "network-server-symbolic",
            Extra::Kill(..) => "process-stop-symbolic",
            Extra::Caffeine { on: true, .. } => "weather-clear-night-symbolic",
            Extra::Caffeine { on: false, .. } => "display-brightness-symbolic",
        }
    }

    pub fn title(&self) -> String {
        match self {
            Extra::Media { command, player } => command.label(player.playing).to_string(),
            Extra::Ssh(host) => host.name.clone(),
            Extra::SshTyped(target) => format!("ssh {}", target),
            Extra::Kill(process, _) => process.name.clone(),
            Extra::Caffeine { on: true, .. } => "Allow Sleep Again".to_string(),
            Extra::Caffeine {
                on: false,
                minutes: Some(minutes),
            } => format!("Keep Awake for {}", describe_minutes(*minutes)),
            Extra::Caffeine { on: false, .. } => "Keep Awake".to_string(),
        }
    }

    pub fn subtitle(&self) -> String {
        match self {
            Extra::Media { player, .. } => player.describe(),
            Extra::Ssh(host) => match &host.source {
                HostSource::Config => "SSH · from ~/.ssh/config".to_string(),
                HostSource::KnownHosts => "SSH · a host you connected to before".to_string(),
            },
            Extra::SshTyped(_) => "Connect in a terminal".to_string(),
            Extra::Kill(process, 0) => {
                let command = if process.command.is_empty() {
                    process.name.as_str()
                } else {
                    process.command.as_str()
                };
                format!("PID {} · {}", process.pid, command)
            }
            Extra::Kill(process, 1) => {
                format!("PID {} · main process, 1 more runs under it", process.pid)
            }
            Extra::Kill(process, under) => format!(
                "PID {} · main process, {} more run under it",
                process.pid, under
            ),
            Extra::Caffeine { on: true, .. } => caffeine::status(),
            Extra::Caffeine { on: false, .. } => {
                "Caffeine: the screen stays on and the computer does not sleep".to_string()
            }
        }
    }

    /// The verb shown next to Enter in the footer.
    pub fn verb(&self) -> &'static str {
        match self {
            Extra::Media { command, player } => command.label(player.playing),
            Extra::Ssh(_) | Extra::SshTyped(_) => "Connect",
            Extra::Kill(..) => "End process",
            Extra::Caffeine { on: true, .. } => "Turn off",
            Extra::Caffeine { on: false, .. } => "Turn on",
        }
    }

    pub fn run(&self) -> Result<(), String> {
        match self {
            Extra::Media { command, player } => command.send(&player.bus_name),
            Extra::Ssh(host) => connect(&host.target()),
            Extra::SshTyped(target) => connect(target),
            Extra::Kill(process, _) => process.terminate(),
            Extra::Caffeine { on: true, .. } => {
                caffeine::release();
                Ok(())
            }
            Extra::Caffeine { on: false, minutes } => caffeine::hold(*minutes),
        }
    }
}

/// Whether Poppi is keeping the computer awake (the hold ends with the
/// process).
pub fn caffeine_on() -> bool {
    caffeine::is_on()
}

fn describe_minutes(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{} min", m),
        (h, 0) => format!("{} h", h),
        (h, m) => format!("{} h {} min", h, m),
    }
}

// ---------------------------------------------------------------------------
// Caffeine

/// `caffeine`, `caffeine 30m`, `awake 2h`: keep awake, optionally for a
/// while; when it is already on, offer to turn it off.
pub fn caffeine_results(query: &str) -> Vec<(Extra, bool)> {
    let lower = query.trim().to_lowercase();
    // "keep awake 2h" reads as "awake 2h"; "keep a" still finds it.
    let lower = match lower.strip_prefix("keep ") {
        Some(rest) if "awake".starts_with(rest.split(' ').next().unwrap_or("")) => rest.to_string(),
        _ => lower,
    };
    let (word, rest) = match lower.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim()),
        None => (lower.as_str(), ""),
    };
    const WORDS: [&str; 4] = ["caffeine", "coffee", "awake", "inhibit"];
    let named = if rest.is_empty() {
        word.chars().count() >= 3 && WORDS.iter().any(|w| w.starts_with(word))
    } else {
        WORDS.contains(&word)
    };
    if !named {
        return Vec::new();
    }
    let exact = WORDS.contains(&word);
    let minutes = parse_minutes(rest.trim_start_matches("for").trim());
    if !rest.is_empty() && minutes.is_none() {
        return Vec::new();
    }
    if caffeine::is_on() {
        vec![(
            Extra::Caffeine {
                on: true,
                minutes: None,
            },
            exact,
        )]
    } else {
        vec![(Extra::Caffeine { on: false, minutes }, exact)]
    }
}

/// `30m`, `30 min`, `2h`, `1.5h`, `90` (minutes).
fn parse_minutes(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let number: f64 = text[..split].parse().ok()?;
    let unit = text[split..].trim();
    let minutes = match unit {
        "" | "m" | "min" | "mins" | "minute" | "minutes" => number,
        "h" | "hr" | "hrs" | "hour" | "hours" => number * 60.0,
        _ => return None,
    };
    (1.0..=24.0 * 60.0)
        .contains(&minutes)
        .then(|| minutes.round() as u32)
}

mod caffeine {
    use super::*;
    use std::cell::RefCell;

    struct Held {
        /// Which service the cookie is from.
        gnome: bool,
        cookie: u32,
        since: glib::DateTime,
        until: Option<glib::DateTime>,
        timer: Option<glib::SourceId>,
    }

    thread_local! {
        static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
    }

    pub fn is_on() -> bool {
        HELD.with(|held| held.borrow().is_some())
    }

    pub fn status() -> String {
        HELD.with(|held| match &*held.borrow() {
            Some(Held {
                until: Some(until), ..
            }) => format!(
                "Keeping awake until {}",
                until
                    .format("%H:%M")
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            ),
            Some(Held { since, .. }) => format!(
                "Keeping awake since {}",
                since
                    .format("%H:%M")
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            ),
            None => String::new(),
        })
    }

    fn call(
        connection: &gio::DBusConnection,
        destination: &str,
        path: &str,
        interface: &str,
        method: &str,
        parameters: glib::Variant,
    ) -> Result<glib::Variant, glib::Error> {
        connection.call_sync(
            Some(destination),
            path,
            interface,
            method,
            Some(&parameters),
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
        )
    }

    /// Inhibit idle and suspend. The session releases it if the process
    /// exits, so it lasts as long as Poppi keeps running.
    pub fn hold(minutes: Option<u32>) -> Result<(), String> {
        release();
        let connection = session_bus().ok_or("Could not reach the session bus")?;
        const REASON: &str = "Caffeine (Poppi Launcher)";
        // GNOME: flags 4 (suspend) | 8 (idle).
        let gnome = call(
            &connection,
            "org.gnome.SessionManager",
            "/org/gnome/SessionManager",
            "org.gnome.SessionManager",
            "Inhibit",
            ("com.poppi.launcher", 0u32, REASON, 12u32).to_variant(),
        );
        let (gnome, reply) = match gnome {
            Ok(reply) => (true, reply),
            Err(_) => {
                let reply = call(
                    &connection,
                    "org.freedesktop.ScreenSaver",
                    "/org/freedesktop/ScreenSaver",
                    "org.freedesktop.ScreenSaver",
                    "Inhibit",
                    ("com.poppi.launcher", REASON).to_variant(),
                )
                .map_err(|e| format!("Could not keep the computer awake: {}", e.message()))?;
                (false, reply)
            }
        };
        let cookie = reply
            .get::<(u32,)>()
            .map(|(cookie,)| cookie)
            .ok_or("Unexpected reply from the session")?;
        let since = glib::DateTime::now_local().map_err(|e| e.to_string())?;
        let until = minutes.and_then(|m| since.add_minutes(m as i32).ok());
        let timer = minutes.map(|m| {
            glib::timeout_add_seconds_local_once(m * 60, || {
                HELD.with(|held| {
                    if let Some(held) = held.borrow_mut().as_mut() {
                        held.timer = None;
                    }
                });
                release();
            })
        });
        HELD.with(|held| {
            *held.borrow_mut() = Some(Held {
                gnome,
                cookie,
                since,
                until,
                timer,
            })
        });
        Ok(())
    }

    pub fn release() {
        let Some(held) = HELD.with(|held| held.borrow_mut().take()) else {
            return;
        };
        if let Some(timer) = held.timer {
            timer.remove();
        }
        let Some(connection) = session_bus() else {
            return;
        };
        let _ = if held.gnome {
            call(
                &connection,
                "org.gnome.SessionManager",
                "/org/gnome/SessionManager",
                "org.gnome.SessionManager",
                "Uninhibit",
                (held.cookie,).to_variant(),
            )
        } else {
            call(
                &connection,
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver",
                "UnInhibit",
                (held.cookie,).to_variant(),
            )
        };
    }
}

// ---------------------------------------------------------------------------
// Media players

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
    Stop,
}

impl MediaCommand {
    const ALL: [MediaCommand; 4] = [
        MediaCommand::PlayPause,
        MediaCommand::Next,
        MediaCommand::Previous,
        MediaCommand::Stop,
    ];

    fn keywords(self) -> &'static [&'static str] {
        match self {
            MediaCommand::PlayPause => &["play", "pause", "resume", "music", "media"],
            MediaCommand::Next => &["next", "next track", "next song", "skip"],
            MediaCommand::Previous => &["previous", "prev", "previous track", "previous song"],
            MediaCommand::Stop => &["stop music", "stop playback"],
        }
    }

    fn label(self, playing: bool) -> &'static str {
        match self {
            MediaCommand::PlayPause if playing => "Pause",
            MediaCommand::PlayPause => "Play",
            MediaCommand::Next => "Next Track",
            MediaCommand::Previous => "Previous Track",
            MediaCommand::Stop => "Stop",
        }
    }

    fn icon(self, playing: bool) -> &'static str {
        match self {
            MediaCommand::PlayPause if playing => "media-playback-pause-symbolic",
            MediaCommand::PlayPause => "media-playback-start-symbolic",
            MediaCommand::Next => "media-skip-forward-symbolic",
            MediaCommand::Previous => "media-skip-backward-symbolic",
            MediaCommand::Stop => "media-playback-stop-symbolic",
        }
    }

    fn method(self) -> &'static str {
        match self {
            MediaCommand::PlayPause => "PlayPause",
            MediaCommand::Next => "Next",
            MediaCommand::Previous => "Previous",
            MediaCommand::Stop => "Stop",
        }
    }

    fn send(self, bus_name: &str) -> Result<(), String> {
        let connection = session_bus().ok_or("Could not reach the session bus")?;
        connection
            .call_sync(
                Some(bus_name),
                MPRIS_PATH,
                MPRIS_PLAYER,
                self.method(),
                None,
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                1000,
                gio::Cancellable::NONE,
            )
            .map(|_| ())
            .map_err(|e| format!("The player did not respond: {}", e.message()))
    }

    /// Commands whose keywords the query starts (best first).
    fn matching(query: &str) -> Vec<MediaCommand> {
        let query = query.trim().to_lowercase();
        if query.chars().count() < 3 {
            return Vec::new();
        }
        let mut found: Vec<(MediaCommand, i64)> = MediaCommand::ALL
            .into_iter()
            .filter_map(|command| {
                command
                    .keywords()
                    .iter()
                    .filter_map(|keyword| Matcher::strict(&query, keyword))
                    .max()
                    .filter(|score| *score >= 850)
                    .map(|score| (command, score))
            })
            .collect();
        found.sort_by_key(|item| std::cmp::Reverse(item.1));
        found.into_iter().map(|(command, _)| command).collect()
    }
}

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_PLAYER: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    bus_name: String,
    /// The player's own name, e.g. "Spotify".
    identity: String,
    playing: bool,
    title: String,
    artist: String,
}

impl Player {
    fn describe(&self) -> String {
        match (self.title.is_empty(), self.artist.is_empty()) {
            (false, false) => format!("{} — {} · {}", self.title, self.artist, self.identity),
            (false, true) => format!("{} · {}", self.title, self.identity),
            _ => self.identity.clone(),
        }
    }
}

fn session_bus() -> Option<gio::DBusConnection> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()
}

fn get_property(
    connection: &gio::DBusConnection,
    bus_name: &str,
    interface: &str,
    property: &str,
) -> Option<glib::Variant> {
    let reply = connection
        .call_sync(
            Some(bus_name),
            MPRIS_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(interface, property).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            300,
            gio::Cancellable::NONE,
        )
        .ok()?;
    // The reply is (v); unwrap the variant inside.
    reply.child_value(0).as_variant()
}

/// The player to control: one that is playing, else the first one found.
/// `playerctld`, a proxy for other players, is only used on its own.
fn active_player() -> Option<Player> {
    let connection = session_bus()?;
    let names = connection
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ListNames",
            None,
            None,
            gio::DBusCallFlags::NONE,
            300,
            gio::Cancellable::NONE,
        )
        .ok()?
        .get::<(Vec<String>,)>()?
        .0;
    let mut players: Vec<String> = names
        .into_iter()
        .filter(|name| name.starts_with(MPRIS_PREFIX))
        .collect();
    if players.len() > 1 {
        players.retain(|name| !name.ends_with(".playerctld"));
    }
    let mut first: Option<Player> = None;
    for bus_name in players {
        // A player that does not answer is skipped rather than asked again
        // for each property, which would hold up typing.
        let Some(status) = get_property(&connection, &bus_name, MPRIS_PLAYER, "PlaybackStatus")
            .and_then(|v| v.get::<String>())
        else {
            continue;
        };
        let identity = get_property(&connection, &bus_name, "org.mpris.MediaPlayer2", "Identity")
            .and_then(|v| v.get::<String>())
            .unwrap_or_else(|| {
                bus_name
                    .trim_start_matches(MPRIS_PREFIX)
                    .split('.')
                    .next()
                    .unwrap_or("Player")
                    .to_string()
            });
        let metadata = get_property(&connection, &bus_name, MPRIS_PLAYER, "Metadata")
            .map(|m| glib::VariantDict::new(Some(&m)));
        let lookup = |key: &str| -> Option<glib::Variant> {
            metadata.as_ref().and_then(|m| m.lookup_value(key, None))
        };
        let title = lookup("xesam:title")
            .and_then(|v| v.get::<String>())
            .unwrap_or_default();
        let artist = lookup("xesam:artist")
            .and_then(|v| v.get::<Vec<String>>())
            .map(|artists| artists.join(", "))
            .unwrap_or_default();
        let player = Player {
            bus_name,
            identity,
            playing: status == "Playing",
            title,
            artist,
        };
        if player.playing {
            return Some(player);
        }
        first.get_or_insert(player);
    }
    first
}

/// Media controls for a query like "pause" or "next", if a player is
/// running, with whether the query is one of the command's words exactly.
/// Nothing is looked up unless the query names a command.
pub fn media_results(query: &str) -> Vec<(Extra, bool)> {
    let commands = MediaCommand::matching(query);
    if commands.is_empty() {
        return Vec::new();
    }
    let Some(player) = active_player() else {
        return Vec::new();
    };
    let typed = query.trim().to_lowercase();
    commands
        .into_iter()
        .map(|command| {
            let exact = command.keywords().contains(&typed.as_str());
            let extra = Extra::Media {
                command,
                player: player.clone(),
            };
            (extra, exact)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// SSH

#[derive(Debug, Clone, PartialEq)]
pub enum HostSource {
    Config,
    KnownHosts,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SshHost {
    pub name: String,
    pub port: Option<u16>,
    pub source: HostSource,
}

impl SshHost {
    /// What to pass to ssh.
    fn target(&self) -> String {
        match self.port {
            Some(port) => format!("ssh://{}:{}", self.name, port),
            None => self.name.clone(),
        }
    }
}

/// `Host` names from an ssh config, without patterns.
fn config_hosts(text: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((keyword, rest)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        if !keyword.eq_ignore_ascii_case("host") {
            continue;
        }
        for name in rest.split_whitespace() {
            let name = name.trim_matches('"');
            if !name.is_empty()
                && !name.contains(['*', '?', '!'])
                && !hosts.iter().any(|h| h == name)
            {
                hosts.push(name.to_string());
            }
        }
    }
    hosts
}

/// Host names from a known_hosts file; hashed entries cannot be read.
fn known_hosts(text: &str) -> Vec<(String, Option<u16>)> {
    let mut hosts: Vec<(String, Option<u16>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with('|')
            || line.starts_with('@')
        {
            continue;
        }
        let Some(field) = line.split_whitespace().next() else {
            continue;
        };
        for entry in field.split(',') {
            let host = match entry.strip_prefix('[').and_then(|e| e.split_once("]:")) {
                Some((name, port)) => match port.parse::<u16>() {
                    Ok(port) => (name.to_string(), Some(port)),
                    Err(_) => continue,
                },
                None => (entry.to_string(), None),
            };
            if !host.0.is_empty() && !host.0.contains(['*', '?']) && !hosts.contains(&host) {
                hosts.push(host);
            }
        }
    }
    hosts
}

fn all_hosts(ssh_dir: &Path) -> Vec<SshHost> {
    let read = |name: &str| std::fs::read_to_string(ssh_dir.join(name)).unwrap_or_default();
    let mut hosts: Vec<SshHost> = config_hosts(&read("config"))
        .into_iter()
        .map(|name| SshHost {
            name,
            port: None,
            source: HostSource::Config,
        })
        .collect();
    for (name, port) in known_hosts(&read("known_hosts")) {
        // Addresses are rarely what anyone types; keep the names.
        let is_address = name.parse::<std::net::IpAddr>().is_ok();
        if is_address || hosts.iter().any(|h| h.name == name && h.port == port) {
            continue;
        }
        hosts.push(SshHost {
            name,
            port,
            source: HostSource::KnownHosts,
        });
    }
    hosts
}

/// Hosts for `ssh <filter>`: configured ones first, then known ones; a
/// typed `user@host` that is not listed can be connected to as well.
pub fn ssh_results(filter: &str, limit: usize) -> Vec<Extra> {
    let filter = filter.trim();
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let hosts = all_hosts(&home.join(".ssh"));
    let mut found: Vec<(i64, usize, SshHost)> = hosts
        .into_iter()
        .enumerate()
        .filter_map(|(order, host)| {
            if filter.is_empty() {
                return Some((0, order, host));
            }
            // "user@host" filters by the host part.
            let wanted = filter.rsplit('@').next().unwrap_or(filter);
            Matcher::strict(wanted, &host.name).map(|score| (score, order, host))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut items: Vec<Extra> = found
        .into_iter()
        .take(limit)
        .map(|(_, _, host)| Extra::Ssh(host))
        .collect();
    let exact = items
        .iter()
        .any(|item| matches!(item, Extra::Ssh(host) if host.name == filter));
    let plausible = !filter.is_empty()
        && !filter.starts_with('-')
        && !filter.contains(char::is_whitespace)
        && filter
            .chars()
            .all(|c| c.is_alphanumeric() || "@.-_:[]".contains(c));
    if plausible && !exact {
        let typed = Extra::SshTyped(filter.to_string());
        if items.is_empty() {
            items.push(typed);
        } else {
            items.insert(1.min(items.len()), typed);
        }
    }
    items
}

/// Open a terminal running ssh; it stays open only if ssh fails, so the
/// error can be read.
fn connect(target: &str) -> Result<(), String> {
    let command = format!(
        "ssh {} || {{ echo; echo 'Press Enter to close...'; read _; }}",
        utils::shell_quote(target)
    );
    crate::terminal::Terminal::run_in_terminal(&command)
}

// ---------------------------------------------------------------------------
// Processes

#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub command: String,
    parent: u32,
}

impl Process {
    /// Ask the process to exit (SIGTERM), as `kill` does.
    fn terminate(&self) -> Result<(), String> {
        let status = Command::new("kill")
            .arg("--")
            .arg(self.pid.to_string())
            .status()
            .map_err(|e| format!("Could not run kill: {}", e))?;
        // The next `kill` search reads the list again, without this one.
        recent_processes_slot().take();
        if status.success() {
            Ok(())
        } else {
            Err(format!("Could not end {} ({})", self.name, self.pid))
        }
    }
}

/// The running processes of an app, given the lowercase names it runs
/// under (its executable, window class): only the first of each tree, as
/// ending that ends the rest, as quitting the app would.
pub fn app_processes(names: &[String]) -> Vec<Process> {
    if names.is_empty() {
        return Vec::new();
    }
    matching_roots(own_processes(), names)
}

fn matching_roots(processes: Vec<Process>, names: &[String]) -> Vec<Process> {
    // /proc/PID/comm holds at most 15 bytes of the name.
    let matches = |process: &Process| {
        let comm = process.name.to_lowercase();
        let program = process
            .command
            .split(' ')
            .next()
            .and_then(|first| first.rsplit('/').next())
            .unwrap_or("")
            .to_lowercase();
        names.iter().any(|name| {
            *name == program
                || *name == comm
                || (comm.len() == 15 && name.len() > 15 && name.starts_with(&comm))
        })
    };
    let matched: Vec<Process> = processes.into_iter().filter(|p| matches(p)).collect();
    let pids: std::collections::HashSet<u32> = matched.iter().map(|p| p.pid).collect();
    matched
        .into_iter()
        .filter(|p| !pids.contains(&p.parent))
        .collect()
}

/// End every process given (SIGTERM).
pub fn terminate_all(processes: &[Process]) -> Result<(), String> {
    let mut failed = Vec::new();
    for process in processes {
        if process.terminate().is_err() {
            failed.push(process.pid.to_string());
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("Could not end process {}", failed.join(", ")))
    }
}

fn own_uid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    uid_of(&status)
}

fn uid_of(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|uid| uid.parse().ok())
}

/// The last reading of `own_processes`, and when it was taken.
static RECENT_PROCESSES: std::sync::Mutex<Option<(std::time::Instant, Vec<Process>)>> =
    std::sync::Mutex::new(None);

fn recent_processes_slot(
) -> std::sync::MutexGuard<'static, Option<(std::time::Instant, Vec<Process>)>> {
    RECENT_PROCESSES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `own_processes`, read again only when the last reading is two seconds
/// old: typing `kill zen` reads /proc (10 ms with 600 processes) once,
/// not for every letter.
fn recent_processes() -> Vec<Process> {
    let mut last = recent_processes_slot();
    match &*last {
        Some((when, processes)) if when.elapsed() < std::time::Duration::from_secs(2) => {
            processes.clone()
        }
        _ => {
            let processes = own_processes();
            *last = Some((std::time::Instant::now(), processes.clone()));
            processes
        }
    }
}

/// Read the process list on a worker thread while "kill" is being typed,
/// so its first results need not wait for /proc.
pub fn prefetch_processes() {
    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if RUNNING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("poppi-processes".into())
        .spawn(|| {
            let fresh = recent_processes_slot()
                .as_ref()
                .is_some_and(|(when, _)| when.elapsed() < std::time::Duration::from_millis(1500));
            if !fresh {
                let processes = own_processes();
                *recent_processes_slot() = Some((std::time::Instant::now(), processes));
            }
            RUNNING.store(false, std::sync::atomic::Ordering::Release);
        });
    if spawned.is_err() {
        RUNNING.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// The current user's processes, without this one.
fn own_processes() -> Vec<Process> {
    let Some(uid) = own_uid() else {
        return Vec::new();
    };
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut processes = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == me {
            continue;
        }
        let dir = entry.path();
        let Ok(status) = std::fs::read_to_string(dir.join("status")) else {
            continue;
        };
        if uid_of(&status) != Some(uid) {
            continue;
        }
        let Ok(cmdline) = std::fs::read(dir.join("cmdline")) else {
            continue;
        };
        // Kernel threads have no command line.
        if cmdline.is_empty() {
            continue;
        }
        // The same as /proc/PID/comm, without reading another file.
        let name = status
            .lines()
            .find_map(|line| line.strip_prefix("Name:"))
            .map(|n| n.trim().to_string())
            .unwrap_or_default();
        let command: String = String::from_utf8_lossy(&cmdline)
            .split('\0')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let parent = status
            .lines()
            .find_map(|line| line.strip_prefix("PPid:"))
            .and_then(|rest| rest.trim().parse().ok())
            .unwrap_or(0);
        processes.push(Process {
            pid,
            name,
            command,
            parent,
        });
    }
    processes
}

/// Processes for `kill <filter>`: by name, or by PID when a number is typed.
pub fn kill_results(filter: &str, limit: usize) -> Vec<Extra> {
    let filter = filter.trim();
    if filter.is_empty() {
        return Vec::new();
    }
    let by_pid = filter.parse::<u32>().ok();
    let mut found: Vec<(i64, Process)> = recent_processes()
        .into_iter()
        .filter_map(|process| {
            if by_pid == Some(process.pid) {
                return Some((2000, process));
            }
            let executable = process
                .command
                .split_whitespace()
                .next()
                .and_then(|path| path.rsplit('/').next())
                .unwrap_or("")
                .to_string();
            [process.name.as_str(), executable.as_str()]
                .into_iter()
                .filter_map(|name| Matcher::strict(filter, name))
                .max()
                .map(|score| (score, process))
        })
        .collect();
    let under = processes_under(&found.iter().map(|(_, p)| p).collect::<Vec<_>>());
    // The main process of an app first (`kill zen` should end the browser,
    // not one of its tabs), then the best match; among equals, the newest.
    found.sort_by(|a, b| {
        let main = |p: &Process| under.get(&p.pid).copied().unwrap_or(0) > 0;
        main(&b.1)
            .cmp(&main(&a.1))
            .then(b.0.cmp(&a.0))
            .then(b.1.pid.cmp(&a.1.pid))
    });
    found
        .into_iter()
        .take(limit)
        .map(|(_, process)| {
            let count = under.get(&process.pid).copied().unwrap_or(0);
            Extra::Kill(process, count)
        })
        .collect()
}

/// For each of `processes` that is not under another one of them, how
/// many of the others run under it (children, grandchildren…).
fn processes_under(processes: &[&Process]) -> std::collections::HashMap<u32, usize> {
    let parent: std::collections::HashMap<u32, u32> =
        processes.iter().map(|p| (p.pid, p.parent)).collect();
    let mut under = std::collections::HashMap::new();
    for process in processes {
        let mut top = process.pid;
        // Bounded: a pid cycle is impossible, but a list is cheap to guard.
        for _ in 0..processes.len() {
            match parent.get(&top) {
                Some(&up) if parent.contains_key(&up) => top = up,
                _ => break,
            }
        }
        if top != process.pid {
            *under.entry(top).or_insert(0) += 1;
        }
    }
    under
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_found_by_program_or_name_and_only_its_first_process() {
        let process = |pid, parent, name: &str, command: &str| Process {
            pid,
            name: name.to_string(),
            command: command.to_string(),
            parent,
        };
        let running = vec![
            process(10, 1, "zen", "/app/zen/zen --name zen"),
            process(11, 10, "zen", "/app/zen/zen -contentproc"),
            process(12, 11, "Isolated Web Co", "/app/zen/zen -contentproc tab"),
            process(20, 1, "bash", "bash"),
            process(30, 1, "Discord", "/app/discord/Discord"),
            process(40, 1, "gnome-text-edit", "gnome-text-editor"),
        ];
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let zen = matching_roots(running.clone(), &names(&["app.zen_browser.zen", "zen"]));
        assert_eq!(zen.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![10]);
        let discord = matching_roots(running.clone(), &names(&["discord"]));
        assert_eq!(discord.len(), 1);
        // The 15-byte comm of a longer name.
        let editor = matching_roots(running.clone(), &names(&["gnome-text-editor-x"]));
        assert_eq!(editor.len(), 1);
        assert!(matching_roots(running.clone(), &names(&["firefox"])).is_empty());

        // `kill zen`: the browser itself first, with its count.
        let zen: Vec<&Process> = running.iter().filter(|p| p.pid < 20).collect();
        let under = processes_under(&zen);
        assert_eq!(under.get(&10), Some(&2));
        assert_eq!(under.get(&11), None);
    }

    #[test]
    fn media_commands_are_found_by_their_words() {
        assert_eq!(
            MediaCommand::matching("pause"),
            vec![MediaCommand::PlayPause]
        );
        assert_eq!(MediaCommand::matching("next"), vec![MediaCommand::Next]);
        assert_eq!(MediaCommand::matching("prev"), vec![MediaCommand::Previous]);
        assert!(MediaCommand::matching("pl").is_empty());
        assert!(MediaCommand::matching("firefox").is_empty());
        assert_eq!(MediaCommand::matching("stop mu"), vec![MediaCommand::Stop]);
    }

    #[test]
    fn caffeine_is_found_with_an_optional_duration() {
        let found = caffeine_results;
        assert_eq!(
            found("caffeine"),
            vec![(
                Extra::Caffeine {
                    on: false,
                    minutes: None
                },
                true
            )]
        );
        assert_eq!(
            found("caf"),
            vec![(
                Extra::Caffeine {
                    on: false,
                    minutes: None
                },
                false
            )]
        );
        assert_eq!(
            found("awake 2h"),
            vec![(
                Extra::Caffeine {
                    on: false,
                    minutes: Some(120)
                },
                true
            )]
        );
        assert_eq!(
            found("caffeine for 45 min"),
            vec![(
                Extra::Caffeine {
                    on: false,
                    minutes: Some(45)
                },
                true
            )]
        );
        assert!(found("caffeine latte").is_empty());
        assert_eq!(
            found("keep awake 2h"),
            vec![(
                Extra::Caffeine {
                    on: false,
                    minutes: Some(120)
                },
                true
            )]
        );
        assert!(found("ca").is_empty());
        assert!(found("calculator").is_empty());
        assert_eq!(parse_minutes("1.5h"), Some(90));
        assert_eq!(parse_minutes("0"), None);
        assert_eq!(describe_minutes(90), "1 h 30 min");
    }

    /// Talks to the real session: `cargo test -- --ignored caffeine_live`.
    #[test]
    #[ignore]
    fn caffeine_live() {
        let inhibited = || {
            session_bus()
                .unwrap()
                .call_sync(
                    Some("org.gnome.SessionManager"),
                    "/org/gnome/SessionManager",
                    "org.gnome.SessionManager",
                    "IsInhibited",
                    Some(&(8u32,).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    2000,
                    gio::Cancellable::NONE,
                )
                .unwrap()
                .get::<(bool,)>()
                .unwrap()
                .0
        };
        let before = inhibited();
        caffeine::hold(Some(1)).unwrap();
        assert!(caffeine::is_on());
        assert!(inhibited());
        println!("{}", caffeine::status());
        caffeine::release();
        assert!(!caffeine::is_on());
        assert_eq!(inhibited(), before);
    }

    #[test]
    fn ssh_config_hosts_skip_patterns() {
        let config = "Host *\n  ServerAlias 30\nHost pi pi-lan\n  HostName 10.0.0.2\nhost=\"box\"\nHost !bad *.example.com\nMatch host x\n";
        assert_eq!(config_hosts(config), vec!["pi", "pi-lan", "box"]);
    }

    #[test]
    fn known_hosts_are_read_with_ports() {
        let text = "github.com,140.82.121.4 ssh-ed25519 AAAA\n[pi.local]:2222 ssh-ed25519 AAAA\n|1|hashed= ssh-rsa AAAA\n# comment\n@revoked x ssh-rsa A\n";
        assert_eq!(
            known_hosts(text),
            vec![
                ("github.com".to_string(), None),
                ("140.82.121.4".to_string(), None),
                ("pi.local".to_string(), Some(2222)),
            ]
        );
        let host = SshHost {
            name: "pi.local".into(),
            port: Some(2222),
            source: HostSource::KnownHosts,
        };
        assert_eq!(host.target(), "ssh://pi.local:2222");
    }

    /// How long listing your processes takes:
    /// `cargo test --release -- --ignored --nocapture time_process_list`
    #[test]
    #[ignore]
    fn time_process_list() {
        for _ in 0..3 {
            let started = std::time::Instant::now();
            let count = own_processes().len();
            println!("{} processes in {:?}", count, started.elapsed());
        }
    }

    #[test]
    fn processes_are_found_by_name_and_pid() {
        let me = std::process::id();
        // This process is never offered, so look for its parent instead.
        let found = kill_results("cargo", 50);
        assert!(found
            .iter()
            .all(|item| matches!(item, Extra::Kill(p, _) if p.pid != me)));
        assert!(kill_results("", 10).is_empty());
        assert_eq!(
            uid_of("Name:\tx\nUid:\t1000\t1000\t1000\t1000\n"),
            Some(1000)
        );
    }
}
