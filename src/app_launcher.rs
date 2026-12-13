use crate::matching::Matcher;
use crate::usage::Usage;
use gtk::gio;
use gtk::prelude::*;

#[derive(Debug, Clone)]
pub struct App {
    /// Desktop file id, e.g. `org.mozilla.firefox.desktop`.
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub icon: Option<gio::Icon>,
    /// Set for an extra action of an app ("New Private Window"); the name
    /// is then the action's and the description names the app.
    action: Option<String>,
    info: gio::AppInfo,
    name_lower: String,
    description_lower: Option<String>,
    keywords_lower: Vec<String>,
    /// A GNOME Settings page rather than an app.
    settings_panel: bool,
    /// Lowercase names a window of this app may report as its class.
    window_classes: Vec<String>,
}

/// The app's icon, or none when it names an image file that is not there
/// (the row then shows the generic icon instead of GTK warning about it).
fn usable_icon(info: &gio::AppInfo) -> Option<gio::Icon> {
    let icon = info.icon()?;
    if let Some(file) = icon.downcast_ref::<gio::FileIcon>() {
        let missing = file.file().path().is_some_and(|path| !path.exists());
        if missing {
            return None;
        }
    }
    Some(icon)
}

/// Programs that start apps rather than being one: their name says nothing
/// about which app a process belongs to.
const LAUNCHERS: [&str; 14] = [
    "flatpak",
    "env",
    "sh",
    "bash",
    "python",
    "python3",
    "java",
    "gjs",
    "node",
    "electron",
    "wine",
    "snap",
    "gtk-launch",
    "exo-open",
];

impl App {
    /// A text-mode app that needs a terminal (Terminal=true).
    fn runs_in_terminal(&self) -> bool {
        self.info
            .downcast_ref::<gio::DesktopAppInfo>()
            .is_some_and(|desktop| desktop.boolean("Terminal"))
    }

    /// Lowercase names this app's processes run under: its program and the
    /// names its windows report. Empty for an app's extra actions and for
    /// Settings pages.
    pub fn process_names(&self) -> Vec<String> {
        if self.action.is_some() || self.settings_panel {
            return Vec::new();
        }
        let mut names = self.window_classes.clone();
        // Not `executable()`: GIO returns no program for some entries, and
        // that binding then panics.
        let program = self.info.commandline().and_then(|line| {
            let line = line.to_string_lossy().into_owned();
            let first = line.split_whitespace().next()?.trim_matches(['"', '\'']);
            first.rsplit('/').next().map(str::to_lowercase)
        });
        if let Some(program) = program.filter(|p| !p.is_empty()) {
            if !LAUNCHERS.contains(&program.as_str()) && !names.contains(&program) {
                names.push(program);
            }
        }
        names
    }
}

/// A page of GNOME Settings (Bluetooth, Wi-Fi, Sound…). Their entries are
/// hidden from app grids, but GNOME's own search lists them, and so do we.
fn is_settings_panel(info: &gio::AppInfo) -> bool {
    let Some(id) = info.id() else {
        return false;
    };
    let on_gnome = std::env::var("XDG_CURRENT_DESKTOP")
        .is_ok_and(|desktops| desktops.split(':').any(|d| d.eq_ignore_ascii_case("gnome")));
    on_gnome
        && id.starts_with("gnome-")
        && id.ends_with("-panel.desktop")
        && info
            .downcast_ref::<gio::DesktopAppInfo>()
            .is_some_and(|desktop| !desktop.boolean("Hidden"))
}

pub struct AppLauncher {
    apps: Vec<App>,
    matcher: Matcher,
}

impl AppLauncher {
    /// Every app's icon (actions share their app's), without repeats.
    pub fn icons(&self) -> Vec<gio::Icon> {
        let mut icons: Vec<gio::Icon> = Vec::new();
        for icon in self.apps.iter().filter_map(|app| app.icon.as_ref()) {
            if !icons.iter().any(|known| known.equal(Some(icon))) {
                icons.push(icon.clone());
            }
        }
        icons
    }
}

/// Score one app against a lowercase query. The name counts fully; keywords
/// rank below any comparable name match; the description only counts for
/// whole-word or substring hits and ranks last.
pub fn match_score(
    matcher: &Matcher,
    query: &str,
    name: &str,
    description: Option<&str>,
    keywords: &[String],
) -> Option<i64> {
    let name_score = matcher.score(query, name);
    let keyword_score = keywords
        .iter()
        .filter_map(|k| matcher.score(query, k))
        .max()
        .map(|s| s - 150);
    let description_score = if query.chars().count() >= 3 {
        description
            .and_then(|d| Matcher::strict(query, d))
            .map(|s| s - 450)
    } else {
        None
    };

    [name_score, keyword_score, description_score]
        .into_iter()
        .flatten()
        .max()
        .filter(|score| *score > 0)
}

/// Settings pages carry long keyword lists ("hotspot", "screen reader"),
/// so only their names and the start of a keyword count, and an app with
/// a comparable match comes first.
fn panel_score(matcher: &Matcher, query: &str, name: &str, keywords: &[String]) -> Option<i64> {
    let name_score = matcher.score(query, name);
    let keyword_score = keywords
        .iter()
        .filter_map(|k| Matcher::strict(query, k))
        // A keyword or one of its words starts with the query (the tiers
        // are 900 and 800, less up to 50 for length); not a substring.
        .filter(|score| *score >= 750)
        .max()
        .map(|s| s - 150);
    name_score
        .max(keyword_score)
        .map(|score| score - 100)
        .filter(|score| *score > 0)
}

/// `org.gnome.Nautilus.desktop` -> [`org.gnome.nautilus`, `nautilus`].
fn classes_from_id(id: &str) -> Vec<String> {
    let stem = id.strip_suffix(".desktop").unwrap_or(id).to_lowercase();
    let mut classes = vec![stem.clone()];
    if let Some(last) = stem.rsplit('.').next() {
        if last != stem {
            classes.push(last.to_string());
        }
    }
    classes
}

impl AppLauncher {
    pub fn empty() -> Self {
        Self {
            apps: Vec::new(),
            matcher: Matcher::new(),
        }
    }

    /// Read installed applications through GIO, which follows `XDG_DATA_DIRS`
    /// (so Flatpak and Snap exports are included), applies user overrides,
    /// localizes names and honours NoDisplay/Hidden/OnlyShowIn.
    /// Must run on the main thread: `gio::AppInfo` is not `Send`.
    pub fn load() -> Self {
        let mut actions: Vec<App> = Vec::new();
        let mut apps: Vec<App> = gio::AppInfo::all()
            .into_iter()
            .filter(|info| info.should_show() || is_settings_panel(info))
            .map(|info| {
                let name = info.name().to_string();
                let id = info
                    .id()
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| name.clone());
                let mut description = info
                    .description()
                    .map(|d| d.to_string())
                    .filter(|d| !d.is_empty());
                if is_settings_panel(&info) {
                    // "Bluetooth" alone could be anything.
                    description = Some(match description {
                        Some(text) => format!("Settings · {}", text),
                        None => "Settings".to_string(),
                    });
                }

                let mut keywords_lower = Vec::new();
                let mut window_classes = classes_from_id(&id);
                if let Some(desktop) = info.downcast_ref::<gio::DesktopAppInfo>() {
                    keywords_lower.extend(desktop.keywords().iter().map(|k| k.to_lowercase()));
                    if let Some(generic) = desktop.generic_name() {
                        keywords_lower.push(generic.to_lowercase());
                    }
                    if let Some(class) = desktop.startup_wm_class() {
                        window_classes.push(class.to_lowercase());
                    }
                    // Desktop actions become their own, lower-ranked entries.
                    for action in desktop.list_actions() {
                        let label = desktop.action_name(&action).to_string();
                        if label.is_empty() {
                            continue;
                        }
                        actions.push(App {
                            settings_panel: false,
                            id: format!("{}::{}", id, action),
                            name_lower: label.to_lowercase(),
                            description_lower: None,
                            // Also found as "firefox private".
                            keywords_lower: vec![format!("{} {}", name, label).to_lowercase()],
                            window_classes: Vec::new(),
                            icon: usable_icon(&info),
                            action: Some(action.to_string()),
                            description: Some(name.clone()),
                            name: label,
                            info: info.clone(),
                        });
                    }
                }

                App {
                    settings_panel: is_settings_panel(&info),
                    name_lower: name.to_lowercase(),
                    description_lower: description.as_ref().map(|d| d.to_lowercase()),
                    keywords_lower,
                    window_classes,
                    icon: usable_icon(&info),
                    action: None,
                    id,
                    name,
                    description,
                    info,
                }
            })
            .collect();

        apps.append(&mut actions);
        apps.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
        Self {
            apps,
            matcher: Matcher::new(),
        }
    }

    pub fn search(&self, query: &str, usage: &Usage, limit: usize) -> Vec<&App> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }

        let picks = usage.pick_boosts(&query);
        let several_words = query.contains(char::is_whitespace);
        let mut results: Vec<(&App, i64)> = self
            .apps
            .iter()
            .filter_map(|app| {
                // An action ("New Private Window") is found by its own name,
                // or by the app's name with more words ("firefox priv"), so
                // typing "fire" lists Firefox and not all it can do.
                let keywords: &[String] = if app.action.is_some() && !several_words {
                    &[]
                } else {
                    &app.keywords_lower
                };
                let score = if app.settings_panel {
                    panel_score(&self.matcher, &query, &app.name_lower, keywords)
                } else {
                    match_score(
                        &self.matcher,
                        &query,
                        &app.name_lower,
                        app.description_lower.as_deref(),
                        keywords,
                    )
                };
                score
                    // An action never outranks a comparable match on an app.
                    .map(|score| score - if app.action.is_some() { 120 } else { 0 })
                    .filter(|score| *score > 0)
                    .map(|score| {
                        let learned = picks.get(&app.id).copied().unwrap_or(0);
                        (app, score + usage.boost(&app.id) + learned)
                    })
            })
            .collect();

        // Nothing matched: allow one typo in a word of an app's name.
        if results.is_empty() && !several_words {
            results = self
                .apps
                .iter()
                .filter(|app| app.action.is_none() && !app.settings_panel)
                .filter(|app| crate::matching::typo_match(&query, &app.name_lower))
                .map(|app| {
                    let learned = picks.get(&app.id).copied().unwrap_or(0);
                    (app, 200 + usage.boost(&app.id) + learned)
                })
                .collect();
        }

        // Stable sort: equal scores stay in alphabetical order.
        results.sort_by_key(|item| std::cmp::Reverse(item.1));
        results
            .into_iter()
            .take(limit)
            .map(|(app, _)| app)
            .collect()
    }

    /// Extra desktop actions belonging to `app` (e.g. "New Private Window").
    pub fn actions_for(&self, app: &App) -> Vec<App> {
        if app.action.is_some() {
            return Vec::new();
        }
        let prefix = format!("{}::", app.id);
        self.apps
            .iter()
            .filter(|entry| entry.id.starts_with(&prefix))
            .cloned()
            .collect()
    }

    /// Apps launched from here, ranked by how often and how recently.
    pub fn most_used(&self, usage: &Usage, limit: usize) -> Vec<&App> {
        let mut used: Vec<(&App, f64)> = self
            .apps
            .iter()
            .map(|app| (app, usage.frecency(&app.id)))
            .filter(|(_, frecency)| *frecency > 0.0)
            .collect();
        used.sort_by(|a, b| b.1.total_cmp(&a.1));
        used.into_iter().take(limit).map(|(app, _)| app).collect()
    }

    /// The icon of the app a window belongs to, found through the window
    /// class (`dev.zed.Zed`, or `instance.Class` on X11).
    pub fn icon_for_window_class(&self, class: &str) -> Option<gio::Icon> {
        let class = class.to_lowercase();
        if class.is_empty() {
            return None;
        }
        let find = |candidate: &str| {
            self.apps
                .iter()
                .find(|app| app.window_classes.iter().any(|c| c == candidate))
                .and_then(|app| app.icon.clone())
        };
        find(&class).or_else(|| {
            class
                .rsplit('.')
                .filter(|segment| !segment.is_empty())
                .find_map(find)
        })
    }

    pub fn launch(app: &App, context: Option<&gio::AppLaunchContext>) -> Result<(), String> {
        if let Some(action) = &app.action {
            let desktop = app
                .info
                .downcast_ref::<gio::DesktopAppInfo>()
                .ok_or("Not a desktop application")?;
            desktop.launch_action(action, context);
            return Ok(());
        }
        // GIO opens Terminal=true apps (btop, htop, nvim) in a terminal of
        // its own choosing; use the one chosen in Poppi's settings.
        if crate::terminal::is_configured() && app.runs_in_terminal() {
            if let Some(command) = app.info.commandline() {
                let command = strip_field_codes(&command.to_string_lossy());
                if !command.is_empty() {
                    return crate::terminal::Terminal::run_in_terminal(&command);
                }
            }
        }
        app.info
            .launch(&[], context)
            .map_err(|e| format!("Could not launch {}: {}", app.name, e))
    }
}

/// An Exec line without its field codes (`%U`, `%f`…), as run with no
/// files: `nvim %F` is `nvim`.
fn strip_field_codes(exec: &str) -> String {
    exec.split_whitespace()
        .filter(|word| !(word.len() == 2 && word.starts_with('%') && *word != "%%"))
        .map(|word| word.replace("%%", "%"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_pages_rank_below_apps_and_ignore_buried_keywords() {
        let matcher = Matcher::new();
        let keywords = |list: &[&str]| list.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        let wifi = keywords(&["network", "wireless", "hotspot"]);
        assert!(panel_score(&matcher, "wifi", "wi-fi", &wifi).is_some());
        assert!(panel_score(&matcher, "wire", "wi-fi", &wifi).is_some());
        // "spot" is buried inside "hotspot".
        assert_eq!(panel_score(&matcher, "spot", "wi-fi", &wifi), None);
        let app = match_score(&matcher, "blue", "bluetooth manager", None, &[]).unwrap();
        let panel = panel_score(&matcher, "blue", "bluetooth", &[]).unwrap();
        assert!(app > panel);
    }

    #[test]
    fn field_codes_are_dropped_from_exec_lines() {
        assert_eq!(strip_field_codes("nvim %F"), "nvim");
        assert_eq!(strip_field_codes("btop"), "btop");
        assert_eq!(strip_field_codes("app --x=%% %U --y"), "app --x=% --y");
    }

    /// What "Quit" would end for each running app (nothing is ended):
    /// `cargo test -- --ignored --nocapture running_apps`.
    #[test]
    #[ignore]
    fn running_apps() {
        for app in AppLauncher::load().apps {
            let running = crate::extras::app_processes(&app.process_names());
            if !running.is_empty() {
                let list: Vec<String> = running
                    .iter()
                    .map(|p| {
                        format!(
                            "{} {}",
                            p.pid,
                            p.command.chars().take(60).collect::<String>()
                        )
                    })
                    .collect();
                println!(
                    "{} {:?}\n    {}",
                    app.name,
                    app.process_names(),
                    list.join("\n    ")
                );
            }
        }
    }

    /// Prints the top results for common queries against the apps
    /// installed here: `cargo test -- --ignored --nocapture real_apps`.
    #[test]
    #[ignore]
    fn real_apps_ranking() {
        let apps = AppLauncher::load();
        let mut usage = Usage::load_from(None);
        // POPPI_RANK_ALBERT=1: rank as after importing Albert's history
        // (kept in memory only).
        if std::env::var_os("POPPI_RANK_ALBERT").is_some() {
            if let Some(db) = crate::albert::history_path() {
                let launches = crate::albert::read_launches(&db).unwrap_or_default();
                println!("imported {} launches", usage.import(&launches));
            }
        }
        for query in [
            "fire", "zen", "code", "term", "kitty", "files", "set", "sett", "calc", "tex", "disc",
            "spot", "steam", "obs", "gimp", "vlc", "mus", "ter", "nau", "sys", "mon", "screen",
            "clock", "weather", "cam", "pass", "key", "blue", "wifi", "net", "sound", "display",
            "mouse", "power", "printer", "dark", "f", "fi", "fil", "fiels", "filesd", "c", "cu",
            "curs", "v", "vi", "vs", "d", "di", "b", "ba", "s", "so", "w", "win", "e", "ex", "a",
            "ar", "p", "pu", "k", "ki", "kde", "g", "gi", "db", "lib", "off", "ink", "free",
            "came", "ch", "str",
        ] {
            let found: Vec<String> = apps
                .search(query, &usage, 4)
                .into_iter()
                .map(|app| app.name.clone())
                .collect();
            println!("{:8} -> {}", query, found.join(" | "));
        }
    }

    fn score(query: &str, name: &str, description: Option<&str>, keywords: &[&str]) -> Option<i64> {
        let keywords: Vec<String> = keywords.iter().map(|k| k.to_string()).collect();
        match_score(&Matcher::new(), query, name, description, &keywords)
    }

    #[test]
    fn name_beats_keyword_beats_description() {
        let by_name = score("fire", "firefox", None, &[]).unwrap();
        let by_keyword = score("fire", "some app", None, &["firewall"]).unwrap();
        let by_description = score("fire", "some app", Some("firefox helper"), &[]).unwrap();
        assert!(by_name > by_keyword);
        assert!(by_keyword > by_description);
    }

    #[test]
    fn keywords_match() {
        assert!(score("browser", "firefox", None, &["web", "browser"]).is_some());
        assert!(score("browser", "firefox", None, &[]).is_none());
    }

    #[test]
    fn descriptions_do_not_fuzzy_match() {
        // The old matcher listed LibreOffice Impress for "fire" because the
        // letters appear, in order, somewhere in its description.
        assert!(score(
            "fire",
            "libreoffice impress",
            Some("create and edit presentations for slideshows, meetings and web pages."),
            &[]
        )
        .is_none());
        assert!(score(
            "slides",
            "libreoffice impress",
            Some("create slideshows and slides"),
            &[]
        )
        .is_some());
    }

    #[test]
    fn no_match_is_none() {
        assert!(score("zzz", "firefox", Some("web browser"), &["internet"]).is_none());
    }

    #[test]
    fn window_classes_from_ids() {
        assert_eq!(
            classes_from_id("org.gnome.Nautilus.desktop"),
            vec!["org.gnome.nautilus", "nautilus"]
        );
        assert_eq!(classes_from_id("kitty.desktop"), vec!["kitty"]);
    }
}
