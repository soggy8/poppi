# 🚀 Poppi Launcher

<div align="center">

![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)
![GTK4](https://img.shields.io/badge/GTK4-4.12%2B-blue?logo=gnome)
![License](https://img.shields.io/badge/License-MIT-green)
![Platform](https://img.shields.io/badge/Platform-Linux-lightgrey?logo=linux)

**A launcher and a small assistant for the Linux desktop: open anything, ask anything, and say "Poppi" to do it hands-free.**

Spotlight's speed, Albert's power-user features and a voice assistant in one bar. Built with Rust and GTK4.

[Features](#-features) • [Installation](#-installation) • [Usage](#-usage) • [Privacy](#-privacy) • [Configuration](#-configuration) • [Contributing](#-contributing)

</div>

<p align="center">
  <img src="docs/screenshots/ai-actions.png" width="600" alt="Poppi answering a request with actions to run">
</p>

---

## ✨ Features

- **🎯 Apps, files and windows**: fuzzy, typo-tolerant app search (Flatpak and Snap included), file search by name (`f report`) or path (`~/Doc`, Tab completes), content search (`g TODO`), and a window switcher (`sw`) that works on GNOME, Hyprland, Sway, Niri and X11
- **🤖 An AI that does things**: end a question with `?`, or just say what you want ("open my downloads folder"). Answers stream in the bar, and anything the AI offers to do (open an app, a file or a site, find files, switch windows, search the web, run a command, set a reminder) appears as a row you run with Enter
- **🆓 Free by default**: uses [Groq](https://console.groq.com)'s free plan out of the box (about 1,000 questions a day, no credit card); the first-run setup explains it and links to the free key. Or OpenRouter's free models, the Gemini API, Ollama on your own computer, or your Claude Code subscription
- **🎙️ Voice**: Ctrl+D dictates into the bar with live transcription. Optionally, say **"Poppi, open Firefox"** to do things hands-free. Speech is recognized on your computer by whisper.cpp
- **📝 "Explain this", "fix"**: ask about the text you have selected in any app, or have it fixed, shortened or translated and pasted back over the selection with Enter
- **🖥️ "What's on my screen?"**: ask about the window you were in; a picture of it goes to the AI, only with such a question
- **⏰ Reminders and notes**: `remind me in 10 minutes to check the oven`, `remind at 15:30 call Ana`, `note buy milk`
- **🔢 Calculator and conversions**: `2+2`, `sqrt(16)`, `5 km in miles`, `20 usd in eur`, `3pm est in cet`, `#4a9eff`
- **😀 Emoji, 📋 clipboard history, ⏻ system actions, 💻 terminal commands, 🌐 web search, 🔗 aliases, 🕘 history and 🧩 script extensions**
- **🧰 Small tools**: media controls (`pause`, `next`), SSH hosts (`ssh pi`), `kill firefox`, `caffeine 1h`, `tr hello to german`, `wiki …`, `time`, `date`, `sha256 …`
- **🎨 Themes**: dark, light or follow the system, with your own colors; changes apply live
- **⚡ Instant**: stays resident, so the shortcut opens it immediately

## 🛠️ Installation

### Prerequisites

GTK 4.12 or newer and a recent stable Rust toolchain.

```bash
# Fedora/RHEL
sudo dnf install gtk4-devel

# Ubuntu/Debian
sudo apt install libgtk-4-dev

# Arch Linux
sudo pacman -S gtk4
```

#### Optional tools

| Feature | Wayland | X11 |
|---|---|---|
| Copy calculator results, emoji fallback | `wl-clipboard` | `xclip` or `xsel` |
| Type emojis into the focused window | `wtype` (wlroots compositors) or `ydotool` | `xdotool` |
| Currency conversion & HTTP AI APIs | `curl` | `curl` |
| Store AI API keys in the GNOME keyring | `libsecret` (`secret-tool`) | `libsecret` (`secret-tool`) |
| Ask AI via CLI logins | [Claude Code](https://claude.com/claude-code), Gemini CLI, or Codex | same |
| Voice dictation (Ctrl+D) | `pw-record` (PipeWire) or `arecord`, plus [whisper.cpp](https://github.com/ggml-org/whisper.cpp)'s `whisper-cli` | same |
| Window switcher | [window-calls](https://github.com/ickyicky/window-calls) GNOME extension | `wmctrl` (plus `xprop`) or `xdotool` |

On GNOME Wayland no tool can type into another window. There Poppi puts the emoji (or a rewritten text) on the clipboard and presses Ctrl+V with a virtual keyboard (`/dev/uinput`, which systemd gives the logged-in user); without it, paste with Ctrl+V yourself.

### Build and install

```bash
git clone https://github.com/soggy8/poppi.git
cd poppi
make install            # installs to ~/.local; use PREFIX=/usr/local for system-wide
```

This installs the binary, the desktop entry and the icon. `make uninstall` removes them. Make sure `~/.local/bin` is on your `PATH`.

The first time you run `poppi_launcher`, a short setup opens: pick how questions are answered (Groq's free API is preselected, with a link to get a free key and a button to test it), set the keyboard shortcut (it warns if the keys are already taken), and check voice input. Type `setup` in Poppi to come back to it later.

<p align="center">
  <img src="docs/screenshots/setup.png" width="480" alt="The first-run setup">
</p>

On Sway, Hyprland, Niri or KDE, build with layer-shell support so the launcher opens as an overlay near the top of the screen instead of being tiled like a normal window. It needs the `gtk4-layer-shell` library (`gtk4-layer-shell-devel` on Fedora, `libgtk4-layer-shell-dev` on Debian/Ubuntu, `gtk4-layer-shell` on Arch):

```bash
make FEATURES=layer-shell install
```

The same binary still works on GNOME, which has no layer-shell; there it opens as a normal window.

### Keyboard shortcut

The setup sets this for you on GNOME. Poppi does not grab a global key itself, so elsewhere bind one in your desktop's keyboard settings to the command `poppi_launcher`. From a terminal on GNOME:

```bash
scripts/setup-gnome-shortcut.sh '<Control>space'
```

or add a custom shortcut by hand in Settings → Keyboard → View and Customize Shortcuts → Custom Shortcuts with the command `poppi_launcher`. If it is installed in `~/.local/bin`, give the full path (`/home/you/.local/bin/poppi_launcher`): GNOME runs shortcuts with the session's PATH, which often does not include that folder. The setup and the script do this for you.

## 🚀 Usage

Run `poppi_launcher`. Running it again while the window is open closes it, so one shortcut toggles it.

By default the process keeps running in the background after the window closes, which makes later invocations instant (set `stay_resident = false` to make it exit instead).

```
poppi_launcher            show or toggle the launcher
poppi_launcher --daemon   start in the background without showing it (used at login)
poppi_launcher --settings open the settings window
poppi_launcher --setup    open the setup: AI service, shortcut (can take it over from Albert), voice
poppi_launcher --quit     stop the background instance (do this after installing a new build)
poppi_launcher --version
```

The chip on the right of the search bar names the mode your text is in, and the footer shows what the keys do for the highlighted result.

### Keys

| Key | Action |
|---|---|
| Enter | Run the highlighted item |
| Alt+1 … Alt+9 | Run the first to ninth result directly |
| Ctrl+Enter | For a file: open its folder instead |
| Up / Down, Tab / Shift+Tab, Ctrl+N / Ctrl+P | Move through results (the list scrolls) |
| Page Up / Page Down | Move a page at a time |
| Left / Right | Also move in the emoji grid |
| Tab | While typing a path: complete it with the highlighted entry |
| Alt+Up / Alt+Down | Step through past queries (Up alone does it on an empty bar) |
| Ctrl+Shift+C | In an AI conversation: copy the latest fenced code block |
| Escape / Ctrl+C | While AI is answering: stop generation without closing |
| Backspace on an empty bar | Leave an AI conversation |
| Ctrl+D | Dictate into the search bar; Enter (or Ctrl+D) finishes, Escape cancels |
| Enter, Tab, Alt+1 … | Under an AI answer: run, move between and pick the actions it offers |
| Escape | Close the launcher |

### Search Modes

1. **Applications** (default): just type. `firefox`, `code`, `vsc` (initials), `frfx` (typo-tolerant)
   - With an empty bar, the apps you use most are listed immediately.
   - Poppi learns what you pick for what you type: if `te` + Enter is how you open kitty, kitty comes first for `te` and `t` from then on.
   - Installed apps are monitored via GIO so newly installed or removed desktop entries appear automatically.
   - Apps always win over commands with the same name.
   - One typo is forgiven when nothing else matches: `fiels` finds Files, `dsicord` Discord.
   - On GNOME, Settings pages are found too: `bluetooth`, `wifi`, `sound`, `displays`, `dark` (Appearance). They come after apps with a similar name.
   - If nothing matches, web searches are offered.
   - A web address opens in your browser: `github.com/soggy8`, `https://docs.rs/gtk4`, `localhost:3000`. Endings that are also file extensions (`main.rs`, `notes.md`) are offered after the apps and files.

2. **Files**: `f report`, `file annual report`
   - Searches file and folder names under the configured roots (your home directory by default), skipping `.gitignore`-matched clutter by default. Recently modified files and ones you opened from here rank higher. The index is built in parallel on a worker thread, watched for directory changes, and refreshed in the background.
   - Type a path to browse instead: `~/`, `~/Doc`, `/etc/`. Tab completes, Enter opens.
   - Without the prefix, up to three files are listed under the apps, as in Albert: ones you opened before, and ones near the top of a folder whose names start with what you typed (not folders deep inside an SDK that happen to match). Turn this off in Settings → Features or with `in_main_search = false` under `[files]`.

3. **Window Switcher**: `sw` or `switch`, optionally followed by a filter. `sw kit`

4. **Calculator**: `2+2`, `10*5-3`, `(5+3)*2`, `2^10`, `3x4`, `sqrt(2)`, `max(3, 7)`, `2*pi`, `5!`, `2(3+4)`, `7 mod 3`, `100 + 20%`
   - Operators: `+ - * / % ^ !` and `mod`, with `x`, `×` and `÷` as aliases; `2pi` and `2(3+4)` multiply
   - Functions: `sqrt cbrt abs sin cos tan asin acos atan ln log log2 exp floor ceil round min max`, with or without parentheses (`sqrt 16`)
   - Parentheses still open while you type are closed for the result: `(1+2` shows 3.
   - **Units**: `5 km in miles`, `10 cm to in`, `2 gb in mb`, `90 min in h`, `100 km/h in mph`, `100 f to c`. Length, mass, volume, data, time, speed, area and temperature.
   - **Currencies**: `20 usd in eur`, `1000 jpy to gbp`, `1000 denars in euro`. Codes, symbols (`€`, `$`, `£`) and common names work. An amount alone (`100 eur`, `€20`) converts into your currency: the one where your clock's time zone is (Europe/Skopje: MKD), or `home_currency` under `[calculator]`. Currencies held at a fixed rate to the euro that the ECB does not publish (MKD, BAM, BGN, XOF, XAF, …) use that rate. Uses European Central Bank reference rates, downloaded from frankfurter.dev at most twice a day and cached. Turn this off with `currency = false` if you do not want that request made.

5. **Ask AI**: anything ending in `?`, starting with `ask ` or `ai `, or prefixed with a configured model name (`sonnet `, `llama `, `gemini `, `codex `, …). See below.

6. **Emoji**: `emoji smile`, `:heart`. With nothing typed after the prefix, your recently used emojis come first.

7. **Clipboard**: `clip`, `cb` or `clipboard`, optionally with a filter. Enter copies the entry again.
   - Kept in memory only, never written to disk.
   - On GNOME Wayland an application can only read the clipboard while it has focus, so what gets remembered is whatever was on the clipboard each time the launcher was open. With the [Clipboard Indicator](https://extensions.gnome.org/extension/779/clipboard-indicator/) extension installed, its history is merged in, so everything you copy shows up. On X11 every copy is recorded.

8. **System**: `lock`, `suspend` (or `sleep`), `log out`, `restart` (or `reboot`), `power off` (or `shutdown`). On GNOME, the ones that end your session show GNOME's own confirmation dialog; elsewhere the launcher asks for a second Enter.

9. **Terminal Commands**: `> ls -la`, `$ git status`, `! htop`, `term cargo build`, `cmd df -h`
   - Opens your terminal (the one chosen in settings, else `$TERMINAL`, else the system default) and keeps it open after the command finishes. Apps that run in a terminal (btop, htop) use it too.
   - Without a prefix, a command found on `$PATH` is listed after any matching apps.

10. **Web Search**: `yt rust tutorial`, `gpt explain lifetimes`, `google rust gtk4`, `ddg privacy`, `wiki skopje`, `tr good morning to german` (Google Translate; English unless you name a language)

11. **Media, SSH and processes**
   - `play`, `pause`, `next`, `prev`: control the music or video that is playing (any MPRIS player: Spotify, browsers, mpv…). The row shows the track.
   - `ssh`, `ssh pi`: hosts from `~/.ssh/config` and `known_hosts`; Enter connects in your terminal. Any `user@host` can be typed too.
   - `kill firefox`, `kill 1234`: your own processes by name or PID; Enter ends the one highlighted (SIGTERM).
   - Or type the app's name and press Ctrl+K: a running app has **Quit**, which ends it (its first process; the rest go with it).
   - `caffeine`, `caffeine 30m`, `awake 2h`: keep the screen on and the computer from sleeping, until you turn it off (type `caffeine` again) or for that long. It lasts while Poppi runs in the background.

   The calculator also answers `time`, `date`, `unix`, a Unix timestamp (`1765324800`), and `md5 …`, `sha1 …`, `sha256 …`, `sha512 …` hashes of the text after them; Enter copies.

12. **Aliases**: whatever you define in settings or under `[aliases]`. `gh gtk4 rust`

13. **History**: `history` lists past queries (Enter puts one back in the bar), `history yt` filters, `history clear` forgets them. App launches and window switches are not recorded.

14. **Reminders**: `remind 10m tea`, `remind me in an hour to stretch`, `remind me at 3pm to call Ana`, `remind me to check the oven in 10 minutes`. A desktop notification shows when it is due; `reminders` lists them (Enter cancels one). Reminders are saved, so one that comes due while Poppi is not running shows as missed when it starts.

15. **Notes**: `note buy milk` adds a timestamped line to `~/Documents/Poppi notes.md`; `note` alone opens the file.

15. **Settings and setup**: `settings`, `setup`

### Voice input

Press **Ctrl+D** (or click the microphone in the search bar) and speak: the words appear in the search bar as you talk, and the results update with them. Press **Enter** to finish; a final, more careful pass may still correct a word or two. Check the text, then press Enter again to run it. Dictation works for everything you can type, including questions for the AI (`What's the capital of France?`). Escape cancels and puts the bar back as it was. Recording stops by itself after 30 seconds.

Speech is turned into text on your computer by [whisper.cpp](https://github.com/ggml-org/whisper.cpp). The audio is kept in memory while you speak and is gone once the text is in the bar. Setup:

1. Install `whisper-cli`: build whisper.cpp (`cmake -B build && cmake --build build --target whisper-cli`) and put `build/bin/whisper-cli` on your `PATH`, or use your distribution's package if it ships the CLI (Fedora's `whisper-cpp` only has the library).
2. Download a model to the default location:

   ```bash
   mkdir -p ~/.local/share/poppi_launcher
   curl -L -o ~/.local/share/poppi_launcher/ggml-base.en.bin \
       https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin
   ```

   `base.en` (142 MB) is a good balance for English. For other languages use a multilingual model such as `ggml-base.bin` or `ggml-small.bin` and set `model` (and optionally `language`) under `[voice]`.

The microphone button appears once everything is in place; Settings → Features shows what is missing otherwise. Any other speech-to-text tool works too: set `[voice] command` to a shell command that reads the WAV file `{file}` and prints the text. Such a command runs once, after you finish speaking, since it may be slow or a service billed per call.

### Saying "Poppi"

Turn on **Say "Poppi" to open it** in the setup or in Settings → Features, and Poppi listens for its name while it runs in the background:

- **"Poppi, open Firefox"**, **"Poppi, what's the capital of Peru?"**, **"Poppi, remind me in ten minutes to check the oven"**: it opens with your words and gets on with it.
- **"Poppi"** on its own opens it and listens; it stops when you pause.

Asked by voice, harmless things happen without a key press: opening apps, files, folders and websites, switching windows, searching, setting reminders and notes, and asking the AI. Commands, copying and power actions still wait for Enter.

How it works: the microphone is read continuously, but a simple voice detector only passes on stretches of speech, and only those short clips are transcribed (with whisper.cpp, on your computer). Nothing is recorded or kept, and GNOME's microphone indicator shows while it listens. It is off until you turn it on, and needs Poppi to stay running in the background (the setup can start it at login).

### Asking AI

Anything ending with a question mark goes to your default AI model (so does anything after `ask ` or `ai `). Prefix a question with any configured model name to ask that model directly:

```
why is the sky blue?
what's the tar command to extract a .tar.gz?
sonnet explain Rust lifetimes in two sentences
llama write a haiku about GTK
```

Press Enter to send it. The answer streams in place inside the launcher, with prose, bold/italic text, lists, and fenced code blocks rendered. Each code block has its own Copy button, or press `Ctrl+Shift+C` to copy the latest code block immediately.

**Doing things.** Say what you want and the AI answers with actions to run: "open my downloads folder", "find my tax return from last year", "lock the screen", "show me disk usage" (runs `df -h` in a terminal). They appear as rows under the answer, the first one highlighted: press Enter to run it, Tab or Alt+1…9 to pick another. Nothing runs by itself, and power actions still ask twice. A request of three or more words that matches nothing else offers the AI first, so no question mark is needed.

**About a text.** Select text in any app, open Poppi and ask about "this": `explain this?`, `translate the selected text to German`, `summarize my clipboard`. The text is sent along only when your question refers to it, and the row says so before you press Enter.

**Rewriting a text.** Select text in any app, open Poppi and type what to do with it: `fix` (spelling and grammar), `shorter`, `longer`, `formal`, `casual`, `improve`, `translate` (into English) or `translate to german`, or anything after `make it` / `rewrite` (`make it a bullet list`, `rewrite as a tweet`). Enter sends it to your default model; Enter again pastes the new version over the selection (Ctrl+Enter copies it instead). Follow-ups such as `even shorter` refine it.

**About the screen.** Ask about "my screen" or what is "on screen": `what's this error on my screen?`, `summarize what's on screen`. On Enter Poppi steps aside, takes a picture of the window you were in (the whole desktop if it can't tell which) and sends it with the question; the row says so first, and a small copy shows in the conversation. Nothing is saved. Needs a model that takes pictures: Claude (CLI or API) or an OpenAI-compatible API model with vision.

After the first answer you are in a conversation: whatever you type next is a follow-up (with or without `?`), and you can switch models mid-conversation by starting a turn with another model's name (e.g. `opus refine that`). Up/Down scroll, `Escape` or `Ctrl+C` stops a streaming answer without closing, Enter on an empty bar copies the latest answer, Backspace on an empty bar goes back to normal search, and closing the launcher ends the conversation.

**Providers.** The setup configures the default; more models can be added in `settings` → **AI models** or under `[ai.models.<name>]`:

- **CLI subscriptions (no API key needed)**:
  - `claude`: uses [Claude Code](https://claude.com/claude-code) (`claude` → `/login`) on your Pro/Max subscription. Runs with all tools, MCP servers and session persistence disabled, and strips `ANTHROPIC_API_KEY` from the child environment so exported keys are never billed. Pre-warmed as you type.
  - `gemini-cli`: uses Google's `gemini` CLI login.
  - `codex`: uses OpenAI's `codex` CLI login in a read-only sandbox.
- **Local servers (no API key needed)**: `ollama` (`http://localhost:11434/v1`), `lmstudio` (`http://localhost:1234/v1`), or `openai-compatible` (any custom `base_url`).
- **Free cloud APIs**: `groq` (the default; free plan, key from console.groq.com), `openrouter` (its `:free` models), `gemini` (free tier; Google may use free-tier prompts to improve its products).
- **Cloud APIs**: `openai`, `anthropic`, `gemini`, `openrouter`, `mistral`, `groq`, `deepseek`, `xai`, `perplexity`, `together`, `fireworks`, `cerebras`. Requests stream via `curl` with headers/keys passed over `stdin` so secrets never appear on a command line.
- **Custom commands**: `command` pipes the prompt on `stdin` to any shell command (e.g. `llm -m gpt-4o`) and streams `stdout`.

**API keys.** Checked in order: GNOME keyring (saved from the Settings window via `secret-tool`), the provider's environment variable (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY`, … or `api_key_env`), or `api_key` in `config.toml` (which restricts the file to `0600`). Older `[claude]` sections are migrated automatically.

## 🔒 Privacy

What leaves your computer, and when:

- **Questions to the AI** go to the service you chose (Groq by default) over its API, with the earlier turns of the conversation and, if your question asks about it, your selected text, your clipboard or a picture of the window you were in. Pick Ollama in the setup to keep everything local.
- **Speech** never leaves: dictation and the wake word use whisper.cpp on your computer. Audio is held in memory and dropped once transcribed.
- **Exchange rates** for currency conversion are downloaded from frankfurter.dev (turn off with `currency = false`).
- **Nothing else**: no telemetry, no accounts. API keys are kept in the GNOME keyring.

## ⚙️ Configuration

Open the settings window with `settings`, or edit `~/.config/poppi_launcher/config.toml`. The file is created with defaults on first run, every key is optional, and edits are picked up as soon as the file is saved. If it cannot be parsed, the launcher says so, prints the reason to stderr and keeps using the last good values without overwriting your file.

```toml
[theme]
mode = "dark"                 # "dark", "light" or "system"
accent_color = "#4a9eff"
background_color = "#161618"  # dark mode
text_color = "#ececee"
light_background_color = "#f7f7f8"
light_text_color = "#1c1c1e"
border_radius = 14.0          # px
font_size = 16                # pt
width = 640                   # px; height follows the results

[behavior]
close_on_focus_loss = true
keep_last_query = false       # open with the last search, selected (as Albert does)
show_most_used = true         # list most-used apps before typing; false: just the bar, centred, growing up and down as results come
primary_screen = false        # always open on the primary screen (GNOME, needs the window-calls extension); false: the screen in use
stay_resident = true          # keep running in the background for instant startup
max_results = 5               # rows visible at once; longer lists scroll
history_size = 50             # remembered queries, 0 = off
terminal = ""                 # e.g. "kitty", also for terminal apps (btop, htop); empty: $TERMINAL, then the desktop default

[search]
default_engine = "google"     # google, duckduckgo, youtube, chatgpt or wikipedia
youtube_enabled = true
chatgpt_enabled = true

[calculator]
enabled = true
currency = true               # download ECB exchange rates for currency conversion
home_currency = ""            # for "100 eur" alone, e.g. "MKD"; empty: from the time zone

[ai]
enabled = true
default = "groq"              # model used when no model prefix is typed
# system_prompt = "..."       # instructions given to every model

[ai.models.groq]
provider = "groq"             # free plan; key saved by the setup (or $GROQ_API_KEY)

[ai.models.haiku]
provider = "claude"
model = "haiku"

[ai.models.sonnet]
provider = "claude"
model = "sonnet"

[ai.models.opus]
provider = "claude"
model = "opus"

[ai.models.gemini]
provider = "gemini-cli"

[ai.models.codex]
provider = "codex"

[ai.models.llama]
provider = "ollama"
model = "llama3.2"

# Example cloud API model (save the key in Settings -> AI models, or export $OPENAI_API_KEY):
# [ai.models.gpt]
# provider = "openai"
# model = "gpt-5-mini"

[files]
enabled = true
roots = ["~"]                 # directories to index
max_depth = 6                 # levels below each root
include_hidden = false
respect_gitignore = true      # skip paths ignored by .gitignore
exclude = ["node_modules", "target", "__pycache__", "venv", "snap"]
in_main_search = true         # also list matching files under the apps

[clipboard]
enabled = true
size = 30

[emoji]
skin_tone = "default"         # default, light, medium-light, medium, medium-dark, dark

[voice]
enabled = true
model = "~/.local/share/poppi_launcher/ggml-base.en.bin"   # whisper.cpp model
language = "auto"             # or "en", "de", "sl", …; English-only models ignore it
# command = "my-stt {file}"   # instead of whisper-cli: prints the text of a 16 kHz mono WAV
wake_word = false             # listen for "Poppi" while running in the background
wake_phrase = "Poppi"

[notes]
file = "~/Documents/Poppi notes.md"

[aliases]
# keyword = "URL or command"; {} is replaced by what you type after the keyword
gh = "https://github.com/search?q={}"
wiki = "https://en.wikipedia.org/wiki/Special:Search?search={}"
up = "kitty -e sudo dnf upgrade"
```

Colors accept anything GTK CSS understands (`#rrggbb`, `rgba(...)`, names).

**Aliases.** The first word you type is looked up in `[aliases]`. A value starting with `http://` or `https://` is opened in the browser with the rest of your input URL-encoded in place of `{}`, which makes it a custom search engine. Anything else is run as a shell command, with your input inserted (each word quoted) at `{}` or appended. An alias may reuse a built-in keyword such as `yt` to replace it.

**What is stored where.** Query history, launch counts, recent emojis and pending reminders are in `~/.local/state/poppi_launcher/`; exchange rates are cached in `~/.cache/poppi_launcher/`. Set `history_size = 0` to turn history off. Clipboard history is never stored.

### Switching from Albert

In short: `make install`, then `poppi_launcher --setup`. After a later `make install`, the running Poppi switches to the new version by itself the next time it is hidden. The setup sets the shortcut and starts Poppi at login. If Albert has the keys (say Ctrl+Space), the setup offers to take them over (Albert's entry stays in GNOME Settings, without keys) and to stop Albert starting at login. Most Albert plugins have a counterpart: applications, files and paths, calculator and units, currencies, clipboard (with Clipboard Indicator's history), web search, SSH, MPRIS, caffeine, hash, date and time, kill, Wikipedia and translation.

On its first start Poppi also learns from Albert's history (`~/.local/share/albert/albert.db`, read only): every app you launched with Albert counts as launched with Poppi, for what you had typed. If `f` always opened Files in Albert, it does in Poppi from the start. This happens once, while Poppi has no usage data of its own; delete `~/.local/state/poppi_launcher/usage.json` and `picks.json` to forget it.

Differences you may notice:

- Ending an app: type its name, Ctrl+K, **Quit**, or `kill name`. `kill zen` lists the browser's main process first, not one of its tabs, so one Enter ends it.
- Albert keeps the last search when reopened; Poppi opens empty unless "Open with the last search" is on (Settings → Behavior, `keep_last_query`).
- An amount alone (`100 eur`) converts into your currency, as qalculate did.
- Albert's web search keywords: Poppi has `google`, `ddg`, `yt`, `gpt`, `wiki`, `tr`; add others (`gh`, `maps`…) as aliases, e.g. `gh = "https://github.com/search?q={}"` under `[aliases]`.

### When something is slow or wrong

Run it in the foreground with timings: `poppi_launcher --quit; POPPI_TRACE=1 poppi_launcher --daemon`, then open it. Each keystroke logs how long resolving and drawing took, and the start logs how long loading apps and the first frame took.

Poppi draws with GTK's software renderer, which is quickest to start for a window this small and uses the least memory. To try a GPU renderer instead, set `GSK_RENDERER=ngl` (or `vulkan`) in its environment.

## 📋 Requirements

- **Rust**: a recent stable toolchain (developed and tested with 1.92)
- **GTK4**: 4.12 or later
- **Linux**: built for GNOME; other GTK4-capable desktops work with the X11 or wlroots tools listed above (and `FEATURES=layer-shell` on wlroots compositors)

## 🏗️ Architecture

See [ARCHITECTURE.md](ARCHITECTURE.md) for detailed information about the project structure and architecture.

## 🤝 Contributing

Contributions are welcome! Please feel free to submit a Pull Request.

1. Fork the repository
2. Create your feature branch (`git checkout -b feature/amazing-feature`)
3. Commit your changes (`git commit -m 'Add some amazing feature'`)
4. Push to the branch (`git push origin feature/amazing-feature`)
5. Open a Pull Request

## 📝 License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.

## 🙏 Acknowledgments

- Inspired by [Albert Launcher](https://github.com/albertlauncher/albert) and macOS Spotlight
- Speech recognition by [whisper.cpp](https://github.com/ggml-org/whisper.cpp)
- Built with [GTK4](https://www.gtk.org/) and [Rust](https://www.rust-lang.org/)
- Thanks to the open-source community for amazing tools and libraries

## 📧 Contact

- **GitHub**: [@soggy8](https://github.com/soggy8)
- **Repository**: https://github.com/soggy8/poppi

---

<div align="center">

**Made with ❤️ and Rust**

⭐ Star this repo if you find it useful!

</div>
