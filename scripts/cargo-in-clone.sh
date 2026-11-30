#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Seifelden Abdelmonem
# SPDX-License-Identifier: 0BSD
#
# Run cargo in a clone of another project that lives inside this repo (scratch/ytm-rs).
#
# Why: normandy-shell's Cargo.toml lists "." as a workspace member, so cargo takes any
# Cargo.toml below it for a stray member of our workspace and refuses to build it. An empty
# [workspace] table in the clone's manifest makes the clone its own workspace. This script
# adds that table for one run and cuts the file back to its old size afterwards (also when
# cargo fails or is interrupted), so the line never lands in one of the clone's commits.
#
#   bash scripts/cargo-in-clone.sh scratch/ytm-rs check --locked --all-targets
#   bash scripts/cargo-in-clone.sh scratch/ytm-rs test --locked -- local
set -eu

[[ $# -ge 2 ]] || { echo "usage: $0 CLONE_DIR CARGO_SUBCOMMAND [ARGS...]" >&2; exit 1; }
manifest=$1/Cargo.toml
sub=$2
shift 2
[[ -f $manifest ]] || { echo "error: there is no $manifest" >&2; exit 1; }

if grep -q '^\[workspace\]' "$manifest"; then
    # The clone is a workspace of its own already: nothing to add or take out.
    cargo "$sub" --manifest-path "$manifest" "$@"
    exit
fi

size=$(stat -c %s "$manifest")
trap 'truncate -s "$size" "$manifest"' EXIT
printf '\n[workspace]\n' >> "$manifest"
cargo "$sub" --manifest-path "$manifest" "$@"
