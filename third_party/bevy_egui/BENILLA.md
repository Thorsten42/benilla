# benilla's `bevy_egui` fork — what differs from upstream, and how to check

Upstream: [`vladbat00/bevy_egui`](https://github.com/vladbat00/bevy_egui), MIT, version `0.43.2`,
the version the workspace lock resolves to. Wired in through `[patch.crates-io]` in the workspace
root. The crate is copied from the cargo registry as published (`src/`, `Cargo.toml`, `README.md`,
`LICENSE`), except that the example, test and dev-dependency tables are dropped from `Cargo.toml`
with their files. Every hunk in `src/` is marked `BENILLA:`.

## Why a fork exists at all

bevy_egui 0.43.2 is written for Bevy 0.20 on wgpu 30. This workspace builds on Bevy's main branch,
on wgpu 31, which no bevy_egui release or branch follows. The debug panel is its only user.

## The patch

- **`Cargo.toml`:** `encase` 0.13 and `wgpu-types` 31, the versions Bevy's main branch takes.
- **`src/input.rs`, `write_pointer_moved_and_button_messages_system`:** the window stream's cursor
  move is in physical pixels there, so the position is divided by the window's scale factor before
  egui's zoom.

## How to check

`diff -r <registry>/bevy_egui-0.43.2/src third_party/bevy_egui/src` shows the patch and nothing
else. By hand: with `WOW_PANEL=1` on a scaled display the panel's buttons light under the pointer.

## When to drop it

When a bevy_egui release takes the Bevy version this workspace builds on: delete this directory and
the `bevy_egui` line under `[patch.crates-io]`.
