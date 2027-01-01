# Standalone build. Package managers can override PREFIX and DESTDIR.
PREFIX ?= /usr/local
DESTDIR ?=
BUILD_DIR ?= build
QMAKE ?= qmake6
CARGO ?= cargo
PKG_CONFIG ?= pkg-config
QMLDIR ?= $(PREFIX)/lib/bingux/qml
# Where Cargo puts its output; package builders can point this at a shared target.
CARGO_TARGET ?= $(abspath $(BUILD_DIR))/cargo
# The prefix `make prefix` builds, and where `make packages` writes the packages (docs/packaging.md).
PREFIX_DIR ?= $(abspath prefix)
PACKAGE_DIR ?= $(abspath dist)
# lib or lib64: where the shell archive and QML plugins live under PREFIX.
LIBDIR_NAME ?= lib
CMAKE ?= cmake
USER_PREFIX ?= $(if $(XDG_DATA_HOME),$(XDG_DATA_HOME),$(HOME)/.local/share)/bingux
JOBS ?= 2
# Captures `layout-check` and `overflow-check` render at once.
LINT_JOBS ?= 4
VERSION ?= 0.1.0
OUTPUT ?= dist/bingux-$(VERSION).tar.xz
SHELL := /bin/bash
ROOT := $(abspath .)

.PHONY: check-static test-desktop test-desktop-fast test-desktop-fast all native shell shell-archive shell-plugins daemons bsm apps icons icons-check doctor doctor-build check check-session layout-check overflow-check copy-check pixel-check stability-check motion-check ui-motion state-check rules-check install install-user uninstall-user install-apps uninstall-apps install-bsm prefix packages package-check licenses source-archive preview
all: native shell shell-plugins daemons

# The shell's surfaces that are Gnoblin plugins: one library each (libbingux_shell_<name>.so), loaded by the compositor, which
# resolves the libraries each one records as NEEDED (libgnoblin-core.so.1, libgnoblin-std.so.1) from the Gnoblin it runs in.
# The link needs none of them installed: with GNOBLIN_PREFIX unset, the `gnoblin` crate links a generated stub that carries
# the same SONAME, and that is how the packages are built (the `bingux` package depends on `gnoblin`, which ships the real
# libraries). GNOBLIN_PREFIX (the prefix that holds bin/gnoblin and lib/libgnoblin-core.so.1; GNOBLIN_LIB_DIR when they are
# somewhere else, such as lib64) links the real libraries of that install instead.
# The names are SHELL_PLUGINS in scripts/install-shell.py.
SHELL_PLUGIN_CRATES ?= capture control-centre desktop-items dock emoji notifications osd search sidebar switcher top-bar wallpaper window-frames window-tools
GNOBLIN_LIB_DIR ?= $(if $(GNOBLIN_PREFIX),$(GNOBLIN_PREFIX)/lib)
GNOBLIN_LINK_ENV = $(if $(GNOBLIN_LIB_DIR),GNOBLIN_CORE_LIB_DIR='$(GNOBLIN_LIB_DIR)' GNOBLIN_STD_LIB_DIR='$(GNOBLIN_LIB_DIR)' GNOBLIN_SERVICES_LIB_DIR='$(GNOBLIN_LIB_DIR)')
shell-plugins:
	$(GNOBLIN_LINK_ENV) \
		$(CARGO) build --locked --release -j $(JOBS) --manifest-path shell/Cargo.toml $(addprefix -p bingux-shell-,$(SHELL_PLUGIN_CRATES) client) --target-dir $(CARGO_TARGET)

native: $(BUILD_DIR)/bingux-image-clipboard
	mkdir -p $(BUILD_DIR)/text $(BUILD_DIR)/effects $(BUILD_DIR)/wayland-sync
	cd $(BUILD_DIR)/text && $(QMAKE) $(ROOT)/native/text-layout/text-layout.pro && $(MAKE)
	cd $(BUILD_DIR)/effects && $(QMAKE) $(ROOT)/native/effects/effects.pro && $(MAKE)
	cd $(BUILD_DIR)/wayland-sync && $(QMAKE) $(ROOT)/native/wayland-sync/sync.pro && $(MAKE)
	$(CC) -std=c11 -D_POSIX_C_SOURCE=200809L -O2 -Wall -Wextra -Werror helpers/audio-meter/main.c $(CFLAGS) $(LDFLAGS) -o $(BUILD_DIR)/bingux-audio-meter $$($(PKG_CONFIG) --cflags --libs libpulse)

# bingux-shell: Quickshell (pinned submodule, Bingux patches applied) built
# into one binary, plus the packed QML archive it runs.
shell: shell-archive
	$(CMAKE) -G Ninja -S shell/runtime -B $(BUILD_DIR)/bingux-shell -DCMAKE_BUILD_TYPE=RelWithDebInfo -DCMAKE_SKIP_RPATH=ON -DBINGUX_LIBDIR=$(LIBDIR_NAME) -DBINGUX_SHELL_VERSION=$(VERSION)
	$(CMAKE) --build $(BUILD_DIR)/bingux-shell --parallel $(JOBS)

shell-archive:
	python3 scripts/pack-shell.py --version $(VERSION) $(BUILD_DIR)/bingux-shell.sxa

$(BUILD_DIR)/bingux-image-clipboard: helpers/image-clipboard/main.c helpers/image-clipboard/ext-data-control-v1.xml
	mkdir -p $(BUILD_DIR)
	wayland-scanner client-header helpers/image-clipboard/ext-data-control-v1.xml $(BUILD_DIR)/ext-data-control-v1-client-protocol.h
	wayland-scanner private-code helpers/image-clipboard/ext-data-control-v1.xml $(BUILD_DIR)/ext-data-control-v1-protocol.c
	$(CC) -std=c11 -D_POSIX_C_SOURCE=200809L -O2 -Wall -Wextra -Werror helpers/image-clipboard/main.c $(BUILD_DIR)/ext-data-control-v1-protocol.c -I$(BUILD_DIR) $(CFLAGS) $(LDFLAGS) -o $@ $$($(PKG_CONFIG) --cflags --libs wayland-client)

# The Rust programs. Each crate has its own Cargo.lock, so each is built on its own.
# bingux-settings, bingux-files, bingux-weather, bingux-media, bingux-preview, bingux-calendar and
# bingux-taxonomy are the Freya applications (bingux-media links libmpv: libmpv-dev to build);
# bingux-preview-host is the helper process Files and Preview run to play films and songs, render PDFs
# and decode HEIF, AVIF and camera pictures (GStreamer, poppler and libheif stay out of the applications);
# bingux-effects is the sound-effects engine; it hosts published LV2 and LADSPA plugins and ships none of its own.
# `apps` builds the applications and what Settings runs (bingux-config, the effects
# engine); `daemons` adds the search and status daemons, the privileged helper, the
# session manager, the portal backend and the lock screen (`bingux-lock`, shell/lock: a Rust
# program that draws with bingux-ui and checks the password with PAM, which it opens at run time) and the bsm greeter
# (`bingux-bsm-greeter`, shell/greeter: a layer-shell client that draws with bingux-ui and talks to bsm).
apps:
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path crates/config/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path services/audio-effects/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/settings/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/files/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/calculator/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/weather/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/text-editor/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/media/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/preview/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/calendar/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path services/preview-host/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path apps/taxonomy/Cargo.toml --target-dir $(CARGO_TARGET)

daemons: apps
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path services/helper/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path services/searchd/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path services/statusd/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path services/session/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path services/portal/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path shell/lock/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path shell/greeter/Cargo.toml --target-dir $(CARGO_TARGET)

# bsm, the Bingux Session Manager: the system compositor, its root helper, the bridge to a hosted
# Gnoblin and the image converter. Not part of `all`: it needs the seat, input, GBM, PipeWire and
# PAM development files, which a shell and apps build does not. `make prefix` builds it.
# Production build: no `test-auth` or `test-pattern` feature, so no mock login and no generated frames.
bsm:
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path bsm/core/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path bsm/helper/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path bsm/host/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) build --locked --release -j $(JOBS) --manifest-path bsm/appearance/Cargo.toml --target-dir $(CARGO_TARGET)

# Compile the icon sources (scripts/icons/src) into the bingux-ui icons and the
# shell's copy. Needs uv: the script declares its own packages. map-fork.py first
# writes the one-line sources from scripts/icons/labels.tsv. colour.py compiles the
# colour file and folder icons (scripts/icons/colour) into crates/ui/icons/colour.
icons:
	scripts/icons/map-fork.py
	scripts/icons/build.py
	scripts/icons/colour.py

# Sources match labels.tsv, sources are valid, output is current, and every icon
# meets the size, centre, crispness and symmetry rules (docs/bingux-ui.md, Icons).
icons-check:
	scripts/icons/map-fork.py --check
	scripts/icons/build.py --check
	scripts/icons/colour.py --check
	scripts/icons/golden.py

doctor-build:
	python3 scripts/check-dependencies.py --qmake '$(QMAKE)' --cargo '$(CARGO)' --cc '$(CC)' --cmake '$(CMAKE)' --pkg-config '$(PKG_CONFIG)'

doctor:
	python3 scripts/check-dependencies.py --install-user --qmake '$(QMAKE)' --cargo '$(CARGO)' --cc '$(CC)' --cmake '$(CMAKE)' --pkg-config '$(PKG_CONFIG)'

# The packages, from one prefix. `prefix` builds all of Bingux into $(PREFIX_DIR) with this machine's
# toolchain and libraries (scripts/build-prefix.sh), and `packages` runs pkgsmith on that folder
# (scripts/build-packages.sh). Nothing else builds a package. docs/packaging.md.
prefix:
	PREFIX_DIR='$(PREFIX_DIR)' CARGO_TARGET='$(CARGO_TARGET)' BUILD_DIR='$(BUILD_DIR)' JOBS='$(JOBS)' VERSION='$(VERSION)' bash scripts/build-prefix.sh

# What a devkit preview ships (shell plugins, lock screen, services, Calendar, Files, Settings), built at once and collected
# in PREVIEW_DIR. CONTRIBUTING.md, "Preview builds".
PREVIEW_DIR ?= $(abspath preview)
preview:
	CARGO_TARGET_DIR='$(CARGO_TARGET)-preview' bash scripts/build-preview.sh '$(PREVIEW_DIR)'

packages:
	PREFIX_DIR='$(PREFIX_DIR)' PACKAGE_DIR='$(PACKAGE_DIR)' VERSION='$(VERSION)' bash scripts/build-packages.sh

# Checks the pkgsmith scripts, the units, the desktop entries and the AppStream files without building.
package-check:
	python3 tests/packaging.py

# The licences of the Rust crates linked into each program, for the packages.
licenses:
	python3 scripts/cargo-licenses.py --out '$(BUILD_DIR)/licenses'

# Renders every Settings page, popup and taxonomy page headlessly (no compositor,
# fixed fakes for the machine's data) and fails on a layout defect or on text that
# overflows under pseudo-localised strings, 200 % text scale and very long data.
# Each builds the snapshot binaries first (a no-op when they are current). The
# findings and the ALLOWED lists are described in docs/bingux-ui.md, "Layout checks".
# --rtl captures everything a second time right to left and fails on a box that is not
# the reflection of where it is left to right (design/rtl.md).
layout-check:
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/layout-lint.py --build --parity --rtl --jobs $(LINT_JOBS)

overflow-check:
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/overflow-check.py --build --jobs $(LINT_JOBS)

# Drives every Settings page, popup, taxonomy page and the Files window headlessly:
# points at, presses and focuses each interactive node and renders every state,
# tabs through the page and back, walks every menu by key, and reads the cursor
# over each control. Fails on a control with no hover, pressed or focus look, a
# clipped ring, a touch target under 44 px at 390x800, a control under a resize
# handle, a Tab trap or the wrong cursor. The rules and the ALLOW lists are in
# docs/bingux-ui.md, "State checks".
state-check:
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/state-check.py --build --jobs $(LINT_JOBS)

# Copy: the written rules about words (percent signs, "show more", filler, subtitles that
# restate their title, three dots for an ellipsis) over the source strings and the text of
# every capture. docs/bingux-ui.md, "Copy checks".
copy-check:
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/copy-lint.py --build --jobs $(LINT_JOBS)

# Pixels: text contrast measured on the PNG of every page, popup and taxonomy state, and a
# visible border or shadow on all four sides of every popup, dialog and menu card, in both
# schemes and at 1x and 2x. docs/bingux-ui.md, "Pixel checks".
pixel-check:
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/pixel-check.py --build --jobs $(LINT_JOBS)

# Stability: the first frame of every page, popup, taxonomy page and Files state against the
# settled one, and the scroll offset kept through a push and pop, a tab switch and a data
# refresh. docs/bingux-ui.md, "Stability checks".
stability-check:
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/structure-stability.py --build --jobs $(LINT_JOBS)
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/scroll-continuity.py --jobs $(LINT_JOBS)

# Motion: loops run and nothing else moves, animated numbers roll, a close is its open
# mirrored, and every page mounts inside its frame budget (report and warn on a noisy
# runner: BINGUX_FRAME_GATE=report). docs/bingux-ui.md, "Motion checks".
motion-check:
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/loop-check.py --all
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/number-roll-check.py
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/nav-slide.py
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/frame-gate.py

# In-motion: every control of bingux-ui that moves, stepped one 16 ms frame at a time, at scale 1
# and 2, in both schemes, under toggle spam, interrupted and interleaved input and reduced motion
# (crates/ui/src/motion_stress, the older frame-by-frame suites it builds on), then the probes that
# watch a running app move. What it proves and what it cannot see: docs/bingux-ui.md, "In-motion
# tests"; the control-by-control matrix: design/ui-motion-coverage.md.
UI_MOTION_TESTS = motion_stress page_motion_tests sheet_motion_frame_tests reveal_frames \
	icon_morph_tests animated_number_tests progress_tests ring_anim_tests tooltip_tests \
	sortable_tests slide_users_tests menu_first_frame_tests notice_tests expander_tests
ui-motion:
	$(CARGO) test --locked --manifest-path crates/ui/Cargo.toml --features testing --target-dir '$(CARGO_TARGET)' --lib -- $(UI_MOTION_TESTS)
	$(MAKE) motion-check stability-check
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/focus-ring-check.py --build --jobs $(LINT_JOBS)
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/tooltip-check.py --build --jobs $(LINT_JOBS)

# The report on top of the checks above: it calls the same scripts (one at a time, through
# scripts/app_env.py), reads from the checks which rule IDs each one holds, and writes the state of
# every rule of design/rules.json (passing, failing, not run, unenforced) to design/rules-report.md
# and .json. ARGS passes options through:
#   make rules-check ARGS=--offline          the checks that need no app, report kept out of design/
#   make rules-check ARGS="--only ui-lint,copy-lint"
#   make rules-check ARGS="--reuse /var/tmp/rules-check/latest --strict"
# Exit status is 1 while a rule is failing. `check` does not call it: `check` already runs the
# checks and fails on their findings; this adds the per-rule report (design/rules-checks.md).
rules-check:
	CARGO_TARGET_DIR='$(CARGO_TARGET)' python3 scripts/rules-check.py --jobs $(JOBS) $(ARGS)

check: doctor-build native daemons
	$(MAKE) check-static test-desktop-fast
	cd $(BUILD_DIR)/text && $(QMAKE) $(ROOT)/native/text-layout/spacing-test.pro -o Makefile.tests && $(MAKE) -f Makefile.tests
	QT_QPA_PLATFORM=offscreen $(BUILD_DIR)/text/spacing-test
	$(CARGO) test --locked --manifest-path crates/config/Cargo.toml --target-dir $(CARGO_TARGET)
	BINGUX_CONFIG_BIN=$(CARGO_TARGET)/release/bingux-config python3 tests/bingux-config.test.py
	$(CARGO) test --locked --manifest-path services/helper/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) test --locked --manifest-path services/searchd/Cargo.toml --lib
	$(CARGO) test --locked --manifest-path crates/files/Cargo.toml
	$(CARGO) test --locked --manifest-path crates/calc/Cargo.toml
	$(CARGO) test --locked --manifest-path crates/preview-core/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) test --locked --manifest-path services/preview-host/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) test --locked --manifest-path apps/preview/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) test --locked --manifest-path crates/search/Cargo.toml
	$(CARGO) test --locked --manifest-path crates/data-usage/Cargo.toml
	$(CARGO) test --locked --manifest-path crates/system/Cargo.toml
	$(CARGO) test --locked --manifest-path crates/sni/Cargo.toml
	$(CARGO) test --locked --manifest-path crates/statusd-client/Cargo.toml
	$(CARGO) test --locked --manifest-path crates/text/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) test --locked --manifest-path apps/text-editor/Cargo.toml --target-dir $(CARGO_TARGET)
	$(CARGO) test --locked --manifest-path apps/taxonomy/Cargo.toml --target-dir $(CARGO_TARGET)
	$(MAKE) layout-check overflow-check state-check
	$(MAKE) copy-check pixel-check stability-check motion-check
	$(CARGO) test --locked --manifest-path crates/ui/Cargo.toml --features testing --target-dir $(CARGO_TARGET) --lib
	$(CARGO) test --locked --manifest-path services/statusd/Cargo.toml
	$(CARGO) test --locked --manifest-path services/session/Cargo.toml
	$(CARGO) test --locked --manifest-path services/portal/Cargo.toml --target-dir $(CARGO_TARGET)
	python3 tests/shortcut-reload.py
	python3 tests/gnoblin-menu-focus.py
	BINGUX_STATUSD_BIN=$(CARGO_TARGET)/release/bingux-statusd python3 tests/audio-osd-feedback.py
	python3 tests/bsm-greeter-progress.test.py
	python3 tests/bsm-lock-binding.py
	$(MAKE) check-session
	python3 tests/install-dependencies.py
	$(MAKE) package-check
	python3 tests/standalone-install.py

# The checks that build nothing and start no program: lints, the taxonomy and layout contracts, the
# QML module list and the JavaScript unit tests. `make check` runs them first; CI runs them alone.
check-static:
	python3 scripts/ui-lint.py
	python3 scripts/ui-lint.py --self-test
	python3 scripts/taxonomy-check.py
	python3 scripts/ftl-check.py
	python3 scripts/ftl-check.py --self-test
	python3 tests/app-env.test.py
	python3 tests/frame-walk.test.py
	python3 tests/rules-check.test.py
	python3 tests/lock-contract.test.py
	python3 tests/lock-binary.test.py
	python3 tests/greeter-contract.test.py
	python3 tests/qmldir-complete.py --self-test
	python3 tests/qmldir-complete.py
	node --test tests/bsm-session.test.mjs tests/bsm-readiness.test.mjs tests/desktop-layout.test.mjs tests/control-layout.test.mjs

# The login greeter (QML, driven with the built bingux-shell) and the bsm greeter
# (`bingux-bsm-greeter`, against the fake bsm control server), in headless Sway. Needs sway,
# grim and wtype. shell-archive.py installs the build into a scratch prefix and runs the
# production greeters from the packed archive. The lock screen is a Rust program with its own session
# suite, tests/desktop/lock-session.sh.
SHELL_BIN = $(abspath $(BUILD_DIR))/bingux-shell/quickshell/src/bingux-shell
check-session: native daemons shell
	mkdir -p $(BUILD_DIR)/qml/Bingux/Wayland
	cp $(BUILD_DIR)/wayland-sync/libbinguxwaylandsync.so native/wayland-sync/qmldir $(BUILD_DIR)/qml/Bingux/Wayland/
	QS_TEST_BIN=$(SHELL_BIN) BINGUX_SESSION_BIN=$(CARGO_TARGET)/release/bingux-session python3 tests/greeter-ui.py
	BINGUX_BSM_GREETER_BIN=$(CARGO_TARGET)/release/bingux-bsm-greeter python3 tests/bsm-greeter-session.py
	QS_TEST_BIN=$(SHELL_BIN) python3 tests/identify.py
	QS_TEST_BIN=$(SHELL_BIN) python3 tests/pad-help.py
	QS_TEST_BIN=$(SHELL_BIN) python3 tests/bsm-shell-integration.py
	QUICKSHELL_BIN=$(SHELL_BIN) bash tests/search-command.sh
	python3 tests/shell-archive.py --build-dir $(BUILD_DIR)

# OS_IMAGE=1 adds the login screen of Bingux OS (greeter programs, greetd, polkit and tmpfiles files).
# The distro/ packages build with it; the `bingux` package for Fedora, Debian and Arch does not.
OS_IMAGE ?=
install:
	python3 scripts/install-shell.py --prefix '$(PREFIX)' --destdir '$(DESTDIR)' --build-dir '$(BUILD_DIR)' --qml-dir '$(QMLDIR)' --cargo-dir '$(CARGO_TARGET)' $(if $(OS_IMAGE),--os-image)

# The system files of bsm (units, accounts, bus and polkit policy, PAM services) and its programs.
# Bingux OS only: no package for ordinary distributions includes them. Needs `make bsm`.
# PREFIX must be /usr; docs/bsm/packaging.md lists what it installs.
install-bsm:
	bash scripts/install-bsm.sh --prefix '$(PREFIX)' --destdir '$(DESTDIR)' --cargo-dir '$(CARGO_TARGET)'

install-user: doctor all
	python3 scripts/install-shell.py --user --prefix '$(USER_PREFIX)' --build-dir '$(BUILD_DIR)' --qml-dir '$(USER_PREFIX)/lib/bingux/qml' --cargo-dir '$(CARGO_TARGET)'

uninstall-user:
	python3 scripts/install-shell.py --user --uninstall --prefix '$(USER_PREFIX)'

# Settings, Files, Preview and Taxonomy only, for your user: no shell, no session change.
# APPS_PREFIX is the folder that gets bin/, share/ and lib/ (default ~/.local).
APPS_PREFIX ?= $(HOME)/.local
install-apps: apps
	python3 scripts/install-shell.py --apps --prefix '$(APPS_PREFIX)' --cargo-dir '$(CARGO_TARGET)'

uninstall-apps:
	python3 scripts/install-shell.py --apps --uninstall --prefix '$(APPS_PREFIX)'

source-archive:
	bash scripts/make-source-archive.sh '$(VERSION)' '$(OUTPUT)'

# The desktop tests (docs/desktop-testing.md): the isolated Gnoblin + Bingux desktop,
# the headless app probes and the harness's own tests. ARGS are pytest arguments, for
# example ARGS='-m fast' or ARGS='session/test_dock.py -k close'.
test-desktop:
	cd tests/desktop && PYTHONDONTWRITEBYTECODE=1 python3 -m pytest $(ARGS)

# The part that needs no compositor and no built program.
test-desktop-fast:
	cd tests/desktop && PYTHONDONTWRITEBYTECODE=1 python3 -m pytest -m fast $(ARGS)

.PHONY: lint format
# ARGS="--files path ..." limits the check or format operation.
lint:
	./scripts/quality.sh lint $(ARGS)

format:
	./scripts/quality.sh format $(ARGS)
