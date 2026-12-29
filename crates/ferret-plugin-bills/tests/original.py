#!/usr/bin/env python3
"""Writes `src/original.txt`: how the SAT orders the data of a CFDI to seal it.

It is read from the public transformations of the SAT, already downloaded to a folder:
`cadenaoriginal_3_3.xslt`, `cadenaoriginal_4_0.xslt`, and in `inc/` all those they include.

    original.py FOLDER > ../src/original.txt

Each template is a line `= namespace name`, and then what it does, one thing in each line:
`R path` an attribute that has to be there, `O path` one that may be, `A path` go on with those
elements, `F path` … `.` the same for each one, `I path` … `.` only if there is some, or if it is `=value`.
Names are written as `n:name`, where `n` is the number of the line `# namespace`.
"""
import re
import sys
from pathlib import Path
from xml.etree import ElementTree as ET

XSL = "{http://www.w3.org/1999/XSL/Transform}"
folder = Path(sys.argv[1])
spaces, templates = [], {}


def load(path):
    names = dict(n for _, n in ET.iterparse(path, ["start-ns"]))
    root = ET.parse(path).getroot()

    def full(select):
        select = select.strip()
        if m := re.fullmatch(r"(.*)='([\w.]+)'", select):
            return f"{full(m[1])}={m[2]}"
        good = re.fullmatch(r"(\.|/)?(//?[\w:.-]+|//?\*|//?@\w+)*|[\w:.-]+(/[\w:.-]+)*(/@\w+)?|@\w+", select)
        assert good, (path, select)

        def number(m):
            uri = names[m[1]]
            if uri not in spaces:
                spaces.append(uri)
            return f"{spaces.index(uri)}:"

        return re.sub(r"([\w.-]+):", number, select)

    def body(node):
        out = []
        assert not (node.text or "").strip(), (path, node.text)
        for child in node:
            assert not (child.tail or "").strip(), (path, child.tail)
            kind = child.tag.removeprefix(XSL) if isinstance(child.tag, str) else None
            if kind == "call-template":
                (value,) = child
                assert value.get("name") == "valor"
                out.append({"Requerido": "R", "Opcional": "O"}[child.get("name")] + " " + full(value.get("select")))
            elif kind == "apply-templates":
                assert len(child) == 0
                out.append("A " + full(child.get("select", "./*")))
            elif kind in ("for-each", "if"):
                out.append(("F " if kind == "for-each" else "I ") + full(child.get("select") or child.get("test")))
                out += body(child) + ["."]
            else:
                assert kind is None, (path, kind)
        return out

    for node in root:
        kind = node.tag.removeprefix(XSL) if isinstance(node.tag, str) else None
        if kind == "include":
            name = node.get("href").rsplit("/", 1)[1]
            if name != "utilerias.xslt":
                load(folder / "inc" / name)
        elif kind == "template" and node.get("match") not in (None, "/"):
            # The last one with the same name is the one in use.
            for match in node.get("match").split("|"):
                key, new = full(match), body(node)
                assert "/" not in key, (path, key)
                old = templates.get(key)
                if old not in (None, new):
                    print("another", path, key, file=sys.stderr)
                templates[key] = new


for version in ("3_3", "4_0"):
    load(folder / f"cadenaoriginal_{version}.xslt")
for uri in spaces:
    print("#", uri)
for key, lines in templates.items():
    print("=", key)
    print("\n".join(lines))
