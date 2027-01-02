# beet_linux workflows.

# `rustfmt.toml` uses nightly-only options, so formatting needs a nightly
# toolchain. Pinned to match `../beet` so both trees format identically;
# bump the two together.
fmt-toolchain := 'nightly-2026-07-02'

# List recipes.
default:
	@just --list

#     just cli --help
#
# This repo's beet cli: the stock runner plus `LinuxPlugin`, serving `main.bsx`.
cli *args:
	cargo run --features=cli -- {{args}}

# The desktop, `examples/desktop`, in a window: terminals, pages and programs
# with windows of their own.
desktop *args:
	cargo run --features=desktop -- --entry=examples/desktop --server=window,wayland {{args}}

# Format with the pinned nightly. Never `cargo fmt`.
fmt *args:
	#!/usr/bin/env bash
	set -euo pipefail
	# bare `cargo fmt` on stable silently drops every nightly-only option in
	# `rustfmt.toml`, reformatting the whole tree into a huge bogus diff.
	rustup toolchain list | grep -q '^{{ fmt-toolchain }}' \
		|| rustup toolchain install {{ fmt-toolchain }} --profile minimal --component rustfmt
	# `-p`, not `--all`: `--all` also formats path dependencies, ie `../beet`
	cargo +{{ fmt-toolchain }} fmt -p beet_linux {{ args }}

# The native suite (the beet harness; pass `--snap` to update snapshots).
test *args:
	cargo test --features=desktop {{args}}
	# the runtime a night releases for a login session, as it is built for that
	cargo test --no-default-features --features=login_session {{args}}
	# what an image with a screen is built with, its page the cpu's to show
	cargo check --features=cli,display
	# last, so a machine lacking what it needs has the rest of its answers
	just test-desktop-window

# A page by this machine's own gpu, on its own screen: `arch/screen-here.sh`,
# which takes the screen from the desktop for about half a minute.
screen-here *args:
	cargo build --release --features=cli,gpu_screen
	arch/screen-here.sh target/release/beet-linux {{args}}

# foot and weston-terminal in one page, and foot in the sandbox. Both must be
# installed. Leaves its pictures and trace in `target/wayland/`.
test-wayland-clients *args:
	cargo test --features=cli,wayland --lib -- real_clients --ignored {{args}}

# The desktop in a window of a virtual display, typed into and pressed, then a
# program's frames on a gpu, read back and timed, all as `just desktop` builds it.
# Fails naming what the machine lacks, skipping nothing. Leaves its pictures in
# `target/desktop/`, the costs in `target/desktop-costs.txt`.
test-desktop-window *args: _desktop-window-tools
	#!/usr/bin/env bash
	set -euo pipefail
	mkdir -p target
	# a suite whose tests were all renamed or left out passes, having run none
	ran() {
		"$@" 2>&1 | tee target/desktop-window.log
		[[ -n "{{args}}" ]] || ! grep -q 'no tests ran' target/desktop-window.log \
			|| { echo "the desktop's window was not tested, no test ran" >&2; exit 1; }
	}
	ran env -u WAYLAND_DISPLAY xvfb-run -a -s '-screen 0 1600x1000x24' \
		cargo test --profile=dev --features=desktop --test desktop_window -- desktop_window --include-ignored --test-threads=1 {{args}}
	ran cargo test --profile=dev --features=desktop --lib -- gpu_frames --include-ignored {{args}}

# Every tool and library `test-desktop-window` needs, each missing one named with the package
# holding it on Arch and on Debian. The gpu adapter it also needs, a software one
# doing, is any Vulkan driver this machine has.
_desktop-window-tools:
	#!/usr/bin/env bash
	set -euo pipefail
	missing=()
	needs() { command -v "$1" >/dev/null || missing+=("$1: pacman's $2, apt's $3"); }
	needs foot foot foot
	needs xvfb-run xorg-server-xvfb xvfb
	needs xdotool xdotool xdotool
	needs import imagemagick imagemagick
	needs pgrep procps-ng procps
	# what a window loads of X as it opens, which no package of its own asks for
	libraries=$(PATH=$PATH:/sbin:/usr/sbin ldconfig -p)
	loads() { [[ $libraries == *"$1"* ]] || missing+=("$1: pacman's $2, apt's $3"); }
	loads libxkbcommon-x11.so.0 libxkbcommon-x11 libxkbcommon-x11-0
	loads libXcursor.so.1 libxcursor libxcursor1
	loads libXi.so.6 libxi libxi6
	compgen -G '/usr/share/vulkan/icd.d/*.json' >/dev/null \
		|| compgen -G '/etc/vulkan/icd.d/*.json' >/dev/null \
		|| [[ -n "${VK_DRIVER_FILES:-${VK_ICD_FILENAMES:-}}" ]] \
		|| missing+=("a Vulkan driver: pacman's vulkan-swrast, apt's mesa-vulkan-drivers")
	((${#missing[@]})) || exit 0
	echo "the desktop's window was not tested, this machine lacks:" >&2
	printf -- '- %s\n' "${missing[@]}" >&2
	exit 1
