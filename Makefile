PREFIX ?= $(HOME)/.local
DESTDIR ?=
ZIG ?= zig
ARGS ?= uninstall

BINDIR := $(DESTDIR)$(PREFIX)/bin

.PHONY: build run install remove test clean

build:
	$(ZIG) build -Drelease=true

run: build
	./zig-out/bin/mt $(ARGS)

install:
	$(ZIG) build -Drelease=true --prefix $(DESTDIR)$(PREFIX)

remove:
	rm -f $(BINDIR)/mt $(BINDIR)/malta

test:
	$(ZIG) build test

clean:
	rm -rf zig-out .zig-cache
