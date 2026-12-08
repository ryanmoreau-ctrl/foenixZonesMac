.PHONY: deps app dmg installers install test run editor settings clean

PYTHON ?= python3
# Universal2 python.org Python that gets bundled into the app (build machine only).
BUNDLE_PYTHON ?= /Library/Frameworks/Python.framework/Versions/Current/bin/python3
export BUILD_DIR ?= $(or $(TMPDIR),/tmp)/foenixzones-build

deps:
	$(PYTHON) -m pip install --user pyobjc-core pyobjc-framework-Cocoa pyobjc-framework-Quartz pyobjc-framework-ApplicationServices

app:
	PYTHON=$(BUNDLE_PYTHON) bash packaging/build-app.sh

# dist/foenixZones-<version>.dmg and .pkg: universal (Apple Silicon + Intel), macOS 11+,
# nothing needs to be installed on the target Mac.
installers dmg:
	PYTHON=$(BUNDLE_PYTHON) bash packaging/build-dmg.sh

install: app
	rm -rf /Applications/foenixZones.app
	ditto "$(BUILD_DIR)/foenixZones.app" /Applications/foenixZones.app
	@echo "Installed /Applications/foenixZones.app - open it, then grant Accessibility access when asked."

test:
	$(PYTHON) -m unittest discover -s tests -v

run:
	FOENIXZONES_DEBUG=1 $(PYTHON) bin/foenixzones

editor:
	$(PYTHON) bin/foenixzones-editor

settings:
	$(PYTHON) bin/foenixzones-settings

clean:
	rm -rf dist "$(BUILD_DIR)"
	find . -name __pycache__ -type d -prune -exec rm -rf {} +
