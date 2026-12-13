"""Reads a Lua file that only returns a table of data. It parses the text and runs nothing."""
import re

TOKEN = re.compile(r'\s*(?:--\[\[.*?\]\]|--[^\n]*)?\s*(?:(?P<s>"(?:[^"\\]|\\.)*")|(?P<n>-?\d+(?:\.\d+)?(?:[eE][-+]?\d+)?)|(?P<w>[A-Za-z_]\w*)|(?P<p>[{}\[\]=,;]))', re.S)
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "\n": "\n"}


def read(text):
    tokens = []
    at = re.match(r"\s*return", text).end()
    while m := TOKEN.match(text, at):
        at = m.end()
        tokens.append((m.lastgroup, m[m.lastgroup]))
    if text[at:].strip():
        raise ValueError(f"cannot read: {text[at:at + 40]!r}")
    tokens.reverse()

    def value():
        kind, t = tokens.pop()
        if kind == "s":
            return re.sub(r"\\(.)", lambda m: ESCAPES.get(m[1], m[1]), t[1:-1], flags=re.S)
        if kind == "n":
            return float(t) if re.search(r"[.eE]", t) else int(t)
        if kind == "w":
            return {"true": True, "false": False, "nil": None}[t]
        if t != "{":
            raise ValueError(f"unexpected {t!r}")
        out, n = {}, 0
        while tokens[-1][1] != "}" or tokens[-1][0] != "p":
            if tokens[-1] == ("p", "["):
                tokens.pop()
                key = value()
                assert tokens.pop() == ("p", "]") and tokens.pop() == ("p", "=")
                out[key] = value()
            elif tokens[-1][0] == "w" and tokens[-2] == ("p", "="):
                key = tokens.pop()[1]
                tokens.pop()
                out[key] = value()
            else:
                n += 1
                out[n] = value()
            if tokens[-1] in (("p", ","), ("p", ";")):
                tokens.pop()
        tokens.pop()
        return out

    return value()
