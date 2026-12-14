#!/usr/bin/env python3
"""Makes assets/names.tsv.gz: what build websites call by number or code, as readable names.

Usage: python3 -I data/names.py MODS.json BASE_ITEMS.json UNIQUES.json POB OUTPUT
The first three files come from https://repoe-fork.github.io/poe2/. POB is a folder with the files of
src/Data/Uniques of PathOfBuilding-PoE2. They are read as text, not run.

Lines of the result, fields separated by tabs:
  G  id of a gem, name
  B  id of an item base or rune, name
  U  name of a unique item, name of its base, id of its picture without _ at the end
     (several with a comma) or empty
  M  ids of the stats of a modifier in alphabetical order and separated by a space, text with {n}
     for the value of stat n (counted from 0); {n/60} divides it, {-n} turns the sign around
  J  id of a modifier of jewels, text with its range
"""
import glob, gzip, json, os, re, sys

mods, bases, uniques = (json.load(open(f, encoding="utf-8")) for f in sys.argv[1:4])
pob, output = sys.argv[4:6]
clean = lambda s: re.sub(r"\s+", " ", s).strip()


def plain(text):
    text = re.sub(r"\[([^\]|]*)\|([^\]]*)\]", r"\2", text or "")
    return re.sub(r"\[([^\]|]*)\]", r"\1", text)


lines = []
GEMS = {"Active Skill Gem", "Support Skill Gem", "Meta Skill Gem"}
WORN = {"Amulet", "Ring", "Belt", "Body Armour", "Helmet", "Gloves", "Boots", "TowerShield", "Targe", "CrestShield", "Buckler",
        "Focus", "Quiver", "Bow", "Crossbow", "Spear", "Warstaff", "Dagger", "Claw", "Flail", "One Hand Sword", "Two Hand Sword",
        "One Hand Axe", "Two Hand Axe", "One Hand Mace", "Two Hand Mace", "Talisman", "Wand", "Staff", "Sceptre", "Jewel",
        "UtilityFlask", "LifeFlask", "ManaFlask", "SoulCore", "TrapTool", "FishingRod"}
for i, b in bases.items():
    name = clean(b["name"] or "")
    if not name or "[" in name or "DNT" in name or b["release_state"] == "unreleased":
        continue
    if b["item_class"] in GEMS:
        lines.append(f"G\t{i}\t{name}")
    elif b["item_class"] in WORN:
        lines.append(f"B\t{i}\t{name}")

# The name and the base are the first two lines of each unique in Path of Building.
base_names = {clean(b["name"] or "") for b in bases.values()}
pictures = {}
for u in uniques.values():
    pictures.setdefault(clean(u["name"]), set()).add(u["visual_identity"]["id"].rstrip("_"))
known = {}
for f in sorted(glob.glob(os.path.join(pob, "**", "*.lua"), recursive=True)):
    for text in re.findall(r"\[\[\s*(.*?)\]\]", open(f, encoding="utf-8").read(), re.S):
        l = [clean(x) for x in text.split("\n")]
        if len(l) > 1 and l[1] in base_names:
            known.setdefault(l[0], l[1])
for name in sorted(set(known) | set(pictures)):
    lines.append(f"U\t{name}\t{known.get(name, '')}\t{','.join(sorted(pictures.get(name, ())))}")

NUMBER = re.compile(r"\((-?[\d.]+)-(-?[\d.]+)\)|(?<![A-Za-z\d.])-?\d+(?:\.\d+)?")
SCALES = [("", 1), ("/60", 60), ("/100", 100), ("/1000", 1000), ("/10", 10), ("/2", 2)]


def template(mod):
    """The text of a modifier with places for the values of its stats, or None if it is not clear."""
    used = [s for s in mod["stats"] if s["min"] or s["max"]]
    stats = sorted(used, key=lambda s: s["id"])
    order = [stats.index(s) for s in used]
    free = list(order)
    text = plain(mod["text"])

    def put(m):
        a, b = (float(m[1]), float(m[2])) if m[1] else (float(m[0]),) * 2
        for n in free:
            lo, hi = stats[n]["min"], stats[n]["max"]
            for end, by in SCALES:
                near = lambda x, y: abs(x - y) <= 0.011 * (by > 1)
                if near(a, lo / by) and near(b, hi / by):
                    free.remove(n)
                    return "{%d%s}" % (n, end)
                if near(a, -hi / by) and near(b, -lo / by) or near(a, -lo / by) and near(b, -hi / by):
                    free.remove(n)
                    return "{-%d%s}" % (n, end)
        return m[0]

    out = NUMBER.sub(put, text)
    # Every value that varies has to be in the text.
    if any(stats[n]["min"] != stats[n]["max"] for n in free) or re.search(r"\(-?[\d.]+-", out):
        return None
    return " ".join(s["id"] for s in stats), out


seen = {}
for i, m in mods.items():
    if not m.get("text") or not m["stats"] or "DNT" in m["text"] or "&lt;" in m["text"]:
        continue
    if m["domain"] not in ("item", "flask", "misc", "jewel", "undefined", "desecrated"):
        continue
    t = template(m)
    if t and t[0]:
        # A modifier that gives less of something has the same stats, but another text.
        sign = "-" if "{-" in t[1] else "+"
        seen.setdefault((t[0], sign), {}).setdefault(t[1], 0)
        seen[t[0], sign][t[1]] += 1 + 5 * (m["generation_type"] in ("prefix", "suffix"))
for (key, _), texts in sorted(seen.items()):
    best = max(sorted(texts), key=lambda t: (texts[t], t.count("{")))
    lines.append(f"M\t{key}\t" + best.replace("\t", " ").replace("\n", "|"))
for i, m in mods.items():
    if m.get("text") and m["generation_type"] in ("prefix", "suffix") and any("jewel" in w["tag"] and w["weight"] > 0 for w in m["spawn_weights"]):
        lines.append(f"J\t{i}\t" + plain(m["text"]).replace("\t", " ").replace("\n", "|"))

data = ("\n".join(lines) + "\n").encode()
with open(output, "wb") as f:
    f.write(gzip.compress(data, 9, mtime=0))
count = {k: sum(l.startswith(k + "\t") for l in lines) for k in "GBUMJ"}
print(count, len(data), "bytes,", os.path.getsize(output), "packed", file=sys.stderr)
