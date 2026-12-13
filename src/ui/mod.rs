//! The launcher window.
//!
//! - `mod.rs`: widgets, showing and hiding, turning state into rows
//! - `keys.rs`: keyboard handling
//! - `activate.rs`: running the selected result
//! - `chat.rs`: the conversation with an AI model

mod activate;
mod chat;
mod dictation;
mod height;
mod keys;
#[cfg(feature = "ui-test")]
mod smoke;

use crate::ai::{self, providers};
use crate::app_launcher::AppLauncher;
use crate::config::{Config, FilesConfig};
use crate::files;
use crate::rows::{self, HintSlot, RowContext, RowSlot, TranscriptView};
use crate::scripts::{self, Script, ScriptCatalog};
use crate::state::{
    LauncherState, Mode, ResultItem, WindowList, EMOJI_COLUMNS, EMOJI_VISIBLE_ROWS, RESULT_LIMIT,
};
use crate::style;
use crate::units::Rates;
use crate::usage;
use crate::window_switcher;
use gtk::prelude::*;
use gtk::{gio, glib};
use gtk::{
    Application, Box as GtkBox, Button, Entry, EventControllerKey, Grid, Image, Label, ListBox,
    ScrolledWindow, Window,
};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Transparent space around the card where its shadow is drawn.
/// Keep in sync with `.launcher-box` in style.css.
const CARD_MARGIN_SIDE: i32 = 32;
/// Padding inside the result list. Keep in sync with `list` in style.css.
const LIST_PADDING: i32 = 6;
/// The window starts taller than its content (the rest is transparent) so the
/// compositor, which centres new windows, leaves room for results below the
/// search bar. Height of the search bar, footer and card margins; each
/// visible result row adds about `PLACEMENT_ROW_HEIGHT`.
const PLACEMENT_BASE_HEIGHT: i32 = 170;
const PLACEMENT_ROW_HEIGHT: i32 = 58;
/// Frames drawn at the placement height before shrinking to the content.
const PLACEMENT_FRAMES: u32 = 3;
const INITIAL_HEIGHT: i32 = 520;
const EMOJI_SPACING: i32 = 6;
const EMOJI_MARGIN: i32 = 10;
/// Tallest the conversation gets before it scrolls.
const CHAT_MAX_HEIGHT: i32 = 400;
/// Gap between the top of the screen and the launcher as a layer surface,
/// as a fraction of the monitor height.
#[cfg(feature = "layer-shell")]
const LAYER_TOP_FRACTION: f64 = 0.2;

/// On compositors with wlr layer-shell (Sway, Hyprland, Niri, KDE) show the
/// launcher as an overlay; as a plain window it would be tiled like any app.
/// GNOME has no layer-shell, so there the window stays as it is.
#[cfg(feature = "layer-shell")]
fn init_layer_shell(window: &Window) {
    use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
    if !gtk4_layer_shell::is_supported() {
        return;
    }
    window.init_layer_shell();
    window.set_namespace(Some("poppi-launcher"));
    window.set_layer(Layer::Overlay);
    // Takes the keyboard while open; Escape or running a result dismisses it.
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    // Anchored to the top only: centered horizontally, and the search bar
    // stays put while the result list grows and shrinks below it.
    window.set_anchor(Edge::Top, true);
    let monitor_height = WidgetExt::display(window)
        .monitors()
        .item(0)
        .and_downcast::<gtk::gdk::Monitor>()
        .map(|monitor| monitor.geometry().height())
        .unwrap_or(1080);
    window.set_margin(
        Edge::Top,
        (monitor_height as f64 * LAYER_TOP_FRACTION) as i32,
    );
}

const REMINDER_CHECK_SECONDS: u32 = 10;
/// Result rows created ahead of the first search.
const PREBUILT_ROWS: usize = 12;

/// Result rows built when the results change, for `max_rows` visible ones:
/// two more than fit. Laying out all 50 possible rows on every keystroke
/// took most of the time between a key and its frame; the rest are built as
/// the selection or scrolling gets near them.
fn rows_ahead(max_rows: usize) -> usize {
    max_rows.max(1) + 2
}

/// How long typing a new folder may wait for its listing before showing
/// "Reading folder…" and finishing in the background.
const DIR_LIST_WAIT: Duration = Duration::from_millis(25);
/// Password managers (KeePassXC, KDE apps) mark copied secrets with this.
const PASSWORD_HINT_MIME: &str = "x-kde-passwordManagerHint";
const EMPTY_TIPS: &str = "f files  ·  sw windows  ·  : emoji  ·  clip clipboard  ·  ? ask AI";

/// `POPPI_TRACE=1` logs how long each keystroke takes to stderr.
fn trace_enabled() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("POPPI_TRACE").is_some_and(|v| v != "0"))
}

thread_local! {
    static LAUNCHER: RefCell<Option<Rc<Launcher>>> = const { RefCell::new(None) };
    /// With POPPI_TRACE: when the results last started to change.
    static TYPED_AT: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

struct Launcher {
    app: Application,
    window: Window,
    entry: Entry,
    mode_chip: Label,
    mic_button: Button,
    divider: GtkBox,
    list_box: ListBox,
    emoji_grid: Grid,
    results_container: GtkBox,
    scrolled: ScrolledWindow,
    footer: GtkBox,
    footer_status: Label,
    footer_keys: GtkBox,
    config: Rc<RefCell<Config>>,
    state: RefCell<LauncherState>,
    _app_monitor: gio::AppInfoMonitor,
    apps_reloading: Cell<bool>,
    _scripts_monitor: RefCell<Option<gio::FileMonitor>>,
    scripts_reloading: Cell<bool>,
    file_monitors: RefCell<Vec<gio::FileMonitor>>,
    watched_files_config: RefCell<Option<FilesConfig>>,
    grep_gen: Arc<AtomicU64>,
    active_rows: RefCell<Vec<RowSlot>>,
    row_pool: RefCell<Vec<RowSlot>>,
    transcript_view: RefCell<TranscriptView>,
    emoji_buttons: RefCell<Vec<Button>>,
    emoji_visible_count: Cell<usize>,
    emoji_selected: Cell<usize>,
    hint_slots: RefCell<Vec<HintSlot>>,
    footer_notice: RefCell<Option<String>>,
    /// Position while stepping through history with Alt+Up/Down.
    history_position: Cell<Option<usize>>,
    /// Set while we change the entry text ourselves during history stepping.
    recalling: Cell<bool>,
    dismissing: Cell<bool>,
    /// True while the window is being shown at its placement height.
    placing: Cell<bool>,
    /// The model session for the current conversation, if started.
    ai: RefCell<Option<ai::Session>>,
    ai_polling: Cell<bool>,
    /// A picture of the screen is being taken (the window is invisible).
    capturing: Cell<bool>,
    /// The result list's height, eased as the number of results changes.
    list_height: RefCell<height::ListHeight>,
    /// The height the list needs, once the easing is done.
    list_height_target: Cell<i32>,
    /// A frame callback is easing the list's height.
    list_height_ticking: Cell<bool>,
    /// Keep the newest part of the conversation in view as it grows.
    chat_follow: Cell<bool>,
    dictation: RefCell<dictation::Dictation>,
    /// Listens for the wake word while the launcher is hidden, if enabled.
    wake: RefCell<Option<crate::wake::Listener>>,
    wake_polling: Cell<bool>,
    /// Opened by voice: harmless results run without Enter.
    hands_free: Cell<bool>,
    /// Bumped when dictation starts or is cancelled, so a transcript that
    /// arrives afterwards is dropped.
    dictation_gen: Cell<u64>,
}

/// Build the resident launcher in the background without showing the window
/// (`poppi_launcher --daemon`).
pub fn warm_up(app: &Application, config: &Rc<RefCell<Config>>, config_error: Option<&str>) {
    LAUNCHER.with(|slot| {
        if slot.borrow().is_none() {
            let launcher = Launcher::build(app, config.clone(), config_error);
            // Create the surface and renderer now rather than on the first
            // shortcut press, which would otherwise take three times as long.
            WidgetExt::realize(&launcher.window);
            // Build the rows of the opening view now as well (16 ms of the
            // first show otherwise); showing then only reuses them.
            launcher.refresh();
            // Index files in the background so the first search finds them.
            let config = launcher.config.borrow().clone();
            if launcher.state.borrow_mut().wants_file_index(&config) {
                launcher.load_file_index(&config);
            }
            *slot.borrow_mut() = Some(launcher);
        }
    });
}

/// Entry point for every invocation: the first one builds the window, later
/// ones (forwarded from a second process by GApplication) toggle it.
pub fn activate(app: &Application, config: &Rc<RefCell<Config>>, config_error: Option<&str>) {
    let existing = LAUNCHER.with(|slot| slot.borrow().clone());
    match existing {
        Some(launcher) if launcher.window.is_visible() => launcher.dismiss(),
        Some(launcher) => launcher.show(),
        None => {
            let started = std::time::Instant::now();
            let launcher = Launcher::build(app, config.clone(), config_error);
            let built = started.elapsed();
            LAUNCHER.with(|slot| *slot.borrow_mut() = Some(launcher.clone()));
            launcher.show();
            if trace_enabled() {
                eprintln!(
                    "poppi: built in {:.2?}, shown in {:.2?} ({:.2?} since start)",
                    built,
                    started.elapsed(),
                    crate::started().elapsed()
                );
            }
        }
    }
}

/// The config changed (settings saved, file edited, desktop colour scheme
/// switched): invalidate affected caches and redraw an open launcher.
pub fn config_changed() {
    let launcher = LAUNCHER.with(|slot| slot.borrow().clone());
    if let Some(launcher) = launcher {
        launcher.on_config_changed();
    }
}

impl Launcher {
    fn build(
        app: &Application,
        config: Rc<RefCell<Config>>,
        config_error: Option<&str>,
    ) -> Rc<Self> {
        let window = Window::builder()
            .application(app)
            .title("Poppi Launcher")
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("poppi-launcher");
        #[cfg(feature = "layer-shell")]
        init_layer_shell(&window);

        let main_box = GtkBox::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Start)
            .build();
        main_box.add_css_class("launcher-box");
        // Clip children to the rounded corners.
        main_box.set_overflow(gtk::Overflow::Hidden);

        // ----- search bar -----
        let search_bar = GtkBox::new(gtk::Orientation::Horizontal, 0);
        search_bar.add_css_class("search-bar");
        let search_icon = Image::from_icon_name("system-search-symbolic");
        search_icon.set_pixel_size(18);
        search_icon.add_css_class("search-icon");

        let placeholder = match config_error {
            Some(_) => "Config file has errors, using defaults (details on stderr)",
            None => "Search, calculate, or ask something?",
        };
        let entry = Entry::builder()
            .placeholder_text(placeholder)
            .has_frame(false)
            .hexpand(true)
            .build();

        let mode_chip = Label::new(None);
        mode_chip.add_css_class("mode-chip");
        mode_chip.set_valign(gtk::Align::Center);
        mode_chip.set_visible(false);

        let mic_button = Button::from_icon_name("audio-input-microphone-symbolic");
        mic_button.add_css_class("mic-button");
        mic_button.set_has_frame(false);
        mic_button.set_focus_on_click(false);
        mic_button.set_can_focus(false);
        mic_button.set_valign(gtk::Align::Center);
        mic_button.set_tooltip_text(Some("Dictate (Ctrl+D)"));
        mic_button.set_visible(false);

        search_bar.append(&search_icon);
        search_bar.append(&entry);
        search_bar.append(&mode_chip);
        search_bar.append(&mic_button);

        let divider = GtkBox::new(gtk::Orientation::Horizontal, 0);
        divider.add_css_class("divider");
        divider.set_visible(false);

        // ----- results -----
        let list_box = ListBox::new();
        list_box.set_selection_mode(gtk::SelectionMode::Single);

        let emoji_grid = Grid::new();
        emoji_grid.set_row_spacing(EMOJI_SPACING as u32);
        emoji_grid.set_column_spacing(EMOJI_SPACING as u32);
        emoji_grid.set_column_homogeneous(true);
        emoji_grid.set_margin_start(EMOJI_MARGIN);
        emoji_grid.set_margin_end(EMOJI_MARGIN);
        emoji_grid.set_margin_top(EMOJI_MARGIN);
        emoji_grid.set_margin_bottom(EMOJI_MARGIN);
        emoji_grid.set_visible(false);

        let results_container = GtkBox::new(gtk::Orientation::Vertical, 0);
        results_container.append(&list_box);
        results_container.append(&emoji_grid);

        // Grows with its content up to a maximum set in `render`, then scrolls.
        let scrolled = ScrolledWindow::builder()
            .child(&results_container)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_height(true)
            .build();
        scrolled.set_visible(false);

        // ----- footer -----
        let footer = GtkBox::new(gtk::Orientation::Horizontal, 12);
        footer.add_css_class("footer");
        let footer_status = Label::new(None);
        footer_status.set_xalign(0.0);
        footer_status.set_hexpand(true);
        footer_status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let footer_keys = GtkBox::new(gtk::Orientation::Horizontal, 6);
        footer.append(&footer_status);
        footer.append(&footer_keys);

        main_box.append(&search_bar);
        main_box.append(&divider);
        main_box.append(&scrolled);
        main_box.append(&footer);
        window.set_child(Some(&main_box));

        crate::terminal::set_configured(&config.borrow().behavior.terminal);
        let loading = std::time::Instant::now();
        let mut state = LauncherState::new(&config.borrow());
        let stores = loading.elapsed();
        // Load installed applications once up front; AppInfoMonitor refreshes
        // them whenever `.desktop` files change on disk.
        state.apps = AppLauncher::load();
        if trace_enabled() {
            eprintln!(
                "poppi: stores loaded in {:.2?}, apps in {:.2?}",
                stores,
                loading.elapsed() - stores
            );
        }

        let launcher = Rc::new(Self {
            app: app.clone(),
            window,
            entry,
            mode_chip,
            mic_button,
            divider,
            list_box,
            emoji_grid,
            results_container,
            scrolled,
            footer,
            footer_status,
            footer_keys,
            config,
            state: RefCell::new(state),
            _app_monitor: gio::AppInfoMonitor::get(),
            apps_reloading: Cell::new(false),
            _scripts_monitor: RefCell::new(None),
            scripts_reloading: Cell::new(false),
            file_monitors: RefCell::new(Vec::new()),
            watched_files_config: RefCell::new(None),
            grep_gen: Arc::new(AtomicU64::new(0)),
            active_rows: RefCell::new(Vec::new()),
            row_pool: RefCell::new(Vec::new()),
            transcript_view: RefCell::new(TranscriptView::new()),
            emoji_buttons: RefCell::new(Vec::new()),
            emoji_visible_count: Cell::new(0),
            emoji_selected: Cell::new(0),
            hint_slots: RefCell::new(Vec::new()),
            footer_notice: RefCell::new(None),
            history_position: Cell::new(None),
            recalling: Cell::new(false),
            dismissing: Cell::new(false),
            placing: Cell::new(false),
            ai: RefCell::new(None),
            ai_polling: Cell::new(false),
            capturing: Cell::new(false),
            list_height: RefCell::new(height::ListHeight::new()),
            list_height_target: Cell::new(0),
            list_height_ticking: Cell::new(false),
            chat_follow: Cell::new(false),
            dictation: RefCell::new(dictation::Dictation::default()),
            wake: RefCell::new(None),
            wake_polling: Cell::new(false),
            hands_free: Cell::new(false),
            dictation_gen: Cell::new(0),
        });
        launcher.connect_signals();
        // Build the rows a typical search shows while nothing else happens,
        // so the first keystroke does not pay for creating widgets.
        let weak = Rc::downgrade(&launcher);
        glib::idle_add_local_once(move || {
            if let Some(this) = weak.upgrade() {
                let mut pool = this.row_pool.borrow_mut();
                while pool.len() < PREBUILT_ROWS {
                    pool.push(RowSlot::new());
                }
            }
        });
        launcher.update_wake_listener();
        launcher.watch_reminders();
        launcher.preload_icons();
        launcher.import_albert_history();
        // The drawn icons depend on the icon theme and the display scale.
        let weak = Rc::downgrade(&launcher);
        gtk::IconTheme::for_display(&WidgetExt::display(&launcher.window)).connect_changed(
            move |_| {
                if let Some(this) = weak.upgrade() {
                    this.preload_icons();
                }
            },
        );
        let weak = Rc::downgrade(&launcher);
        launcher.window.connect_scale_factor_notify(move |_| {
            if let Some(this) = weak.upgrade() {
                this.preload_icons();
            }
        });
        launcher
    }

    /// Show reminders when they are due. Checked against the clock rather
    /// than with one timer each, so they still come after a suspend; ones
    /// due while Poppi was not running show at start, as missed.
    fn watch_reminders(self: &Rc<Self>) {
        self.fire_due_reminders();
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(REMINDER_CHECK_SECONDS, move || match weak.upgrade() {
            Some(this) => {
                this.fire_due_reminders();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    fn fire_due_reminders(&self) {
        let now = crate::reminders::Now::local();
        let due: Vec<crate::reminders::Reminder> = self
            .state
            .borrow()
            .reminders
            .items
            .iter()
            .filter(|r| r.at <= now.unix)
            .cloned()
            .collect();
        for reminder in due {
            let late = now.unix - reminder.at > 2 * i64::from(REMINDER_CHECK_SECONDS);
            let title = if late {
                format!(
                    "Missed reminder ({})",
                    crate::reminders::describe(reminder.at, now)
                )
            } else {
                "Reminder".to_string()
            };
            self.notify(&title, &reminder.text);
            self.state.borrow_mut().reminders.remove(&reminder);
        }
    }

    /// A short notice that does not stay in the notification list.
    pub(super) fn notify_transient(&self, title: &str, body: &str) {
        if crate::utils::has_command("notify-send") {
            let _ = crate::utils::spawn_detached(
                std::process::Command::new("notify-send")
                    .args([
                        "--app-name=Poppi",
                        "--icon=edit-paste-symbolic",
                        "--transient",
                        "--expire-time=2500",
                    ])
                    .arg(title)
                    .arg(body),
            );
        }
    }

    fn notify(&self, title: &str, body: &str) {
        if crate::utils::has_command("notify-send") {
            let sent = crate::utils::spawn_detached(
                std::process::Command::new("notify-send")
                    .args([
                        "--app-name=Poppi",
                        "--icon=alarm-symbolic",
                        "--urgency=critical",
                    ])
                    .arg(title)
                    .arg(body),
            );
            if sent.is_ok() {
                return;
            }
        }
        let notification = gio::Notification::new(title);
        notification.set_body(Some(body));
        self.app.send_notification(None, &notification);
    }

    fn connect_signals(self: &Rc<Self>) {
        let this = self.clone();
        self.mic_button
            .connect_clicked(move |_| this.toggle_dictation());

        let this = self.clone();
        self.entry.connect_changed(move |_| {
            if !this.recalling.get() {
                this.history_position.set(None);
            }
            *this.footer_notice.borrow_mut() = None;
            this.refresh();
        });

        let this = self.clone();
        self.entry.connect_activate(move |_| {
            if let Some(index) = this.selected_index() {
                this.activate_index(index, false);
            }
        });

        // Capture phase, so navigation keys are seen before the entry uses them.
        let keys = EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = self.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| this.on_key(key, modifiers));
        self.entry.add_controller(keys);

        let this = self.clone();
        self.list_box.connect_row_activated(move |_, row| {
            if let Ok(index) = usize::try_from(row.index()) {
                this.activate_index(index, false);
            }
        });

        let this = self.clone();
        self.list_box
            .connect_row_selected(move |_, _| this.update_footer());

        // Reload applications only when desktop entries actually change.
        let this = self.clone();
        self._app_monitor.connect_changed(move |_| {
            if this.apps_reloading.replace(true) {
                return;
            }
            let this = this.clone();
            glib::idle_add_local_once(move || {
                this.apps_reloading.set(false);
                this.state.borrow_mut().apps = AppLauncher::load();
                this.preload_icons();
                this.refresh_if_visible();
            });
        });

        let weak = Rc::downgrade(self);
        *self._scripts_monitor.borrow_mut() = scripts::watch_scripts_dir(move || {
            let Some(this) = weak.upgrade() else {
                return;
            };
            if this.scripts_reloading.replace(true) {
                return;
            }
            glib::idle_add_local_once(move || {
                this.scripts_reloading.set(false);
                this.state.borrow_mut().scripts = ScriptCatalog::load();
                this.refresh_if_visible();
            });
        });

        // Scrolling to the end of the built rows builds more.
        let this = self.clone();
        self.scrolled.connect_edge_reached(move |_, edge| {
            if edge == gtk::PositionType::Bottom {
                let page = this.config.borrow().behavior.max_results;
                let built = this.active_rows.borrow().len();
                this.extend_rows(built + rows_ahead(page));
            }
        });

        // While the conversation is being followed, stay at its end as it grows.
        let this = self.clone();
        self.scrolled
            .vadjustment()
            .connect_changed(move |adjustment| {
                if this.chat_follow.get() {
                    adjustment.set_value(adjustment.upper() - adjustment.page_size());
                }
            });

        let this = self.clone();
        self.window.connect_is_active_notify(move |window| {
            if window.is_active() {
                // The clipboard is only readable while we have focus.
                this.remember_clipboard();
                this.read_context();
                return;
            }
            let enabled = this.config.borrow().behavior.close_on_focus_loss;
            // A permission dialog for the screenshot may take focus.
            if enabled && window.is_visible() && !this.capturing.get() {
                this.dismiss();
            }
        });

        let this = self.clone();
        WidgetExt::display(&self.window)
            .clipboard()
            .connect_changed(move |_| this.remember_clipboard());

        // Only the card takes clicks: one in the transparent margin around
        // it (its shadow) goes to the window below, and focus moving there
        // dismisses the launcher like any click outside.
        let weak = Rc::downgrade(self);
        self.window.connect_realize(move |window| {
            let Some(clock) = window.frame_clock() else {
                return;
            };
            let weak = weak.clone();
            let last = Cell::new((0, 0, 0, 0));
            clock.connect_after_paint(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.update_input_region(&last);
                }
            });
        });

        // Alt+F4 and friends go through the same path as Escape.
        let this = self.clone();
        self.window.connect_close_request(move |_| {
            if this.config.borrow().behavior.stay_resident {
                this.dismiss();
                glib::Propagation::Stop
            } else {
                LAUNCHER.with(|slot| slot.borrow_mut().take());
                glib::Propagation::Proceed
            }
        });
    }

    fn on_config_changed(self: &Rc<Self>) {
        crate::terminal::set_configured(&self.config.borrow().behavior.terminal);
        let files_cfg = self.config.borrow().files.clone();
        let files_changed = self
            .watched_files_config
            .borrow()
            .as_ref()
            .is_some_and(|prev| *prev != files_cfg);
        if files_changed {
            self.file_monitors.borrow_mut().clear();
            *self.watched_files_config.borrow_mut() = None;
            self.state.borrow_mut().invalidate_file_index();
        }
        self.update_wake_listener();
        if self.window.is_visible() {
            self.refresh();
        }
    }

    // ---------- showing and hiding ----------

    fn window_width(&self) -> i32 {
        self.config.borrow().theme.width + 2 * CARD_MARGIN_SIDE
    }

    /// Decode every app's icon a few at a time while idle, so results show
    /// without loading icons the first time an app appears (10–30 ms a
    /// frame otherwise). Runs again after the app list changes.
    fn preload_icons(self: &Rc<Self>) {
        let icons = self.state.borrow().apps.icons();
        let theme = gtk::IconTheme::for_display(&WidgetExt::display(&self.window));
        let direction = self.window.direction();
        crate::rows::clear_icon_cache();
        let weak = Rc::downgrade(self);
        let mut pending = icons.into_iter();
        glib::idle_add_local(move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // Drawing needs the window's renderer; wait until it has one.
            let Some(renderer) = this.window.renderer() else {
                return glib::ControlFlow::Continue;
            };
            let scale = this.window.scale_factor();
            let pixels = (crate::rows::ICON_SIZE * scale) as f32;
            for icon in pending.by_ref().take(8) {
                let Some(key) = crate::rows::icon_key(&icon, scale) else {
                    continue;
                };
                let paintable = theme.lookup_by_gicon(
                    &icon,
                    crate::rows::ICON_SIZE,
                    scale,
                    direction,
                    gtk::IconLookupFlags::empty(),
                );
                // Symbolic icons take the text colour when drawn in place.
                if paintable.is_symbolic() {
                    continue;
                }
                let snapshot = gtk::Snapshot::new();
                paintable.snapshot(&snapshot, f64::from(pixels), f64::from(pixels));
                if let Some(node) = snapshot.to_node() {
                    let area = gtk::graphene::Rect::new(0.0, 0.0, pixels, pixels);
                    crate::rows::cache_icon(key, renderer.render_texture(&node, Some(&area)));
                }
            }
            if pending.len() == 0 {
                // Decoding leaves freed buffers behind; give them back.
                crate::utils::release_free_memory();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    /// With POPPI_TRACE, log frames that take long to lay out and draw.
    fn trace_paints(&self) {
        thread_local! {
            static CONNECTED: Cell<bool> = const { Cell::new(false) };
        }
        if CONNECTED.with(|c| c.replace(true)) {
            return;
        }
        let Some(clock) = self.window.frame_clock() else {
            CONNECTED.with(|c| c.set(false));
            return;
        };
        let started = Rc::new(Cell::new(None::<std::time::Instant>));
        let painting = Rc::new(Cell::new(None::<std::time::Instant>));
        // GTK lays out and draws in its own handlers of `layout` and
        // `paint`, which run before these: the update phase ends just before
        // the layout, and our layout handler runs once it is done.
        let start = started.clone();
        clock.connect_update(move |_| start.set(Some(std::time::Instant::now())));
        let paint = painting.clone();
        clock.connect_layout(move |_| paint.set(Some(std::time::Instant::now())));
        clock.connect_after_paint(move |_| {
            if let Some(at) = started.take() {
                let took = at.elapsed();
                let drawn = painting.take().map(|p| p.elapsed()).unwrap_or_default();
                // From the keystroke to its frame, for the first frame after one.
                match TYPED_AT.with(Cell::take) {
                    Some(typed) => eprintln!(
                        "poppi: frame laid out in {:.2?} and drawn in {:.2?}, {:.2?} after the keystroke",
                        took.saturating_sub(drawn),
                        drawn,
                        typed.elapsed()
                    ),
                    None if took > std::time::Duration::from_millis(4) => eprintln!(
                        "poppi: frame laid out in {:.2?} and drawn in {:.2?}",
                        took.saturating_sub(drawn),
                        drawn
                    ),
                    None => {}
                }
            }
        });
    }

    pub(super) fn show(self: &Rc<Self>) {
        // Ready to paste rewrites and emoji into other apps (made once).
        crate::paste::prepare();
        self.end_conversation();
        self.cancel_dictation();
        self.hands_free.set(false);
        self.pause_wake_listener(true);
        self.update_mic_button();
        self.state.borrow_mut().reset_session();
        // Opening shows the list at its size; only later changes ease.
        self.list_height.borrow_mut().reset();
        self.history_position.set(None);
        *self.footer_notice.borrow_mut() = None;
        let keep = self.config.borrow().behavior.keep_last_query;
        if self.entry.text().is_empty() || keep {
            self.refresh();
        } else {
            // Emits `changed`, which refreshes.
            self.entry.set_text("");
        }

        let width = self.window_width();
        self.window.set_size_request(width, -1);
        // Mutter centres a window when it is mapped: map it as tall as a full
        // list of results, then shrink it to its content (from the bottom).
        self.placing.set(!cfg!(feature = "layer-shell"));
        self.resize_window_to_content();
        self.window.set_opacity(0.0);
        let presenting = std::time::Instant::now();
        self.window.present();
        self.entry.grab_focus();
        if keep {
            // Typing replaces the old search.
            self.entry.select_region(0, -1);
        }
        if self.config.borrow().behavior.primary_screen && !cfg!(feature = "layer-shell") {
            self.move_to_primary_then_fade_in();
        } else {
            self.fade_in();
        }
        if trace_enabled() {
            self.trace_paints();
            let presented = presenting.elapsed();
            let first = Cell::new(true);
            self.window.add_tick_callback(move |_, _| {
                if first.replace(false) {
                    return glib::ControlFlow::Continue;
                }
                eprintln!(
                    "poppi: presented in {:.2?}, first frame after {:.2?}",
                    presented,
                    presenting.elapsed()
                );
                glib::ControlFlow::Break
            });
        }
        if self.placing.get() {
            let frames = Cell::new(0u32);
            let weak = Rc::downgrade(self);
            self.window.add_tick_callback(move |_, _| {
                frames.set(frames.get() + 1);
                if frames.get() < PLACEMENT_FRAMES {
                    return glib::ControlFlow::Continue;
                }
                if let Some(this) = weak.upgrade() {
                    this.placing.set(false);
                    this.resize_window_to_content();
                }
                glib::ControlFlow::Break
            });
        }

        #[cfg(feature = "ui-test")]
        smoke::run(self);
    }

    /// GNOME opens windows on the screen in use. Once ours is mapped (still
    /// invisible), move it to the primary screen, then fade it in there.
    fn move_to_primary_then_fade_in(self: &Rc<Self>) {
        const LAST_TRY: u32 = 8;
        let frames = Cell::new(0u32);
        let weak = Rc::downgrade(self);
        self.window.add_tick_callback(move |window, _| {
            frames.set(frames.get() + 1);
            // The first frame maps the window; only then can it be found.
            if frames.get() < 2 {
                return glib::ControlFlow::Continue;
            }
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let display = WidgetExt::display(window);
            let title = window.title().unwrap_or_default();
            let moved = crate::desktop::move_to_primary(&display, &title);
            if !moved && frames.get() < LAST_TRY && !crate::desktop::is_listed(&title) {
                return glib::ControlFlow::Continue;
            }
            this.fade_in();
            glib::ControlFlow::Break
        });
    }

    /// Fade the window in over `FADE_IN`, in step with the frame clock.
    fn fade_in(&self) {
        const FADE_IN_MICROS: f64 = 90_000.0;
        let start = Cell::new(None::<i64>);
        self.window.add_tick_callback(move |window, clock| {
            let now = clock.frame_time();
            let begun = *start.get().get_or_insert(now);
            start.set(Some(begun));
            let progress = (now - begun) as f64 / FADE_IN_MICROS;
            if progress >= 1.0 || !window.is_visible() {
                window.set_opacity(1.0);
                return glib::ControlFlow::Break;
            }
            // Ease out: most of the change happens early.
            window.set_opacity(1.0 - (1.0 - progress).powi(2));
            glib::ControlFlow::Continue
        });
    }

    /// Hide the launcher. In resident mode the process and window survive for
    /// the next invocation; otherwise the window closes and, once no other
    /// window (settings) is open, the application exits.
    pub(super) fn dismiss(&self) {
        if self.dismissing.replace(true) {
            return;
        }
        // Nobody is left to read the answer, and nobody is talking to us.
        self.end_conversation();
        self.cancel_dictation();
        self.hands_free.set(false);
        self.pause_wake_listener(false);
        if self.config.borrow().behavior.stay_resident {
            self.window.set_visible(false);
            self.restart_if_updated();
        } else {
            LAUNCHER.with(|slot| slot.borrow_mut().take());
            self.window.destroy();
        }
        self.dismissing.set(false);
    }

    /// After an update was installed, the resident process would go on
    /// running the old version until logout. Restart into the new one
    /// when the launcher is hidden, unless that would close a settings
    /// window or end "keep awake".
    fn restart_if_updated(&self) {
        let Some(exe) = crate::utils::replaced_executable() else {
            return;
        };
        let busy = self.app.windows().iter().any(|w| w.is_visible());
        if busy || crate::extras::caffeine_on() {
            return;
        }
        eprintln!("poppi: {} was updated; restarting into it", exe.display());
        if crate::utils::in_own_service() {
            // systemd starts the new one (Restart=on-failure); a process
            // of our own would run outside the unit.
            crate::utils::RESTART_BY_SERVICE.store(true, std::sync::atomic::Ordering::Relaxed);
            self.app.quit();
            return;
        }
        // The new one starts once this one has left the session bus.
        let mut command = std::process::Command::new("sh");
        command
            .arg("-c")
            .arg("sleep 0.5; exec \"$0\" --daemon")
            .arg(&exe);
        // Its messages go where ours went (the journal, a log file).
        let started = crate::utils::clean_child_env(&mut command)
            .stdin(std::process::Stdio::null())
            .spawn();
        match started {
            Ok(_) => self.app.quit(),
            Err(error) => eprintln!("poppi: could not restart: {}", error),
        }
    }

    /// What is selected in other apps and on the clipboard right now, for
    /// questions like "explain this". Read on every opening; kept in
    /// memory only and sent only with a question that refers to it.
    fn read_context(self: &Rc<Self>) {
        {
            let mut state = self.state.borrow_mut();
            state.selection = None;
            state.clipboard_text = None;
        }
        let display = WidgetExt::display(&self.window);
        let this = self.clone();
        display
            .primary_clipboard()
            .read_text_async(gio::Cancellable::NONE, move |result| {
                if let Ok(Some(text)) = result {
                    this.state.borrow_mut().selection = Some(text.to_string());
                    this.refresh_if_visible();
                }
            });
        let this = self.clone();
        display
            .clipboard()
            .read_text_async(gio::Cancellable::NONE, move |result| {
                if let Ok(Some(text)) = result {
                    this.state.borrow_mut().clipboard_text = Some(text.to_string());
                    this.refresh_if_visible();
                }
            });
    }

    /// Remember the text on the clipboard, if any and if enabled.
    fn remember_clipboard(self: &Rc<Self>) {
        if !self.config.borrow().clipboard.enabled {
            return;
        }
        if let Some(registry) = crate::clipboard::clipboard_indicator_registry() {
            self.state.borrow_mut().clipboard.merge_external(&registry);
        }
        let clipboard = WidgetExt::display(&self.window).clipboard();
        // Never keep passwords, not even in memory.
        if clipboard.formats().contain_mime_type(PASSWORD_HINT_MIME) {
            return;
        }
        let this = self.clone();
        clipboard.read_text_async(gio::Cancellable::NONE, move |result| {
            if let Ok(Some(text)) = result {
                this.state.borrow_mut().clipboard.push(&text);
            }
        });
    }

    // ---------- results ----------

    fn refresh(self: &Rc<Self>) {
        let started = std::time::Instant::now();
        if trace_enabled() {
            TYPED_AT.with(|typed| typed.set(Some(started)));
        }
        let query = self.entry.text();
        let config = self.config.borrow().clone();
        let mut needs = self.state.borrow_mut().update(&query, &config);
        let resolved = started.elapsed();
        if let Some(dir) = needs.dir.take() {
            if self.load_dir(dir) {
                // Listed fast enough to show without a "Reading folder…" flash.
                needs = self.state.borrow_mut().update(&query, &config);
            }
        }
        if needs.windows {
            self.load_windows();
        }
        if needs.files {
            self.load_file_index(&config);
        }
        if needs.rates {
            self.load_rates();
        }
        if needs.processes {
            crate::extras::prefetch_processes();
        }
        if needs.ai {
            // Start the CLI while the question is still being typed.
            self.warm_up_ai();
        }
        if let Some((script, filter)) = needs.script {
            self.load_script(script, filter);
        }
        if let Some((pattern, index)) = needs.grep {
            self.load_grep(pattern, index);
        } else if !query.starts_with("g ") && !query.starts_with("grep ") {
            // Cancel any in-flight content scan as soon as the user leaves grep mode.
            self.grep_gen.fetch_add(1, Ordering::Relaxed);
        }
        self.render();
        if trace_enabled() {
            eprintln!(
                "poppi: {:?} resolved in {:.2?}, shown in {:.2?}",
                query.as_str(),
                resolved,
                started.elapsed()
            );
        }
    }

    /// Lists `dir` on a worker thread. Returns true if it finished within
    /// `DIR_LIST_WAIT` and is already in the state; otherwise the listing is
    /// applied whenever it arrives, so a hung mount never blocks typing.
    fn load_dir(self: &Rc<Self>, dir: PathBuf) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        let thread_dir = dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send(files::list_dir(&thread_dir));
        });
        if let Ok(listing) = rx.recv_timeout(DIR_LIST_WAIT) {
            self.state.borrow_mut().set_dir_listing(dir, listing);
            return true;
        }
        let this = self.clone();
        glib::timeout_add_local(Duration::from_millis(30), move || match rx.try_recv() {
            Ok(listing) => {
                this.state
                    .borrow_mut()
                    .set_dir_listing(dir.clone(), listing);
                this.refresh_if_visible();
                glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
        });
        false
    }

    fn load_grep(self: &Rc<Self>, pattern: String, index: Arc<files::FileIndex>) {
        let my_gen = self.grep_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel_gen = self.grep_gen.clone();
        let pattern_key = pattern.clone();
        let now = usage::now();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || {
                files::search_contents(&pattern, &index, now, &cancel_gen, my_gen, RESULT_LIMIT)
            })
            .await
            .ok()
            .flatten();
            if let Some(matches) = found {
                this.state
                    .borrow_mut()
                    .set_grep_results(pattern_key, matches);
                this.refresh_if_visible();
            }
        });
    }

    fn load_script(self: &Rc<Self>, script: Script, filter: String) {
        let this = self.clone();
        let keyword = script.keyword.clone();
        let filter_key = filter.clone();
        glib::spawn_future_local(async move {
            let outcome = gio::spawn_blocking(move || scripts::query_list_script(&script, &filter))
                .await
                .unwrap_or_else(|_| Err("Running script failed".to_string()));
            this.state
                .borrow_mut()
                .set_script_results(keyword, filter_key, outcome);
            this.refresh_if_visible();
        });
    }

    pub(super) fn toggle_action_menu(self: &Rc<Self>) -> bool {
        if self.state.borrow().in_action_menu() {
            return self.leave_action_menu();
        }
        let Some(item) = self.selected_item() else {
            return false;
        };
        let current = self.entry.text().to_string();
        if !self.state.borrow_mut().open_action_menu(&item, &current) {
            return false;
        }
        self.recalling.set(true);
        if current.is_empty() {
            self.refresh();
        } else {
            self.entry.set_text("");
        }
        self.recalling.set(false);
        true
    }

    pub(super) fn leave_action_menu(self: &Rc<Self>) -> bool {
        let Some(saved) = self.state.borrow_mut().close_action_menu() else {
            return false;
        };
        self.recalling.set(true);
        if self.entry.text() == saved {
            self.refresh();
        } else {
            self.entry.set_text(&saved);
            self.entry.set_position(-1);
        }
        self.recalling.set(false);
        true
    }

    pub(super) fn close_window_in_place(
        self: &Rc<Self>,
        window: crate::window_switcher::OpenWindow,
    ) {
        match window_switcher::close(&window) {
            Ok(()) => {
                let saved = self.state.borrow_mut().close_action_menu();
                self.state.borrow_mut().remove_window(&window.id);
                if let Some(saved) = saved {
                    self.recalling.set(true);
                    if self.entry.text() == saved {
                        self.refresh();
                    } else {
                        self.entry.set_text(&saved);
                        self.entry.set_position(-1);
                    }
                    self.recalling.set(false);
                } else {
                    self.refresh();
                }
                self.flash_footer_notice("Closed window");
            }
            Err(error) => self.show_error(&error),
        }
    }

    /// List windows on a worker thread; several helper processes may run.
    fn load_windows(self: &Rc<Self>) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(window_switcher::list_windows).await;
            this.state.borrow_mut().windows = match result {
                Ok(Ok(windows)) => WindowList::Loaded(windows),
                Ok(Err(error)) => WindowList::Failed(error),
                Err(_) => WindowList::Failed("Listing windows failed".to_string()),
            };
            this.refresh_if_visible();
        });
    }

    fn ensure_file_monitors(self: &Rc<Self>, files_config: &FilesConfig) {
        if self.watched_files_config.borrow().as_ref() == Some(files_config) {
            return;
        }
        let weak = Rc::downgrade(self);
        let monitors = files::watch_directories(files_config, move || {
            if let Some(this) = weak.upgrade() {
                this.state.borrow_mut().invalidate_file_index();
            }
        });
        *self.file_monitors.borrow_mut() = monitors;
        *self.watched_files_config.borrow_mut() = Some(files_config.clone());
    }

    /// On the very first start, learn what was launched with Albert and
    /// for what was typed, so ranking already fits the user's habits.
    fn import_albert_history(self: &Rc<Self>) {
        if !self.state.borrow().usage.is_new() {
            return;
        }
        let Some(db) = crate::albert::history_path() else {
            return;
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let read = gio::spawn_blocking(move || crate::albert::read_launches(&db)).await;
            match read {
                Ok(Ok(launches)) => {
                    let mut state = this.state.borrow_mut();
                    // Something may have been launched meanwhile.
                    if state.usage.is_new() {
                        let taken = state.usage.import(&launches);
                        eprintln!("poppi: learned {} launches from Albert's history", taken);
                    }
                }
                Ok(Err(error)) => eprintln!("poppi: could not read Albert's history: {}", error),
                Err(_) => {}
            }
        });
    }

    /// Walk the configured directories on a worker thread.
    fn load_file_index(self: &Rc<Self>, config: &Config) {
        self.ensure_file_monitors(&config.files);
        let this = self.clone();
        let files_config = config.files.clone();
        glib::spawn_future_local(async move {
            let started = std::time::Instant::now();
            let entries = gio::spawn_blocking(move || files::build_index(&files_config))
                .await
                .unwrap_or_default();
            if trace_enabled() {
                eprintln!(
                    "poppi: indexed {} files in {:.2?}",
                    entries.len(),
                    started.elapsed()
                );
            }
            this.state.borrow_mut().set_file_index(entries);
            crate::utils::release_free_memory();
            this.refresh_if_visible();
        });
    }

    /// Download exchange rates on a worker thread.
    fn load_rates(self: &Rc<Self>) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            let rates = gio::spawn_blocking(Rates::fetch)
                .await
                .ok()
                .and_then(Result::ok);
            this.state.borrow_mut().set_rates(rates);
            this.refresh_if_visible();
        });
    }

    fn refresh_if_visible(self: &Rc<Self>) {
        if self.window.is_visible() {
            self.refresh();
        }
    }

    fn detach_active_rows(&self) {
        let mut active = self.active_rows.borrow_mut();
        let mut pool = self.row_pool.borrow_mut();
        while let Some(slot) = active.pop() {
            if slot.row.is_selected() {
                self.list_box.unselect_row(&slot.row);
            }
            self.list_box.remove(&slot.row);
            pool.push(slot);
        }
    }

    /// Build rows for the plain results up to `wanted` (at most all of
    /// them), so the selection can move there.
    fn extend_rows(&self, wanted: usize) {
        let state = self.state.borrow();
        if matches!(state.results.first(), Some(ResultItem::Transcript { .. })) || state.emoji_mode
        {
            return;
        }
        let built = self.active_rows.borrow().len();
        let wanted = wanted.min(state.results.len());
        if wanted <= built {
            return;
        }
        let (accent, width) = {
            let config = self.config.borrow();
            (style::accent_hex(&config), config.theme.width)
        };
        let context = RowContext {
            matcher: state.matcher(),
            highlight: &state.highlight,
            accent: &accent,
            max_chars: rows::line_chars(width),
        };
        self.resize_active_rows(wanted);
        for (slot, item) in self
            .active_rows
            .borrow()
            .iter()
            .zip(&state.results)
            .skip(built)
        {
            slot.update(item, &context);
        }
    }

    fn resize_active_rows(&self, desired: usize) {
        let mut active = self.active_rows.borrow_mut();
        let mut pool = self.row_pool.borrow_mut();
        while active.len() > desired {
            if let Some(slot) = active.pop() {
                if slot.row.is_selected() {
                    self.list_box.unselect_row(&slot.row);
                }
                self.list_box.remove(&slot.row);
                pool.push(slot);
            }
        }
        while active.len() < desired {
            let slot = pool.pop().unwrap_or_else(RowSlot::new);
            self.list_box.append(&slot.row);
            active.push(slot);
        }
    }

    fn update_input_region(&self, last: &Cell<(i32, i32, i32, i32)>) {
        let (Some(card), Some(surface)) = (self.window.child(), self.window.surface()) else {
            return;
        };
        let Some(bounds) = card.compute_bounds(&self.window) else {
            return;
        };
        let (offset_x, offset_y) = self.window.surface_transform();
        let rect = (
            (f64::from(bounds.x()) + offset_x).floor() as i32,
            (f64::from(bounds.y()) + offset_y).floor() as i32,
            bounds.width().ceil() as i32,
            bounds.height().ceil() as i32,
        );
        if rect == last.get() || rect.2 <= 0 || rect.3 <= 0 {
            return;
        }
        last.set(rect);
        if trace_enabled() {
            eprintln!(
                "poppi: input region {:?} of {}x{}",
                rect,
                surface.width(),
                surface.height()
            );
        }
        let region = gtk::cairo::Region::create_rectangle(&gtk::cairo::RectangleInt::new(
            rect.0, rect.1, rect.2, rect.3,
        ));
        surface.set_input_region(&region);
    }

    fn resize_window_to_content(&self) {
        let width = self.window_width();
        let content = self.window.child();
        let height = content
            .as_ref()
            .map(|content| content.measure(gtk::Orientation::Vertical, width).1)
            .unwrap_or(INITIAL_HEIGHT);
        let (rows, centred) = {
            let behavior = &self.config.borrow().behavior;
            // Opening on just the bar: it sits in the middle of the screen
            // and the card grows from there, up and down, as results come.
            // The window keeps the height of a full list (the compositor
            // centres it); the card is centred inside, the rest transparent.
            (behavior.max_results as i32, !behavior.show_most_used)
        };
        if let Some(content) = &content {
            content.set_valign(if centred {
                gtk::Align::Center
            } else {
                gtk::Align::Start
            });
        }
        let height = if self.placing.get() || centred {
            height.max(PLACEMENT_BASE_HEIGHT + rows * PLACEMENT_ROW_HEIGHT)
        } else {
            height
        };
        self.window.set_default_size(width, height);
        self.window.set_size_request(width, height);
    }

    /// Update the streaming conversation in place without rebuilding the list
    /// or re-parsing earlier turns.
    pub(super) fn sync_streaming_chat(self: &Rc<Self>, status_changed: bool) {
        let turns = {
            let mut state = self.state.borrow_mut();
            let turns = state.chat.clone();
            if let Some(ResultItem::Transcript { turns: slot }) = state.results.first_mut() {
                *slot = turns.clone();
            }
            turns
        };
        if !self.window.is_visible() {
            return;
        }
        // A finished answer that proposes actions gets its rows below it.
        let proposes = turns.last().is_some_and(|turn| {
            turn.status == crate::state::TurnStatus::Done
                && !crate::actions::split(&turn.text).1.is_empty()
        });
        if status_changed && proposes {
            self.refresh();
            self.run_proposed_hands_free();
            return;
        }
        self.transcript_view.borrow_mut().sync(&turns);

        let list_width = self.config.borrow().theme.width - 2;
        let natural = self
            .list_box
            .upcast_ref::<gtk::Widget>()
            .measure(gtk::Orientation::Vertical, list_width)
            .1;
        self.scrolled
            .set_max_content_height(natural.clamp(1, CHAT_MAX_HEIGHT));
        if status_changed {
            self.update_footer();
        }
        self.resize_window_to_content();
    }

    pub(super) fn flash_footer_notice(self: &Rc<Self>, message: &str) {
        *self.footer_notice.borrow_mut() = Some(message.to_string());
        self.update_footer();
        let weak = Rc::downgrade(self);
        let expected = message.to_string();
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            if let Some(this) = weak.upgrade() {
                let clear = this
                    .footer_notice
                    .borrow()
                    .as_deref()
                    .is_some_and(|current| current == expected);
                if clear {
                    *this.footer_notice.borrow_mut() = None;
                    this.update_footer();
                }
            }
        });
    }

    fn render(self: &Rc<Self>) {
        let (results, emoji_mode, answer_mode, mode, highlight) = {
            let state = self.state.borrow();
            (
                state.results.clone(),
                state.emoji_mode,
                state.answer_mode(),
                state.mode,
                state.highlight.clone(),
            )
        };
        let (card_width, max_rows, accent) = {
            let config = self.config.borrow();
            (
                config.theme.width,
                config.behavior.max_results,
                style::accent_hex(&config),
            )
        };

        self.emoji_selected.set(0);
        self.list_box.set_visible(!emoji_mode);
        self.emoji_grid.set_visible(emoji_mode);
        self.mode_chip.set_text(mode.label());
        self.mode_chip.set_visible(mode != Mode::Empty);

        // Width available to rows, so wrapped text reports its real height.
        let list_width = card_width - 2;
        let natural_height =
            |widget: &gtk::Widget, width: i32| widget.measure(gtk::Orientation::Vertical, width).1;
        // Height of the part that is visible without scrolling.
        let mut visible_height = 0;

        if emoji_mode {
            let transcript_row = self.transcript_view.borrow().row.clone();
            if transcript_row.parent().is_some() {
                self.list_box.remove(&transcript_row);
            }
            self.detach_active_rows();

            {
                let mut buttons = self.emoji_buttons.borrow_mut();
                for (index, item) in results.iter().enumerate() {
                    let ResultItem::Emoji(emoji) = item else {
                        continue;
                    };
                    if let Some(button) = buttons.get(index) {
                        rows::update_emoji_button(button, emoji);
                        button.set_visible(true);
                    } else {
                        let button = rows::emoji_button(emoji);
                        let this = self.clone();
                        button.connect_clicked(move |_| this.activate_index(index, false));
                        self.emoji_grid.attach(
                            &button,
                            (index % EMOJI_COLUMNS) as i32,
                            (index / EMOJI_COLUMNS) as i32,
                            1,
                            1,
                        );
                        buttons.push(button);
                    }
                }
                for button in buttons.iter().skip(results.len()) {
                    button.set_visible(false);
                }
                self.emoji_visible_count.set(results.len());
                if let Some(first) = buttons.first().filter(|_| !results.is_empty()) {
                    let rows = results
                        .len()
                        .div_ceil(EMOJI_COLUMNS)
                        .min(EMOJI_VISIBLE_ROWS) as i32;
                    visible_height = rows * natural_height(first.upcast_ref(), -1)
                        + (rows - 1) * EMOJI_SPACING
                        + 2 * EMOJI_MARGIN;
                }
            }
            self.update_emoji_selection();
        } else if !results.is_empty() {
            let state = self.state.borrow();
            let context = RowContext {
                matcher: state.matcher(),
                highlight: &highlight,
                accent: &accent,
                max_chars: rows::line_chars(card_width),
            };

            if let Some(ResultItem::Transcript { turns }) = results.first() {
                let transcript_row = {
                    let mut view = self.transcript_view.borrow_mut();
                    view.sync(turns);
                    view.row.clone()
                };
                if transcript_row.parent().is_none() {
                    self.detach_active_rows();
                    self.list_box.append(&transcript_row);
                }
                let extra = &results[1..];
                self.resize_active_rows(extra.len());
                for (slot, item) in self.active_rows.borrow().iter().zip(extra) {
                    slot.update(item, &context);
                }
                drop(state);
                visible_height =
                    natural_height(self.list_box.upcast_ref(), list_width).min(CHAT_MAX_HEIGHT);
            } else {
                let transcript_row = self.transcript_view.borrow().row.clone();
                if transcript_row.parent().is_some() {
                    self.list_box.remove(&transcript_row);
                }
                // Rows are built for what is visible and a page more; the
                // rest as the selection or scrolling gets near them.
                self.resize_active_rows(results.len().min(rows_ahead(max_rows)));
                let mut first_rows_height = 0;
                for (index, (slot, item)) in
                    self.active_rows.borrow().iter().zip(&results).enumerate()
                {
                    slot.update(item, &context);
                    if index < max_rows {
                        first_rows_height +=
                            natural_height(slot.row.upcast_ref(), list_width - 2 * LIST_PADDING);
                    }
                }
                drop(state);
                visible_height = if results.len() <= max_rows {
                    natural_height(self.list_box.upcast_ref(), list_width)
                } else {
                    first_rows_height + 2 * LIST_PADDING
                };
            }

            // Highlight what Enter will run: the first row; in a
            // conversation the question being typed, or else the first
            // action the answer proposed.
            let preferred = if !answer_mode {
                0
            } else if matches!(results.last(), Some(ResultItem::Ask { .. })) {
                results.len() as i32 - 1
            } else {
                1
            };
            match self.list_box.row_at_index(preferred) {
                Some(row) if row.is_selectable() => self.list_box.select_row(Some(&row)),
                _ => self.list_box.unselect_all(),
            }
        } else {
            let transcript_row = self.transcript_view.borrow().row.clone();
            if transcript_row.parent().is_some() {
                self.list_box.remove(&transcript_row);
            }
            self.detach_active_rows();
            self.list_box.unselect_all();
        }

        let has_results = !results.is_empty();
        let eased = self.eases_list_height(answer_mode);
        // Emptied (the query cleared): the list eases away, then hides.
        let keep = has_results || (eased && self.scrolled.is_visible());
        self.divider.set_visible(keep);
        self.scrolled.set_visible(keep);
        let target = if has_results {
            visible_height.max(1)
        } else {
            0
        };
        self.set_list_height(target, eased);
        if !answer_mode {
            self.chat_follow.set(false);
            self.scrolled.vadjustment().set_value(0.0);
        }
        self.update_footer();
        self.resize_window_to_content();
    }

    /// Whether list height changes ease: in the centred layout, where the
    /// card grows and shrinks in place, while it is on screen and not in a
    /// conversation (whose answer grows as it streams in). Top-anchored,
    /// the window itself would have to resize every frame.
    fn eases_list_height(&self, answer_mode: bool) -> bool {
        !answer_mode
            && !self.config.borrow().behavior.show_most_used
            && self.window.is_visible()
            && !self.placing.get()
    }

    /// The list needs `target` pixels: show them now, or ease towards them.
    fn set_list_height(self: &Rc<Self>, target: i32, eased: bool) {
        let now = self
            .window
            .frame_clock()
            .map_or_else(glib::monotonic_time, |clock| clock.frame_time());
        self.list_height_target.set(target);
        let (shown, moving) = {
            let mut height = self.list_height.borrow_mut();
            if !eased {
                height.reset();
            }
            height.set_target(target, now);
            height.tick(now)
        };
        self.apply_list_height(shown, moving);
        if moving && !self.list_height_ticking.replace(true) {
            let weak = Rc::downgrade(self);
            self.window.add_tick_callback(move |_, clock| {
                let Some(this) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let (shown, moving) = this.list_height.borrow_mut().tick(clock.frame_time());
                this.apply_list_height(shown, moving);
                if moving {
                    glib::ControlFlow::Continue
                } else {
                    this.list_height_ticking.set(false);
                    glib::ControlFlow::Break
                }
            });
        }
    }

    /// While easing the list is held at `shown`: rows that came are
    /// revealed as it grows, and a list that lost rows keeps its size for a
    /// moment. Settled, it takes its natural height again.
    fn apply_list_height(&self, shown: i32, moving: bool) {
        let target = self.list_height_target.get();
        if trace_enabled() {
            eprintln!("poppi: list height {} of {}", shown, target);
        }
        // Minimum first: GTK refuses a maximum below the minimum.
        self.scrolled.set_min_content_height(-1);
        if moving {
            self.scrolled.set_max_content_height(shown.max(0));
            self.scrolled.set_min_content_height(shown.max(0));
        } else {
            self.scrolled.set_max_content_height(target.max(1));
            if target == 0 {
                self.divider.set_visible(false);
                self.scrolled.set_visible(false);
            }
        }
    }

    fn update_emoji_selection(&self) {
        let selected = self.emoji_selected.get();
        let visible = self.emoji_visible_count.get();
        for (index, button) in self.emoji_buttons.borrow().iter().take(visible).enumerate() {
            if index == selected {
                button.add_css_class("selected");
            } else {
                button.remove_css_class("selected");
            }
        }
    }

    /// The footer: a status on the left, and on the right what the keys do
    /// for the item Enter would act on.
    fn update_footer(&self) {
        let selected = self.selected_item();
        let (count, mode, in_chat, busy, in_actions) = {
            let state = self.state.borrow();
            (
                state.results.len(),
                state.mode,
                state.answer_mode(),
                state.chat_busy(),
                state.in_action_menu(),
            )
        };
        let query = self.entry.text();
        let typing_path = !in_actions && (query.starts_with('/') || query.starts_with('~'));

        let status = if let Some(notice) = self.footer_notice.borrow().as_deref() {
            notice.to_string()
        } else if in_actions {
            "Type to filter actions".to_string()
        } else if in_chat {
            let config = self.config.borrow();
            let label = providers::label(&config.ai, &self.state.borrow().chat_model(&config));
            if busy {
                format!("{} · answering…", label)
            } else {
                format!("{} · type a follow-up", label)
            }
        } else if query.is_empty() {
            EMPTY_TIPS.to_string()
        } else if count > 1 && !matches!(mode, Mode::Ai) {
            format!("{} results", count)
        } else {
            String::new()
        };
        self.footer_status.set_text(&status);
        // An empty bar with nothing listed is just the bar.
        let bare = query.is_empty()
            && count == 0
            && !in_chat
            && !in_actions
            && self.footer_notice.borrow().is_none()
            && !self.recording()
            && !self.dictating();
        self.footer.set_visible(!bare);

        let desired = if self.recording() {
            vec![("↵", "Finish"), ("Esc", "Cancel")]
        } else if self.dictating() {
            vec![("Esc", "Cancel")]
        } else {
            rows::hints(selected.as_ref(), typing_path, in_chat, busy, in_actions)
        };
        let mut slots = self.hint_slots.borrow_mut();
        while slots.len() < desired.len() {
            slots.push(HintSlot::new(&self.footer_keys));
        }
        for (slot, (key, action)) in slots.iter().zip(&desired) {
            slot.set(key, action);
        }
        for slot in slots.iter().skip(desired.len()) {
            slot.hide();
        }
    }

    /// Scroll just far enough that `widget` is fully visible.
    fn scroll_into_view(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>) {
        let bounds = widget
            .compute_bounds(&self.results_container)
            .filter(|bounds| bounds.height() > 0.0);
        let Some(bounds) = bounds else {
            // A row built just now has no place yet: try again once it has.
            let (this, widget) = (self.clone(), widget.clone().upcast::<gtk::Widget>());
            glib::timeout_add_local_once(Duration::from_millis(30), move || {
                if let Some(bounds) = widget
                    .compute_bounds(&this.results_container)
                    .filter(|bounds| bounds.height() > 0.0)
                {
                    this.scroll_to_bounds(&bounds);
                }
            });
            return;
        };
        self.scroll_to_bounds(&bounds);
    }

    fn scroll_to_bounds(&self, bounds: &gtk::graphene::Rect) {
        let adjustment = self.scrolled.vadjustment();
        let top = f64::from(bounds.y());
        let bottom = top + f64::from(bounds.height());
        if top < adjustment.value() {
            adjustment.set_value(top);
        } else if bottom > adjustment.value() + adjustment.page_size() {
            adjustment.set_value(bottom - adjustment.page_size());
        }
    }

    /// Index Enter acts on: the highlighted item, or the first one.
    fn selected_index(&self) -> Option<usize> {
        let state = self.state.borrow();
        if state.results.is_empty() {
            return None;
        }
        if state.emoji_mode {
            return Some(self.emoji_selected.get().min(state.results.len() - 1));
        }
        let index = self
            .list_box
            .selected_row()
            .and_then(|row| usize::try_from(row.index()).ok())
            .unwrap_or(0);
        Some(index.min(state.results.len() - 1))
    }

    fn selected_item(&self) -> Option<ResultItem> {
        let index = self.selected_index()?;
        self.state.borrow().results.get(index).cloned()
    }

    fn launch_context(&self) -> Option<gio::AppLaunchContext> {
        // Carries the activation token so the launched app may take focus.
        let context: gio::AppLaunchContext = WidgetExt::display(&self.window)
            .app_launch_context()
            .upcast();
        crate::utils::clean_launch_context(&context);
        Some(context)
    }

    fn copy_text(&self, text: &str) -> Result<(), String> {
        crate::utils::copy_to_clipboard(text).or_else(|_| {
            // No clipboard tool: GTK's clipboard works while we keep running.
            WidgetExt::display(&self.window).clipboard().set_text(text);
            Ok(())
        })
    }
}
