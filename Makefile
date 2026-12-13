PREFIX ?= $(HOME)/.local
BINDIR = $(PREFIX)/bin
APPDIR = $(PREFIX)/share/applications
ICONDIR = $(PREFIX)/share/icons/hicolor/scalable/apps
SYSTEMDUSERDIR = $(PREFIX)/share/systemd/user
# e.g. `make FEATURES=layer-shell install` for Sway, Hyprland, Niri or KDE.
FEATURES ?=

.PHONY: build test lint smoke install uninstall

build:
	cargo build --release $(if $(FEATURES),--features $(FEATURES))

test:
	cargo test

lint:
	cargo clippy --all-targets -- -D warnings
	cargo clippy --all-targets --features ui-test -- -D warnings

# Drives the real UI in a headless compositor (needs mutter).
smoke:
	scripts/ui-smoke.sh

# Every file is written next to its place and renamed over it, and left
# alone when unchanged. GNOME Shell re-reads the applications folder on
# each change, and reading a desktop entry while it is being rewritten in
# place crashed it (gnome-menus, GNOME 48), ending the session.
install: build
	install -d $(DESTDIR)$(BINDIR) $(DESTDIR)$(APPDIR) $(DESTDIR)$(ICONDIR) $(DESTDIR)$(SYSTEMDUSERDIR)
	install -m755 target/release/poppi_launcher $(DESTDIR)$(BINDIR)/.poppi_launcher.new
	scripts/replace-if-changed $(DESTDIR)$(BINDIR)/.poppi_launcher.new $(DESTDIR)$(BINDIR)/poppi_launcher
	# Full path: the session's PATH often lacks ~/.local/bin.
	sed "s|^Exec=poppi_launcher|Exec=$(BINDIR)/poppi_launcher|" data/com.poppi.launcher.desktop > $(DESTDIR)$(APPDIR)/.com.poppi.launcher.desktop.new
	scripts/replace-if-changed $(DESTDIR)$(APPDIR)/.com.poppi.launcher.desktop.new $(DESTDIR)$(APPDIR)/com.poppi.launcher.desktop
	install -m644 data/com.poppi.launcher.svg $(DESTDIR)$(ICONDIR)/.com.poppi.launcher.svg.new
	scripts/replace-if-changed $(DESTDIR)$(ICONDIR)/.com.poppi.launcher.svg.new $(DESTDIR)$(ICONDIR)/com.poppi.launcher.svg
	sed "s|@BINDIR@|$(BINDIR)|g" data/poppi-launcher.service > $(DESTDIR)$(SYSTEMDUSERDIR)/.poppi-launcher.service.new
	scripts/replace-if-changed $(DESTDIR)$(SYSTEMDUSERDIR)/.poppi-launcher.service.new $(DESTDIR)$(SYSTEMDUSERDIR)/poppi-launcher.service

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/poppi_launcher
	rm -f $(DESTDIR)$(APPDIR)/com.poppi.launcher.desktop
	rm -f $(DESTDIR)$(ICONDIR)/com.poppi.launcher.svg
	rm -f $(DESTDIR)$(SYSTEMDUSERDIR)/poppi-launcher.service
