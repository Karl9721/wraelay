#!/bin/bash
# Builds the Path of Building program that comes with Wraelay: rusty-path-of-building v0.3.7,
# unchanged, with everything inside that can be, so it runs on any x86_64 Linux with glibc 2.31.
#
#   tools/build-pob.sh SOURCE_FOLDER OUTPUT_FILE
#
# SOURCE_FOLDER is downloaded if it does not exist. Needs git, cmake, a rustup toolchain, zig and
# cargo-zigbuild. This takes about an hour on four slow cores.
set -e
src=$(realpath -m "${1:?SOURCE_FOLDER is missing}") out=$(realpath -m "${2:?OUTPUT_FILE is missing}")
tools=$(dirname "$(realpath "$0")")
[ -d "$src" ] || git clone --depth 1 --branch v0.3.7 https://github.com/meehl/rusty-path-of-building "$src"
cd "$src"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$src/target}
export TARGET_LIBS=-lunwind
# Libraries of this computer must not be linked: other computers have other versions.
export AWS_LC_SYS_USE_SYSTEM=0 PKG_CONFIG_LIBDIR=/nonexistent PKG_CONFIG_PATH=
p=profile.small
set -- --config "$p.inherits=\"release\"" --config "$p.opt-level=\"s\"" --config "$p.lto=\"thin\"" \
  --config "$p.codegen-units=1" --config "$p.strip=true"
# What draws and computes is optimised for speed, the rest for size.
for crate in rusty-path-of-building parley swash skrifa harfrust fast_image_resize image png dds wgpu-core \
  wgpu-hal zune-jpeg image-webp fdeflate flate2 miniz_oxide mlua ahash; do
  set -- "$@" --config "$p.package.$crate.opt-level=3"
done
cargo zigbuild --profile small "$@" --target x86_64-unknown-linux-gnu.2.31 \
  --features vendored-lua,curl/static-curl,curl/static-ssl
mkdir -p "$(dirname "$out")"
python3 -I "$tools/neutral.py" "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/small/rusty-path-of-building" "$out" \
  "$src" "${CARGO_HOME:-$HOME/.cargo}" "${RUSTUP_HOME:-$HOME/.rustup}" "$HOME"
chmod 755 "$out"
