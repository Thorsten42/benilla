# benilla's `avian3d` fork — what differs from upstream, and how to check

Upstream: [`avianphysics/avian`](https://github.com/avianphysics/avian) (`avian3d`), MIT OR
Apache-2.0, version `0.8.0`, the version the workspace lock resolves to. Wired in through
`[patch.crates-io]` in the workspace root. The crate is copied from the cargo registry as published
(`src/`, `Cargo.toml`, `README.md`, the two licence files), except that the example, bench and
dev-dependency tables are dropped from `Cargo.toml` with their files. Every hunk is marked
`BENILLA:`.

## Why a fork exists at all

avian 0.8.0 is written for Bevy 0.20 and names two of its transform systems, which Bevy's main
branch, the one this workspace builds on, has joined into one. No avian release or branch follows
Bevy's main.

## The patch — `src/physics_transform/mod.rs`

`mark_dirty_trees` and `propagate_parent_transforms` become `propagate_transforms`, which marks and
propagates in one system. The order in the chain, and what is propagated, are the same.

## How to check

`diff -r <registry>/avian3d-0.8.0/src third_party/avian3d/src` shows the patch and nothing else.

## When to drop it

When an avian release takes the Bevy version this workspace builds on: delete this directory and
the `avian3d` line under `[patch.crates-io]`.
