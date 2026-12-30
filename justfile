# beet_linux workflows.

# `rustfmt.toml` uses nightly-only options, so formatting needs a nightly
# toolchain. Pinned to match `../beet` so both trees format identically;
# bump the two together.
fmt-toolchain := 'nightly-2026-07-02'

# a recipe passing `"$@"` keeps each argument as it was quoted, so a line typed in a guest runs in
# no shell here
set positional-arguments

# List recipes.
default:
	@just --list

#     just cli --help
#
# This repo's beet cli: the stock runner plus `LinuxPlugin`, serving `main.bsx`.
cli *args:
	cargo run --features=cli -- "$@"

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
# program's frames on a gpu, read back and timed, all as `just desktop` builds it. Needs
# `foot`, `xvfb-run`, `xdotool`, ImageMagick and a gpu adapter, `lavapipe`
# doing (`mesa-vulkan-drivers`). Leaves its pictures in `target/desktop/`, the
# costs in `target/desktop-costs.txt`.
test-desktop-window *args:
	env -u WAYLAND_DISPLAY xvfb-run -a -s '-screen 0 1600x1000x24' \
		cargo test --profile=dev --features=desktop --test desktop_window -- --include-ignored {{args}}
	cargo test --profile=dev --features=desktop --lib -- gpu_frames --include-ignored {{args}}
