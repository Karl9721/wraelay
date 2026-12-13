#!/bin/bash
# Builds the static x86_64 binary. Needs: rustup toolchain with x86_64-unknown-linux-musl, zig, cargo-zigbuild.
set -e
cd "$(dirname "$0")/.."
# Messages about errors name source files. Without this the home folder of whoever builds would
# be readable in the program.
crates=${CARGO_HOME:-$HOME/.cargo} rust=${RUSTUP_HOME:-$HOME/.rustup}
for pair in "$HOME=/home" "$PWD=/wraelay" "$rust=/rustup" "$crates=/cargo"; do
  RUSTFLAGS+=" --remap-path-prefix=$pair"
  CFLAGS+=" -ffile-prefix-map=$pair"
done
export RUSTFLAGS CFLAGS
cargo zigbuild --release --target x86_64-unknown-linux-musl "$@"
