mod actions;
mod ai;
mod albert;
mod alias;
mod app_launcher;
mod calculator;
mod clipboard;
mod config;
mod context;
mod conversions;
mod desktop;
mod emoji_picker;
mod extras;
mod files;
mod history;
mod markdown;
mod matching;
mod model_editor;
mod paste;
mod query;
mod reminders;
mod rewrite;
mod rows;
mod screen;
mod scripts;
mod search;
mod settings;
mod setup;
mod shortcut;
mod state;
mod style;
mod system;
mod terminal;
mod ui;
mod units;
mod usage;
mod utils;
mod voice;
mod wake;
mod weburl;
mod window_switcher;

use config::Config;
use gtk::prelude::*;
use gtk::{gio, glib, Application};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const APP_ID: &str = "com.poppi.launcher";

/// When the process started, for `POPPI_TRACE` timings.
pub fn started() -> std::time::Instant {
    static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *STARTED.get_or_init(std::time::Instant::now)
}

const HELP: &str = "\
Poppi Launcher

Usage: poppi_launcher [OPTION]

With no option, shows the launcher, or toggles it if it is already running.

Options:
  --daemon       Start in the background without opening the window
  --settings     Open the settings window
  --setup        Open the setup (AI service, shortcut, voice)
  --quit         Stop the instance running in the background
  -V, --version  Print the version
  -h, --help     Print this help";

/// What the command line asks for.
#[derive(Clone, Copy, PartialEq)]
enum Command {
    /// Show the launcher, or hide it when it is showing.
    Toggle,
    Daemon,
    Settings,
    Setup,
    Quit,
}

impl Command {
    /// The action a running instance exports for this command.
    fn action(self) -> Option<&'static str> {
        match self {
            Command::Settings => Some("settings"),
            Command::Setup => Some("setup"),
            Command::Quit => Some("quit"),
            Command::Toggle | Command::Daemon => None,
        }
    }
}

/// Run `action` in the instance already running, over D-Bus, without
/// becoming an application ourselves. `Ok(false)` when none is running.
fn activate_remote_action(action: &str) -> Result<bool, String> {
    let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| format!("Could not reach the session bus: {}", e))?;
    let object_path = format!("/{}", APP_ID.replace('.', "/"));
    let parameters = (
        action,
        Vec::<glib::Variant>::new(),
        std::collections::HashMap::<String, glib::Variant>::new(),
    )
        .to_variant();
    match connection.call_sync(
        Some(APP_ID),
        &object_path,
        "org.gtk.Actions",
        "Activate",
        Some(&parameters),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        2000,
        gio::Cancellable::NONE,
    ) {
        Ok(_) => Ok(true),
        Err(e)
            if e.matches(gio::DBusError::ServiceUnknown)
                || e.matches(gio::DBusError::NameHasNoOwner) =>
        {
            Ok(false)
        }
        Err(e) => Err(e.to_string()),
    }
}

/// True when another process already owns the application's bus name.
fn instance_running() -> bool {
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    connection
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&(APP_ID,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
        )
        .ok()
        .and_then(|reply| reply.get::<(bool,)>())
        .is_some_and(|(owned,)| owned)
}

/// Reload the config whenever its file changes on disk, so hand edits apply
/// without a restart. A file that does not parse is ignored (and reported).
fn watch_config(config: &Rc<RefCell<Config>>) -> Option<gio::FileMonitor> {
    let file = gio::File::for_path(Config::config_path());
    let monitor = file
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .ok()?;
    let config = config.clone();
    monitor.connect_changed(move |_, _, _, event| {
        use gio::FileMonitorEvent::{ChangesDoneHint, Created, Renamed};
        if !matches!(event, ChangesDoneHint | Created | Renamed) {
            return;
        }
        match Config::load_existing() {
            Ok(loaded) => {
                // Our own saves arrive here too; they change nothing.
                if *config.borrow() != loaded {
                    *config.borrow_mut() = loaded;
                    style::apply(&config.borrow());
                    ui::config_changed();
                }
            }
            Err(error) => eprintln!("{}", error),
        }
    });
    Some(monitor)
}

fn main() -> glib::ExitCode {
    started();
    utils::limit_malloc_arenas();
    // GTK's software renderer: for a small window it draws as fast as the
    // GPU ones, starts about 100 ms sooner and keeps ~40 MB less resident
    // all day. GSK_RENDERER still chooses another.
    utils::use_software_renderer();
    utils::complete_path();
    let command = match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("poppi_launcher {}", env!("CARGO_PKG_VERSION"));
            return glib::ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            println!("{}", HELP);
            return glib::ExitCode::SUCCESS;
        }
        Some("--quit") => Command::Quit,
        Some("--daemon") => Command::Daemon,
        Some("--settings") => Command::Settings,
        Some("--setup") => Command::Setup,
        Some(other) => {
            eprintln!("Unknown option: {}\n\n{}", other, HELP);
            return glib::ExitCode::FAILURE;
        }
        None => Command::Toggle,
    };
    let daemon = command == Command::Daemon;

    // Only one copy runs in the background.
    if daemon && instance_running() {
        return glib::ExitCode::SUCCESS;
    }

    // Settings, setup and quit go to a running instance if there is one.
    if let Some(action) = command.action() {
        match activate_remote_action(action) {
            Ok(true) => return glib::ExitCode::SUCCESS,
            Ok(false) if command == Command::Quit => {
                println!("Poppi Launcher is not running.");
                return glib::ExitCode::SUCCESS;
            }
            Ok(false) => {}
            Err(error) => {
                eprintln!("{}", error);
                return glib::ExitCode::FAILURE;
            }
        }
    }

    // No config file yet: the first time Poppi is opened, show the setup.
    let first_run = Cell::new(!Config::config_path().exists());
    let (config, config_error) = Config::load();
    if let Some(error) = &config_error {
        eprintln!("{}", error);
    }
    let config = Rc::new(RefCell::new(config));

    // Single instance: a second `poppi_launcher` process forwards its
    // activation to the running one and exits, which toggles the window.
    let app = Application::builder().application_id(APP_ID).build();

    let startup_config = config.clone();
    app.connect_startup(move |app| {
        style::apply(&startup_config.borrow());

        let quit = gio::SimpleAction::new("quit", None);
        let app_for_quit = app.clone();
        quit.connect_activate(move |_, _| app_for_quit.quit());
        app.add_action(&quit);
        // `--settings` and `--setup` from a second process.
        let settings = gio::SimpleAction::new("settings", None);
        let (app_for_settings, config_for_settings) = (app.clone(), startup_config.clone());
        settings.connect_activate(move |_, _| {
            settings::SettingsWindow::open(&app_for_settings, config_for_settings.clone());
        });
        app.add_action(&settings);
        let setup_action = gio::SimpleAction::new("setup", None);
        let (app_for_setup, config_for_setup) = (app.clone(), startup_config.clone());
        setup_action.connect_activate(move |_, _| {
            setup::open(&app_for_setup, config_for_setup.clone());
        });
        app.add_action(&setup_action);

        // Follow the desktop when it switches between light and dark.
        let config_for_scheme = startup_config.clone();
        style::watch_system_scheme(move || {
            style::apply(&config_for_scheme.borrow());
            ui::config_changed();
        });

        // The monitor has to stay alive for as long as the application.
        if let Some(monitor) = watch_config(&startup_config) {
            std::mem::forget(monitor);
        }
        if daemon {
            std::mem::forget(app.hold());
        }
    });

    // What the first activation does in a newly started instance; later
    // ones (forwarded from other processes) toggle the launcher.
    let initial = Cell::new(Some(command));
    app.connect_activate(move |app| {
        let first = initial.take();
        if first == Some(Command::Daemon) {
            ui::warm_up(app, &config, config_error.as_deref());
        } else if first == Some(Command::Settings) {
            settings::SettingsWindow::open(app, config.clone());
        } else if first == Some(Command::Setup) || first_run.replace(false) {
            setup::open(app, config.clone());
        } else {
            ui::activate(app, &config, config_error.as_deref());
        }
    });

    // Registering emits `startup` in the primary instance, so it has to
    // come after the handlers above are connected.
    if daemon {
        if let Err(e) = app.register(gio::Cancellable::NONE) {
            eprintln!("Could not reach the session bus: {}", e);
            return glib::ExitCode::FAILURE;
        }
        if app.is_remote() {
            return glib::ExitCode::SUCCESS;
        }
    }

    // Arguments were handled above; GApplication gets none.
    let code = app.run_with_args::<&str>(&[]);
    if utils::RESTART_BY_SERVICE.load(std::sync::atomic::Ordering::Relaxed) {
        // EX_TEMPFAIL: a failure to systemd, which then starts the
        // updated binary.
        return glib::ExitCode::from(75);
    }
    code
}
