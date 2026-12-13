#!/usr/bin/env python3
"""Replaces the folders of the build computer in a finished program: neutral.py IN OUT FOLDER [FOLDER ...]

Compilers write the paths of source files into messages about errors. Each FOLDER is replaced by
text of the same length, so nothing else in the program moves. Give the longest folder first.
"""
import sys

data = open(sys.argv[1], "rb").read()
size = len(data)
for folder in sys.argv[3:]:
    old = (folder.rstrip("/") + "/").encode()
    new = b"/" + b"x" * (len(old) - 2) + b"/"
    print(f"{data.count(old)} x {folder}")
    data = data.replace(old, new)
assert len(data) == size
open(sys.argv[2], "wb").write(data)
