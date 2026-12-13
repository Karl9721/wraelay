#!/usr/bin/env python3
"""Makes assets/mods.tsv: the modifier texts for the search string builder.

Usage: python3 -I data/mods.py MODS.json BASE_ITEMS.json > assets/mods.tsv
Both files come from https://repoe-fork.github.io/poe2/ (mods.min.json, base_items.min.json).

Each line of the result: classes as a hexadecimal bit mask, range of the number if there is one, text with # for numbers.
The first line holds the class names, in the order of the bits.
"""
import json, re, sys

mods = json.load(open(sys.argv[1]))
bases = json.load(open(sys.argv[2]))

# Shown name, internal item classes. The names are those that the game prints on the item.
CLASSES = [
    ("Waystones", ["Map"]), ("Tablet", ["TowerAugmentation"]),
    ("Amulets", ["Amulet"]), ("Rings", ["Ring"]), ("Belts", ["Belt"]),
    ("Body Armours", ["Body Armour"]), ("Helmets", ["Helmet"]), ("Gloves", ["Gloves"]), ("Boots", ["Boots"]),
    ("Tower Shields", ["TowerShield"]), ("Targes", ["Targe"]), ("Crest Shields", ["CrestShield"]), ("Bucklers", ["Buckler"]), ("Foci", ["Focus"]), ("Quivers", ["Quiver"]),
    ("Bows", ["Bow"]), ("Crossbows", ["Crossbow"]), ("Spears", ["Spear"]), ("Quarterstaves", ["Warstaff"]),
    ("Daggers", ["Dagger"]), ("Claws", ["Claw"]), ("Flails", ["Flail"]),
    ("One Hand Swords", ["One Hand Sword"]), ("Two Hand Swords", ["Two Hand Sword"]),
    ("One Hand Axes", ["One Hand Axe"]), ("Two Hand Axes", ["Two Hand Axe"]),
    ("One Hand Maces", ["One Hand Mace"]), ("Two Hand Maces", ["Two Hand Mace"]), ("Talismans", ["Talisman"]),
    ("Wands", ["Wand"]), ("Staves", ["Staff"]), ("Sceptres", ["Sceptre"]),
    ("Jewels", ["Jewel"]), ("Charms", ["UtilityFlask"]), ("Life Flasks", ["LifeFlask"]), ("Mana Flasks", ["ManaFlask"]), ("Relics", ["Relic"]),
]

# Each class has one or more sets of tags; a modifier is possible if any of them allows it.
kinds = {}
for v in bases.values():
    if v["release_state"] == "released" and v["domain"] != "undefined":
        kinds.setdefault(v["item_class"], set()).add((v["domain"], tuple(v["tags"])))


def possible(mod, cls):
    for domain, tags in kinds.get(cls, ()):
        if domain != mod["domain"]:
            continue
        for w in mod["spawn_weights"]:
            if w["tag"] in tags:
                if w["weight"] > 0:
                    return True
                break
    return False


def plain(text):
    text = re.sub(r"\[([^\]|]*)\|([^\]]*)\]", r"\2", text or "")
    return re.sub(r"\[([^\]|]*)\]", r"\1", text)


NUMBER = re.compile(r"\(-?[\d.]+--?[\d.]+\)|(?<![A-Za-z])-?\d[\d.]*")
# On waystones the rewards are shown as properties, not in the list of modifiers.
REWARD = re.compile(r"more Waystones found|more Pack size|more Rarity of Items|more Magic and Rare Monsters|more chance of Monster Mod|more Effectiveness$")

out = {}
for mod in mods.values():
    if mod["generation_type"] not in ("prefix", "suffix"):
        continue
    mask = 0
    for bit, (_, classes) in enumerate(CLASSES):
        if any(possible(mod, c) for c in classes):
            mask |= 1 << bit
    if not mask:
        continue
    for line in plain(mod["text"]).split("\n"):
        line = line.strip()
        if not line or (mask & 1 and REWARD.search(line)):
            continue
        values = [abs(float(n)) for part in NUMBER.findall(line) for n in re.findall(r"[\d.]*\d", part)]
        # The sign belongs to the number only when the game does not print it otherwise.
        key = NUMBER.sub("#", line)
        mask_before, seen = out.get(key, (0, []))
        out[key] = (mask_before | mask, seen + values)

print("\t".join(n for n, _ in CLASSES))
for text, (mask, seen) in sorted(out.items(), key=lambda x: x[0].lower().lstrip("+-# %")):
    span = f"{min(seen):g}" + (f"–{max(seen):g}" if max(seen) > min(seen) else "") if text.count("#") == 1 else ""
    print(f"{mask:x}\t{span}\t{text}")
