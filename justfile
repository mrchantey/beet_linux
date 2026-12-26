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
	cargo test --features=cli,wayland {{args}}

# foot and weston-terminal in one page, and foot in the sandbox. Both must be
# installed. Leaves its pictures and trace in
# `target/wayland/`.
test-wayland-clients *args:
	cargo test --features=cli,wayland --lib -- real_clients --ignored {{args}}
