#!/usr/bin/env python3
"""Checks of this repository's documentation that the shared frame does not have.

    python3 docs/check.py texts [--tour tour.json]
    python3 docs/check.py engine GRAPH [--write]

"texts": the code in the README is the tested code, the list of decisions names
every record with its status, and the commands for two terminals are those that
scripts/tour.py ran. "engine": the page about the types of the Rust core lists
all of them; GRAPH is the symbol graph of the module CirclePost.
"""
import json
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "docs/frame"))
ENGINE = ROOT / "docs/reference/CirclePost.docc/Engine.md"
INTRO = """# Types of the Rust core

What the shared core hands to Swift, generated from its interface.

## Overview

``CircleMls`` is the engine: `CircleStorage.openEngine(in:)` returns it. ``FormationStatus``, ``EngineStatus``, ``CircleEvent`` and ``IntentState`` are what an app reads from it. The rest connects the core with the types of this module, and an app rarely needs it.

## Topics

"""
FIRST = ["CircleMls", "FormationStatus", "FormationStage", "FormationSlot", "SlotState", "FormationRole", "InvitationScan", "EngineStatus", "Phase",
         "CircleEvent", "EventKind", "IntentState", "CircleMlsError"]


def texts(tour):
    import guides
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    blocks = list(guides.CODE.finditer(readme))
    assert len(blocks) == 3, "the README has one block for each language"
    for block in blocks:
        assert block["file"] and block["body"] == guides.tested(ROOT, block["file"], block["name"]), f"the README differs from {block['file']}"

    rows = dict(re.findall(r"^\| \[(SDK-D\d+)\]\(\S+\) \| .+ \| (\w+)", (ROOT / "docs/decisions.md").read_text(encoding="utf-8"), re.M))
    records = sorted((ROOT / "docs/decisions").glob("SDK-D*.md"))
    assert len(rows) == len(records), "docs/decisions.md does not name every record once"
    for record in records:
        text, name = record.read_text(encoding="utf-8"), record.name[:7]
        status = "SUPERSEDED" if re.search(r"^\*\*Superseded:", text, re.M) else re.search(r"\b(ACCEPTED|PROPOSED|DONE)\b", re.search(r"^\*\*Status:\*\*.*$", text, re.M)[0])[0]
        assert rows[name].upper() == status, f"{name} is {status}, docs/decisions.md says {rows[name]}"

    if tour:
        ran = {step["command"] for step in json.loads(Path(tour).read_text(encoding="utf-8"))["steps"]}
        shown = {line for path in ("first-circle.md", "command-line.md")
                 for block in re.findall(r"because scripts/tour\.py .*?-->\n```bash\n(.*?)```", (ROOT / "docs/guides" / path).read_text(encoding="utf-8"), re.S)
                 for line in block.splitlines()}
        assert shown and shown <= ran, f"scripts/tour.py did not run: {sorted(shown - ran)}"
    print("PASS texts" + (", with the recorded commands" if tour else ""))


def engine(graph, write):
    symbols = json.loads(Path(graph).read_text(encoding="utf-8"))["symbols"]
    names = {s["pathComponents"][0] for s in symbols if len(s["pathComponents"]) == 1 and "/FFI/" in s.get("location", {}).get("uri", "")}
    assert set(FIRST) <= names, f"gone: {sorted(set(FIRST) - names)}"
    group = lambda title, items: f"### {title}\n\n" + "".join(f"- ``{n}``\n" for n in items)
    functions = sorted(n for n in names if "(" in n)
    text = INTRO + "\n".join([group("For apps", FIRST), group("Between the core and this module", sorted(names - set(functions) - set(FIRST))), group("Functions", functions)])
    if write:
        ENGINE.write_text(text, encoding="utf-8")
    assert ENGINE.read_text(encoding="utf-8") == text, "run docs/check.py engine GRAPH --write"
    print(f"PASS engine: {len(names)} symbols")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["texts"]:
            texts(None)
        case ["texts", "--tour", tour]:
            texts(tour)
        case ["engine", graph, *rest] if rest in ([], ["--write"]):
            engine(graph, bool(rest))
        case _:
            sys.exit(__doc__)
