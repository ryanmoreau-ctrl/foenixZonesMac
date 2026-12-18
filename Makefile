.PHONY: build app dmg installers install test run editor settings clean

export BUILD_DIR ?= $(or $(TMPDIR),/tmp)/foenixzones-build

build:
	cargo build --release

app:
	cargo run -p xtask -- app

# dist/foenixZones-<version>.dmg and .pkg (macOS 11+, universal when both
# aarch64-apple-darwin and x86_64-apple-darwin Rust targets are installed).
installers dmg:
	cargo run -p xtask -- installers

install:
	cargo run -p xtask -- install

test:
	cargo test

run:
	FOENIXZONES_DEBUG=1 cargo run --

editor:
	cargo run -- --editor

settings:
	cargo run -- --settings

clean:
	cargo clean
	rm -rf dist "$(BUILD_DIR)"
