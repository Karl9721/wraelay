#!/bin/bash
# Makes the archive for other people: dist/wraelay-VERSION-linux-x86_64.tar.xz
#
#   tools/package.sh PATH_OF_BUILDING_PROGRAM
#
# PATH_OF_BUILDING_PROGRAM comes from tools/build-pob.sh or from an older archive.
set -e -o pipefail
cd "$(dirname "$0")/.."
pob=$(realpath "${1:?PATH_OF_BUILDING_PROGRAM is missing}")
tools/build.sh
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
program=${CARGO_TARGET_DIR:-target}/x86_64-unknown-linux-musl/release/wraelay
[ "$("$program" version)" = "wraelay $version" ]
name=wraelay-$version-linux-x86_64
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
mkdir "$out/$name"
install -m 755 "$program" "$out/$name/wraelay"
install -m 755 "$pob" "$out/$name/rusty-path-of-building"
cp -r README.md LICENSE licences docs "$out/$name/"
mkdir "$out/$name/source"
cp -r Cargo.toml Cargo.lock .gitignore src assets data tools "$out/$name/source/"
find "$out" -name __pycache__ -prune -exec rm -rf {} +
# The archive is for strangers: nothing in it may name the person or the computer that made it.
for word in "$HOME" "$(id -un)" "$(getent passwd "$(id -u)" | cut -d: -f5 | cut -d, -f1)" "$(uname -n)" $PRIVATE_WORDS; do
  [ ${#word} -ge 3 ] || continue
  { grep -raliF -- "$word" "$out" || true; } | while read -r f; do
    # The public address of the project may contain the name of its account.
    ! sed 's#github\.com/[A-Za-z0-9-]*/wraelay##g' "$f" | grep -aiF -- "$word" > /dev/null || { echo "$f contains \"$word\"" >&2; exit 1; }
  done
done
mkdir -p dist
tar -C "$out" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(stat -c %Y Cargo.lock)" -cf - "$name" |
  xz -9e -T1 > "dist/$name.tar.xz"
(cd dist && sha256sum "$name.tar.xz" > "$name.tar.xz.sha256" && cat "$name.tar.xz.sha256")
# What the program itself downloads when it updates.
describe() { echo "{\"sha256\": \"$(sha256sum < "$1" | cut -d' ' -f1)\", \"size\": $(stat -c %s "$1")}"; }
gzip -9nc "$program" > dist/wraelay.gz
gzip -9nc "$pob" > dist/rusty-path-of-building.gz
echo "{\"version\": \"$version\", \"program\": $(describe "$program"), \"pob\": $(describe "$pob")}" > dist/update.json
cat dist/update.json
ls -lh "dist/$name.tar.xz" dist/*.gz
