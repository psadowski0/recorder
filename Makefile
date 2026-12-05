PREFIX ?= $(HOME)/.local
DESTDIR ?=
CARGO ?= cargo
BIN := target/release/recorder

.PHONY: build test install uninstall clean

build:
	$(CARGO) build --release

test:
	$(CARGO) test

install: build
	install -Dm755 $(BIN) $(DESTDIR)$(PREFIX)/bin/recorder
	install -Dm644 share/recorder.desktop $(DESTDIR)$(PREFIX)/share/applications/recorder.desktop
	install -Dm644 share/recorder.svg $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/recorder.svg
	-gtk-update-icon-cache -f -t $(DESTDIR)$(PREFIX)/share/icons/hicolor >/dev/null 2>&1 || true
	-update-desktop-database $(DESTDIR)$(PREFIX)/share/applications >/dev/null 2>&1 || true

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/recorder
	rm -f $(DESTDIR)$(PREFIX)/share/applications/recorder.desktop
	rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/recorder.svg

clean:
	$(CARGO) clean
