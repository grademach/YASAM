PREFIX ?= $(HOME)/.local
ID = io.github.grademach.YASAM

APP = $(DESTDIR)$(PREFIX)/bin/yasam
DESKTOP = $(DESTDIR)$(PREFIX)/share/applications/$(ID).desktop
ICON = $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(ID).svg

.PHONY: build install uninstall

build:
	cargo build --release --locked

install: build
	install -Dm755 target/release/yasam "$(APP)"
	install -Dm644 data/$(ID).desktop "$(DESKTOP)"
	install -Dm644 data/icons/hicolor/scalable/apps/$(ID).svg "$(ICON)"

uninstall:
	rm -f "$(APP)" "$(DESKTOP)" "$(ICON)"
