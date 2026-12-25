#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/dev-env.sh
for tool in rustup cargo pkg-config c++ ld.lld; do
    command -v "$tool" >/dev/null || { echo "Missing $tool; install the development prerequisites in docs/development.md." >&2; exit 1; }
done
rustup show
# Name the pinned toolchain: cargo install warns when the toolchain file picks it.
toolchain=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
# Replaces another version too. CI's cache restores only the program, without
# Cargo's record of it, so Cargo overwrites it only with --force.
[[ $(cargo llvm-cov --version 2>/dev/null) == 'cargo-llvm-cov 0.9.4' ]] ||
    cargo "+$toolchain" install cargo-llvm-cov --version 0.9.4 --locked --force
printf 'Development toolchain ready. Run scripts/verify.sh full.\n'
