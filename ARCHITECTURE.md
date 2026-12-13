# Poppi Launcher Architecture

## Project Structure

```
poppi_launcher/
├── src/
│   ├── main.rs             # CLI flags, GApplication (single instance), config watching
│   ├── query.rs            # Pure parser: search text -> Intent
│   ├── state.rs            # LauncherState: Intent -> list of ResultItem
│   ├── ui/
│   │   ├── mod.rs          # Launcher window: widgets, pooling, show/hide, footer
│   │   ├── keys.rs         # Keyboard handling
│   │   ├── activate.rs     # Running the selected result
│   │   ├── chat.rs         # AI conversation lifecycle, streaming, cancellation
│   │   ├── dictation.rs    # Dictation, wake word handling, hands-free runs
│   │   ├── height.rs       # Result list height: eased, shrinks after a pause
│   │   └── smoke.rs        # Scripted UI driver (feature "ui-test" only)
│   ├── ai/
│   │   ├── mod.rs          # Session, Event channel, one-shot job runner
│   │   ├── providers.rs    # Built-in providers, entry resolution, GNOME keyring
│   │   ├── claude_cli.rs   # Persistent Claude Code CLI session
│   │   ├── command.rs      # Gemini CLI, Codex CLI and custom shell commands
│   │   └── http.rs         # OpenAI-compatible and Anthropic SSE streaming via curl
│   ├── rows.rs             # Reusable RowSlot, TranscriptView, code copy, key hints
│   ├── settings.rs         # Settings window
│   ├── model_editor.rs     # AI models editor widget for settings
│   ├── style.rs, style.css # Stylesheet template, palettes, provider
│   ├── config.rs           # TOML configuration and legacy migration
│   ├── matching.rs         # Tiered text matching and highlight positions
│   ├── app_launcher.rs     # Applications and their actions (GIO), scoring, launching
│   ├── usage.rs            # Launch counts and times (frecency)
│   ├── files.rs            # Parallel file index, .gitignore filtering, path completion
│   ├── window_switcher.rs  # Window listing and activation
│   ├── calculator.rs       # Expression evaluator
│   ├── units.rs            # Unit conversion, exchange rates
│   ├── conversions.rs      # Bases, colours, dates and times, Unix time, checksums
│   ├── extras.rs           # Media keys (MPRIS), SSH hosts, kill processes, caffeine
│   ├── scripts.rs          # User script extensions in ~/.config/poppi_launcher/scripts
│   ├── markdown.rs         # Markdown -> structured prose/code blocks + Pango markup
│   ├── emoji_picker.rs     # Emoji search and insertion
│   ├── clipboard.rs        # In-memory clipboard history
│   ├── voice.rs            # Microphone recording and speech-to-text
│   ├── wake.rs             # Voice activity detection, "Poppi" wake word listener
│   ├── actions.rs          # [[action: arg]] markers the AI proposes, its prompt
│   ├── context.rs          # Selected text / clipboard sent with "explain this"
│   ├── rewrite.rs          # "fix", "shorter", "translate to german": rewrites of the selection
│   ├── screen.rs           # Picture of the screen for "what's on my screen?" (portal)
│   ├── desktop.rs          # GNOME: primary screen, window positions (window-calls)
│   ├── paste.rs            # Virtual keyboard (uinput) pressing Ctrl+V in other apps
│   ├── reminders.rs        # Reminder time parsing and store, notes file
│   ├── setup.rs            # First-run setup: AI service and key, shortcut, voice
│   ├── shortcut.rs         # GNOME custom shortcut and clash detection, autostart
│   ├── system.rs           # Lock, suspend, log out, restart, power off
│   ├── history.rs          # Past queries (also recent emojis)
│   ├── alias.rs            # User-defined aliases
│   ├── terminal.rs         # Running commands in a terminal emulator
│   ├── search.rs           # Web search engines
│   ├── weburl.rs           # Typed web addresses (google.com, localhost:3000)
│   └── utils.rs            # PATH lookup, clipboard tools, process helpers
├── data/                   # Desktop entry and icon
├── scripts/                # GNOME shortcut helper, UI smoke test
├── packaging/              # AUR and RPM recipes
├── Makefile                # build / test / lint / smoke / install
└── .github/workflows/ci.yml
```

## Data Flow

1. **Input**: the `Entry` emits `changed`.
2. **Parse**: `query::parse(text, options)` returns an `Intent`. It is pure:
   no I/O and nothing is executed while typing.
3. **Resolve**: `LauncherState::update` turns the intent into up to 50
   `ResultItem`s, sets the `Mode` shown in the chip and the text to highlight,
   and reports background work it needs (`Needs`: window list, file index,
   exchange rates, AI warm-up).
4. **Render**: `Launcher::render` updates pooled `RowSlot`s, `TranscriptView`
   or pooled emoji buttons in place, caps the scroll area at `max_results` rows
   and sizes the window to match. `update_footer` updates pooled `HintSlot`s to
   show what the keys do for the selected item.
5. **Run**: `Launcher::activate_index` executes the item, then dismisses the
   window. Failures are shown as a row instead of closing silently.

Parse order: questions (a trailing `?`), settings, aliases, configured model
names, `ask`/`ai`, clipboard, history, `reminders`/`remind`/`note`, window
switcher, web search prefixes,
emoji, file search, typed paths, terminal prefixes, conversions, arithmetic,
then application search. While an AI conversation is open it takes precedence
over all of these: anything typed is a follow-up (or `<model> <follow-up>` to
switch models mid-chat).

In application search, apps come first; system actions follow (or lead when
the query is exactly their name), then a `$PATH` command; when nothing else
matched, a request of three or more words is offered to the AI, then web
searches.

## Process Model

The application is a single-instance `GtkApplication`. The first process owns
the D-Bus name `com.poppi.launcher`; later invocations forward `activate` to
it and exit, and `ui::activate` toggles the window. `--quit` activates the
exported `quit` action of the running instance.

With `behavior.stay_resident = true` (default) dismissing hides the window and
the process stays alive. With `false` the window is destroyed and the process
exits once no other window (settings) is open.

With the `layer-shell` cargo feature, the window becomes a wlr layer-shell
overlay (anchored to the top, exclusive keyboard) when the compositor supports
the protocol; otherwise, as on GNOME, it stays a plain undecorated window.

All state lives on the GTK main thread (`Rc<RefCell<..>>`). Blocking jobs
(listing windows, indexing files, downloading rates, keyring lookups,
transcribing speech) run through `gio::spawn_blocking`. AI output arrives on a channel from a reader
thread and is drained by a GLib timer that updates only the active turn's
widgets in place (`sync_streaming_chat`).

Remote flags (`--settings`, `--setup`, `--quit`) call the running instance's
exported actions with a plain D-Bus `org.gtk.Actions.Activate`, so they never
register a second application; with nothing running they start one that does
the same at first activation.

### Speed

- The daemon builds and realizes the window, loads apps and preloads every
  app icon into a small texture (`rows::cache_icon`), all before the first
  show. Rows then draw an upload instead of decoding SVGs.
- GTK's Cairo renderer is the default (`utils::use_software_renderer`): for a
  small, mostly-text window it starts faster and keeps ~40 MB less resident
  than GL. `GSK_RENDERER` set by the user wins, and Poppi's own choice is
  removed from the environment of everything it launches.
- The file index is packed (`files::FileIndex`): all paths in one buffer,
  all lowercase names in another, 20 bytes per file besides. Searches return
  owned `FileEntry` values only for the rows shown. 85,000 files take about
  9 MB instead of 34.
- Threads share two malloc arenas (`utils::limit_malloc_arenas`), so the
  parallel indexing threads do not each keep megabytes of fragments; after
  the file index and icon preload, `malloc_trim` hands freed heap back.
  Resident memory with 85,000 files indexed: about 42 MB PSS.
- A keystroke resolves in about 0.1 ms (median, real apps and 85,000
  files; `state::time_typing`). File names are searched in one pass over
  the packed lowercase names (`memchr::memmem`), and typing on only rechecks
  the names that held the previous query (`FileIndex::containing`). The
  strict matcher has a word-splitting-free path for ASCII, and app search
  skips the fuzzy tiers for texts that lack the query's letters in order.
- Only the visible rows and two more are built and laid out
  (`ui::rows_ahead`); moving the selection or scrolling builds the rest. Row
  texts are cut to what can fit (`rows::line_chars`) before Pango lays them
  out: a browser's command line in `kill` cost milliseconds per row.
- Typing "ki" reads the process list on a worker thread, ahead of `kill`.
- `POPPI_TRACE=1` logs per-keystroke resolve and show times, how long the
  next frame took to lay out and draw and how long after the keystroke it
  was done, the first frame, and any other frame over 4 ms.
- The input region is the card, so the shadow margin never eats clicks.

The config file is watched with a `gio::FileMonitor`; a valid change replaces
the shared `Config`, invalidates affected caches, reapplies the stylesheet and
refreshes an open launcher. Installed desktop applications are watched via
`gio::AppInfoMonitor`, and indexed root directories are watched with
`gio::FileMonitor`s so changes take effect without polling.

## Components

### Matching (`matching.rs`)
- Tiers, best first: exact, prefix, word prefix, all query words, initials,
  substring, then compact fuzzy. A fuzzy match must start at a word boundary
  and span at most about twice the query length, so scattered letters never
  match. Shorter texts win within a tier.
- `Matcher::strict` (no initials or fuzzy) is used for descriptions, files
  and system actions.
- `highlight` returns the character positions a query matched, following the
  same preference order; rows emphasise them in the accent colour.

### Applications (`app_launcher.rs`, `usage.rs`)
- `gio::AppInfo::all()` supplies entries once on build and refreshes on idle
  whenever `gio::AppInfoMonitor` signals `.desktop` changes: it follows
  `XDG_DATA_DIRS` (Flatpak, Snap), applies user overrides, localizes names and
  honours `NoDisplay`/`Hidden`/`OnlyShowIn`.
- Desktop actions ("New Private Window") are separate entries that rank below
  comparable app matches and launch through `launch_action`.
- Score: name at full value, keywords and generic name one step lower,
  description (strict matches only) lowest, plus a frecency bonus.
- Frecency is `ln(launches + 1)` scaled by how long ago the last launch was.
  It ranks the empty-bar list and breaks ties in search. Stored in
  `$XDG_STATE_HOME/poppi_launcher/usage.json`.

### Files (`files.rs`)
- `build_index` walks the configured roots breadth-first, scanning each depth
  level in parallel across worker threads, skipping hidden/excluded names and
  paths matched by `.gitignore` files (`respect_gitignore = true`), never
  following directory symlinks, capped at 200,000 entries.
- Root and top-level directories are watched via `gio::FileMonitor` so newly
  created, renamed or deleted files mark the index stale immediately; otherwise
  it refreshes in the background when older than five minutes while the
  previous index keeps answering.
- Ranking: name match tier, shallower paths, recent modification, and how
  often the file was opened from the launcher. Only names containing the
  query are scored; the next keystroke narrows those (`Narrowing`).
- `complete_path` lists a directory for typed paths, directories first.

### Calculator and conversion (`calculator.rs`, `units.rs`)
- Arithmetic is a dependency-free recursive-descent evaluator.
- `units::parse` recognises `<amount> <unit> in|to|as <unit>`; `convert`
  handles physical units from a table and temperatures by formula.
- Currency codes go through `Rates`: ECB reference rates fetched with `curl`
  from frankfurter.dev, cached in `$XDG_CACHE_HOME` and refreshed when older
  than twelve hours. Nothing is fetched unless a currency conversion is typed.

### AI (`src/ai/`, `ui/chat.rs`, `markdown.rs`)
- Three streaming backend families share one `ai::Session` and `Event` channel:
  - `claude_cli`: persistent `claude --print --input-format stream-json
    --output-format stream-json --include-partial-messages --tools ""
    --strict-mcp-config --disable-slash-commands --no-session-persistence`
    process on the user's Claude subscription (`ANTHROPIC_API_KEY` and
    `ANTHROPIC_AUTH_TOKEN` stripped). Pre-warmed while typing.
  - `command`: one-shot CLI processes (`gemini`, `codex` in read-only sandbox,
    or custom shell commands) receiving conversation history in the prompt.
  - `http`: SSE streaming over `curl --config -` (so keys never appear in
    `argv`) for OpenAI-compatible APIs, Anthropic Messages API, and local
    servers (`ollama`, `lmstudio`). Keys resolve from inline config, GNOME
    keyring (`secret-tool`), or environment variables.
- `Session::cancel` (`Esc` or `Ctrl+C`) stops an in-flight turn without closing
  the launcher and swaps the event channel so no stale deltas leak; follow-up
  turns reuse or seamlessly restart the session.
- Pictures: `ai::Picture` (a JPEG) rides on a `Message`; `claude_cli` and the
  Anthropic API get an `image` block, OpenAI-compatible APIs an `image_url`
  data URL. Command backends refuse pictures with a clear message.
- Screen questions (`screen::wanted`: "my screen", "on screen", "see the
  screen"…) hide the card, ask the screenshot portal
  (`Screenshot(s parent_window, a{sv} options)`, non-interactive; GNOME
  allows it for host apps without a dialog; without the portal grim,
  gnome-screenshot, spectacle or scrot, whichever works), cut out
  the previous window's frame (`desktop::previous_window`, the topmost other
  window in window-calls' stacking order), scale it to 1568 px at most and
  encode it as JPEG. The portal's file in ~/Pictures is deleted at once.
  `POPPI_SCREENSHOT_FILE` stands in for the portal in UI tests. With the
  card at opacity 0 GTK has nothing to draw and sends no frame, so the
  compositor would keep showing the card: while capturing, the window gets
  an all-but-clear fill (`.capturing`), and the picture waits for frames.
- Rewrites (`rewrite::parse`) are offered first when text is selected and the
  query is a rewrite verb. The turn carries `replaces`; Enter on its answer
  cleans it (`rewrite::clean`: no fences or quotes the original lacked, the
  original's surrounding whitespace) and pastes it over the selection via
  `paste`: clipboard, hide, then the virtual keyboard presses Ctrl+V (Ctrl+
  Shift+V in terminals, from the previous window's class).
- `markdown::blocks` splits answers into Pango prose blocks (validated with
  `pango::parse_markup`) and raw fenced code blocks rendered in `.chat-code`
  containers with inline copy buttons and `Ctrl+Shift+C` support. `TranscriptView`
  updates streaming blocks in place without rebuilding finished turns or list
  rows.

### Window switcher (`window_switcher.rs`)
- GNOME: the `window-calls` extension over D-Bus (`List`, `Activate`). Its
  stacking order, reversed, gives most-recently-used order.
- Fallback for X11: `wmctrl -l -x` filtered with `xprop`, then `xdotool`.
- Icons come from matching the window class against desktop file ids and
  `StartupWMClass`.

### Clipboard history (`clipboard.rs`)
- Texts are remembered in memory only. They are read on GDK's clipboard
  `changed` signal and whenever the launcher window becomes active; on GNOME
  Wayland the latter is the only time an application may read the clipboard.

### System actions (`system.rs`)
- `loginctl lock-session`, `systemctl suspend`, and `gnome-session-quit` for
  the actions that end the session (GNOME then shows its own confirmation).
  Without GNOME they fall back to `systemctl`/`loginctl` behind a second
  Enter in the launcher.

### Emoji (`emoji_picker.rs`)
- Data from the `emojis` crate, built lazily for the configured skin tone.
- Insertion happens after the launcher is dismissed: `xdotool` on X11,
  `wtype`/`ydotool` on Wayland; elsewhere (GNOME) clipboard plus Ctrl+V from
  `paste`, and a notification if no key can be pressed.

### Pasting into other apps (`paste.rs`)
- GNOME offers no way to type into another app. `/dev/uinput` (tagged
  `uaccess` by systemd, so the logged-in user may open it) makes a virtual
  keyboard that presses Ctrl+V. It must report the ordinary keys or udev does
  not call it a keyboard, and the compositor only opens it after udev rules
  have run (over a second with input-remapper installed), so it is made once
  per process, when the launcher first shows, and kept. `ui-test` builds
  never make one: it would type into the real desktop.

### Primary screen (`desktop.rs`)
- With `primary_screen = true` the window is mapped invisible, found through
  window-calls (`List`, by pid and title), and moved (`Move`) to the primary
  screen (Mutter's `DisplayConfig.GetCurrentState`) at the same offset from
  the centre, before it fades in. Wayland gives apps no other way to choose a
  screen.

### Styling (`style.rs`, `style.css`)
- One display-wide `CssProvider`; launcher rules are scoped to
  `.poppi-launcher`. Every colour is derived with `alpha()` from three values
  (background, text, accent), so one template serves dark and light mode.
- `theme.mode` picks the palette; "system" follows GNOME's `color-scheme`
  setting and reacts when it changes.
- The settings window uses the stock GTK theme in the matching mode.

### Configuration (`config.rs`)
- `#[serde(default)]` on every struct: missing keys use defaults, unknown keys
  are ignored, numbers are clamped. Parse errors are reported, not swallowed.

### AI actions (`actions.rs`)

Every model gets a system prompt saying it may end an answer with
`[[action: argument]]` lines. `actions::split` takes them out of the text
shown (leaving code blocks and bash `[[ ]]` alone, and hiding a marker that
is still streaming) and returns them; `LauncherState` turns each into a row
under the transcript, reusing the App, Search, Terminal and System rows
where one exists, so they look and run like everything else. Nothing runs
without Enter, except harmless ones for a spoken request (below). Plain
text markers work with every provider, including CLIs and small local
models, unlike each API's own tool-calling format.

### Voice (`voice.rs`, `wake.rs`, `ui/dictation.rs`)

The recorder (`pw-record` or `arecord`) streams 16 kHz mono PCM into memory.
Dictation re-transcribes the audio so far with fast greedy settings and a
narrowed whisper encoder window (`-ac`) about twice a second, then makes a
beam-search pass on Enter. The wake word listener runs the same recorder
continuously through a small energy-based voice activity detector; only
stretches of speech are transcribed (primed with the name's spelling via
`--prompt`), on a separate thread that keeps just the newest clip. A match
opens the launcher in hands-free mode, where apps, windows, files, web
searches, reminders, notes, asking the AI and the AI's open/find/switch
proposals run without Enter.

### First-run setup (`setup.rs`, `shortcut.rs`)

Shown on the first activation when no config file existed, and for the
`setup` keyword. It writes `ai.default` (configs without one predate it and
keep Claude Haiku), stores the key in the keyring after a test request, binds
the GNOME custom shortcut (warning about built-in and custom shortcuts on the
same keys) and writes an XDG autostart entry.

## Testing

- `cargo test`: unit tests for the parser, state resolution, matching and
  highlighting, calculator, units, config and legacy migration, parallel file
  indexing and `.gitignore` rules, history, aliases, markdown prose/code blocks,
  AI provider resolution and streaming/cancellation, window-list parsing and the
  stylesheet.
- `scripts/ui-smoke.sh` (`make smoke`): builds with the `ui-test` feature and
  drives the real window through every mode (including an offline streaming AI
  model, code block copy and `Escape` cancellation) in a headless mutter
  session, checking the resulting state. `--shots DIR` saves screenshots,
  `--theme light` switches palette, `--claude` and `--ollama` test live models.
- `scripts/soak.sh [CYCLES] [STEP_MS]`: shows, types through the main modes
  and hides the release build thousands of times in headless mutter, sampling
  resident memory; it should level off (about 75 MB) and print no warnings.
- `cargo test -- --ignored --nocapture real_apps_ranking` prints the top apps
  for common queries on this machine; with `POPPI_RANK_ALBERT=1` as if
  Albert's history had been imported.
- Three ignored tests touch the real desktop, keyring and network:
  `cargo test -- --ignored --nocapture lists_windows`, `keyring_round_trip` and
  `POPPI_AI_TEST=provider[:model] cargo test -- --ignored --nocapture asks_for_real`.

## Dependencies

- `gtk4` (0.9), with `glib`, `gio` and `gdk` used through its re-exports
- `fuzzy-matcher`, `emojis`, `serde`, `serde_json`, `toml`, `dirs`, `urlencoding`
- `memchr` (file name scan), `libc` (uinput ioctls)

## Future Enhancements

- File content search
- Clipboard history on GNOME Wayland beyond what focus allows (needs a shell
  extension or portal support)
- Plugin system
