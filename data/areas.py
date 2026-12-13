#!/usr/bin/env python3
"""Makes assets/areas.tsv: the areas of the game with their act and level.

Usage: python3 -I data/areas.py WORLD_AREAS.json > assets/areas.tsv
The file comes from https://repoe-fork.github.io/poe2/ (world_areas.min.json).

Each line of the result: id as in the log of the game, name, act, level, 1 for a town.
"""
import json, sys

for key, a in sorted(json.load(open(sys.argv[1], encoding="utf-8")).items()):
    name = (a.get("name") or "").strip()
    if key != "NULL" and name and name != "NULL" and "[DNT" not in name:
        print(key, name, a.get("act") or 0, a.get("area_level") or 0, int(bool(a.get("is_town"))), sep="\t")
