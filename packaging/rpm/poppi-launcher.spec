# Spec for Fedora (local builds and COPR). Not yet verified with rpmbuild;
# it downloads crates during the build, so it needs network access
# (in COPR: enable "Enable internet access during builds").
#
#   git archive --prefix=poppi-launcher-0.10.0/ -o ~/rpmbuild/SOURCES/poppi-launcher-0.10.0.tar.gz HEAD
#   rpmbuild -bb packaging/rpm/poppi-launcher.spec

Name:           poppi-launcher
Version:        0.10.0
Release:        1%{?dist}
Summary:        Fast application launcher for GNOME

License:        MIT
URL:            https://github.com/soggy8/poppi
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gtk4-devel
Requires:       gtk4
Recommends:     wl-clipboard
Recommends:     curl
Recommends:     libsecret
Suggests:       wmctrl
Suggests:       xdotool

%description
Poppi Launcher searches applications, files and open windows, calculates and
converts units and currencies, picks emojis, runs terminal commands and
answers questions through local or cloud AI models, from one search bar.

%prep
%autosetup

%build
cargo build --release --locked

%check
cargo test --release --locked

%install
install -Dm755 target/release/poppi_launcher %{buildroot}%{_bindir}/poppi_launcher
install -Dm644 data/com.poppi.launcher.desktop %{buildroot}%{_datadir}/applications/com.poppi.launcher.desktop
install -Dm644 data/com.poppi.launcher.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/com.poppi.launcher.svg

%files
%license LICENSE
%doc README.md
%{_bindir}/poppi_launcher
%{_datadir}/applications/com.poppi.launcher.desktop
%{_datadir}/icons/hicolor/scalable/apps/com.poppi.launcher.svg

%changelog
* Sat Dec 12 2026 andrej - 0.10.0-1
- With text selected, "fix", "shorter", "translate to german" and the
  like rewrite it and paste it back over the selection (GNOME too)
- "What's on my screen?" sends a picture of the window you were in to
  models that take pictures; Poppi itself is not in it
- Typed web addresses (github.com/foo, localhost:3000) open in the browser
- Option to always open on the primary screen (GNOME)
- In the centred layout the list eases to its new height, and waits a
  moment before shrinking while you type
* Thu Dec 10 2026 andrej - 0.9.0-1
- Option to open on just the search bar, in the middle of the screen,
  growing up and down as results appear (show_most_used = false)
* Thu Dec 10 2026 andrej - 0.8.1-1
- Faster typing: a keystroke resolves in about 0.1 ms instead of 1.5
  (file search narrows as you type), only the visible result rows are
  laid out, and long subtitles are cut before layout
* Thu Dec 10 2026 andrej - 0.8.0-1
- A third less memory (packed file index, two malloc arenas); restarts
  into an updated binary when hidden; terminal apps open in the terminal
  chosen in settings; "kill <name>" lists the app's main process first;
  the first show after login is as fast as later ones
* Thu Dec 10 2026 andrej - 0.7.0-1
- Learns from Albert's history on the first start; Quit a running app
  from its action menu; one typo forgiven in app names; "100 eur" alone
  converts into the home currency; option to keep the last search;
  sentences starting with a program's name are no longer commands first
* Thu Dec 10 2026 andrej - 0.6.0-1
- Software renderer by default (faster start, less memory); app icons
  drawn ahead of time; matching files and GNOME Settings pages in the
  main search; works with the session PATH at login; service keeps
  launched apps; deeply nested input no longer crashes
* Thu Dec 10 2026 andrej - 0.5.0-1
- Media controls, SSH hosts, kill, caffeine, translate, Wikipedia,
  time/date and hashes; --settings and --setup; a terminal setting;
  faster first show; Clipboard Indicator history; reliable --quit
* Thu Dec 10 2026 andrej - 0.4.0-1
- Fix the background service starting unstyled; learn picks per query;
  faster file search; take over from Albert in setup

* Thu Nov 12 2026 andrej - 0.3.0-1
- Multi-provider AI models, keyring support, code block copy and faster indexing

* Wed Nov 11 2026 andrej - 0.2.0-1
- Initial package
