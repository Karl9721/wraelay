#!/usr/bin/env python3
"""Makes assets/tree.tsv.gz: the passive tree of the game with readable texts.

Usage: python3 -I data/tree.py TREE.lua OUTPUT
TREE.lua is src/TreeData/<version>/tree.lua of PathOfBuilding-PoE2. It is read as text, not run.

Lines of the result, fields separated by tabs:
  C  number of the class inside the game, name, number of its start node, strength, dexterity, intelligence
  A  id such as Ranger3, name, number of the class
  N  number, x, y, kind, id of the ascendancy or empty, name, texts separated by |, name in the log of the game
  V  for whom, name, texts: how the node before looks for a class (its name), an ascendancy
     (its name) or after a choice (a number)
  U  name of an ascendancy or empty, numbers: the node before is only there when these are taken
  E  index of the first node, index of the second node, centre x and y if the line is an arc
Kinds: s small, t attribute, n notable, k keystone, j jewel socket, r class start,
a ascendancy start, c one of several choices, m picture of a group (cannot be taken).
"""
import gzip, math, os, sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.setrecursionlimit(10000)
import luatable

source, output = sys.argv[1:3]
tree = luatable.read(open(source, encoding="utf-8").read())
nodes, groups, constants = tree["nodes"], tree["groups"], tree["constants"]
radii = list(constants["orbitRadii"].values())
angles = [list(v.values()) for v in constants["orbitAnglesByOrbit"].values()]
clean = lambda s: s.replace("\t", " ").replace("|", "/").strip()


def texts(stats):
    return "|".join(clean(l) for s in (stats or {}).values() for l in s.split("\n") if l.strip())


def kind(n):
    for flag, k in (("classesStart", "r"), ("isOnlyImage", "m"), ("isAscendancyStart", "a"), ("isKeystone", "k"), ("isJewelSocket", "j"),
                    ("isMultipleChoiceOption", "c"), ("isAttribute", "t"), ("isNotable", "n")):
        if n.get(flag):
            return k
    return "s"


place = {}
for i, n in nodes.items():
    g, angle, r = groups[n["group"]], angles[n["orbit"]][n["orbitIndex"]], radii[n["orbit"]]
    place[i] = (g["x"] + r * math.sin(angle), g["y"] - r * math.cos(angle))

# Ascendancies lie far outside of the tree. Their positions are stored relative to their middle.
id_of, middle, lines = {}, {}, []
for c in tree["classes"].values():
    start = next(i for i, n in nodes.items() if c["name"] in (n.get("classesStart") or {}).values())
    lines.append(f"C\t{c['integerId']}\t{c['name']}\t{start}\t{c['base_str']}\t{c['base_dex']}\t{c['base_int']}")
    for a in c["ascendancies"].values():
        lines.append(f"A\t{a['internalId']}\t{a['name']}\t{c['integerId']}")
        id_of[a["name"]] = a["internalId"]
for name, i in id_of.items():
    own = [place[k] for k, n in nodes.items() if n.get("ascendancyName") == name and kind(n) != "m"]
    if own:
        middle[name] = tuple((min(p[k] for p in own) + max(p[k] for p in own)) / 2 for k in (0, 1))

index = {}
for i, n in nodes.items():
    x, y = place[i]
    asc = n.get("ascendancyName")
    if asc:
        x, y = x - middle[asc][0], y - middle[asc][1]
    index[i] = len(index)
    k = kind(n)
    name = clean(n["name"])
    if k == "m":
        name = name.removesuffix(" Mastery")
    lines.append("\t".join(["N", str(i), f"{x:.0f}", f"{y:.0f}", k, id_of.get(asc, ""), name, texts(n.get("stats")), clean(n.get("stringId") or "")]))
    if k != "t":
        for who, o in (n.get("options") or {}).items():
            if o.get("name") or o.get("stats"):
                lines.append("\t".join(["V", str(o.get("effectId", who)), clean(o.get("name") or n["name"]), texts(o.get("stats"))]))
    u, v = n.get("unlockConstraint"), n.get("variantRequirement")
    if u or v:
        need = list(u["nodes"].values()) if u else [v["nodeId"]]
        lines.append(f"U\t{(u or {}).get('ascendancy', '')}\t{','.join(map(str, need))}" + (f"\t{v['effectId']}" if v and "effectId" in v else ""))

done = set()
for i, n in nodes.items():
    for c in n["connections"].values():
        j, bend = c["id"], c["orbit"]
        a, b = min(i, j), max(i, j)
        if j not in nodes or (a, b) in done or "m" in (kind(n), kind(nodes[j])) or n.get("ascendancyName") != nodes[j].get("ascendancyName"):
            continue
        done.add((a, b))
        m = nodes[j]
        (ax, ay), (bx, by) = place[i], place[j]
        centre = None
        if bend and abs(bend) < len(radii):
            r, dx, dy = radii[abs(bend)], bx - ax, by - ay
            dist = math.hypot(dx, dy)
            if 0 < dist < 2 * r:
                off = math.sqrt(r * r - dist * dist / 4) * (1 if bend > 0 else -1)
                centre = (ax + dx / 2 + off * dy / dist, ay + dy / 2 - off * dx / dist)
        elif not bend and n["group"] == m["group"] and n["orbit"] == m["orbit"] and n["orbit"]:
            g = groups[n["group"]]
            centre = (g["x"], g["y"])
        sx, sy = middle.get(n.get("ascendancyName"), (0, 0))
        lines.append(f"E\t{index[i]}\t{index[j]}" + (f"\t{centre[0] - sx:.0f}\t{centre[1] - sy:.0f}" if centre else ""))

data = ("\n".join(lines) + "\n").encode()
with open(output, "wb") as f:
    f.write(gzip.compress(data, 9, mtime=0))
print(len(index), "nodes,", len(done), "lines,", len(data), "bytes,", os.path.getsize(output), "packed", file=sys.stderr)
