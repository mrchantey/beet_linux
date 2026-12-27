# beet_linux

Linux image and board tooling for Beet

## Context

This repository builds on Beet, which sits beside it at `../beet`. Before working here, read `../beet/AGENTS.md` whole and the descriptions of Beet's skills, `../beet/.agents/skills/*/SKILL.md`, and follow them, and every skill that applies, as if working in Beet, as Beet's own instructions build on the global ones. This file holds only what differs here, and wins where the two conflict.

## Linux boards

- Keep board inputs and quirks under `boards/<name>/`, image policy under `images/` and host workflows in BSX. A board selects an existing Beet runtime platform, never a new platform per board.
- No implicit writes to hardware. Identify the target, preview the change and require explicit approval before writing media. Keep raw captures, images, identifiers, credentials and recovery material out of Git.
- Choosing or assessing a device for a new board: the `board-scout` skill.

- Whatever an image runs is behind no feature or its own, and whatever builds an image is behind `tools`: a runtime is built with the defaults off.
- The screen, seat and input drivers: `src/display/mod.rs`

## Wayland clients

- Programs drawing through Wayland, shown in a page as views, what is served to them and what is not: `src/wayland/mod.rs`. All of it is behind the `wayland` feature, so the host tool builds with no server.
- What a person has installed, opened in a workspace: `src/applications/mod.rs`
- Beet as an Arch machine's desktop, its Pacman package and the guest that proves it: `arch/README.md`

## Commands

- `just cli <args>`: this repo's beet binary, the stock runner plus `LinuxPlugin`, serving `main.bsx`
- `just test`: the native suite, the Wayland server's and a page on a screen included, whose libraries README.md names
- `just test-wayland-clients`: `foot` and `weston-terminal` in one page, leaving pictures
- `just fmt`: the pinned nightly format
