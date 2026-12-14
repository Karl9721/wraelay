#!/bin/bash
# Makes the files in assets/ again from the newest public data. Run it after a big patch of the
# game, then build. Needs curl, git, gzip and python3.
#
#   data/update.sh VERSION    the folder of the passive tree in Path of Building, such as 1_0
set -e
cd "$(dirname "$0")/.."
version=${1:?VERSION is missing, see https://github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2/tree/dev/src/TreeData}
new=$(mktemp -d)
trap 'rm -rf "$new"' EXIT
get() { curl --fail --silent --show-error --location --compressed --user-agent wraelay "$1" -o "$2"; }

repoe=https://repoe-fork.github.io/poe2
for f in world_areas mods base_items uniques; do get "$repoe/$f.min.json" "$new/$f.json"; done
python3 -I data/areas.py "$new/world_areas.json" > "$new/areas.tsv"
python3 -I data/mods.py "$new/mods.json" "$new/base_items.json" > "$new/mods.tsv"

git clone --quiet --depth 1 --filter=blob:none --sparse https://github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2 "$new/pob"
git -C "$new/pob" sparse-checkout set --no-cone /src/Data/Uniques/
python3 -I data/names.py "$new/mods.json" "$new/base_items.json" "$new/uniques.json" "$new/pob/src/Data/Uniques" "$new/names.tsv.gz"

get "https://raw.githubusercontent.com/PathOfBuildingCommunity/PathOfBuilding-PoE2/dev/src/TreeData/$version/tree.lua" "$new/tree.lua"
python3 -I data/tree.py "$new/tree.lua" "$new/tree.tsv.gz"

# The list that the search field of poe2db uses; the overlay finds it in the same way.
get https://poe2db.tw/us/ "$new/home.html"
script=$(grep -oE '/js/poedb_header\.[^"]+' "$new/home.html" | head -1)
get "https://cdn.poe2db.tw$script" "$new/header.js"
index=$(grep -oE "'autocompletecb_us\.json': *'[^']+'" "$new/header.js" | cut -d"'" -f4)
get "https://cdn.poe2db.tw/json/$index" "$new/index.json"
python3 -I -m json.tool "$new/index.json" /dev/null
gzip -9n "$new/index.json"

for f in areas.tsv mods.tsv tree.tsv.gz names.tsv.gz index.json.gz; do
  [ "$(stat -c %s "$new/$f")" -gt 10000 ] || { echo "$f came out too small, nothing was changed" >&2; exit 1; }
done
for f in areas.tsv mods.tsv tree.tsv.gz names.tsv.gz index.json.gz; do
  cmp -s "$new/$f" "assets/$f" && echo "$f is the same" || echo "$f has changed"
  cp "$new/$f" "assets/$f"
done
