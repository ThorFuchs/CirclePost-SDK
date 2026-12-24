#!/usr/bin/env python3
"""Prepares the generated references for the site.

    python3 docs/references.py graphs FROM TO      symbol graphs of Swift that name the real files
    python3 docs/references.py pages SITE KIND DIR  adds the pages of "kotlin" (Dokka) or "rust" (rustdoc)

The Swift package reaches the sources through symbolic links, which GitHub does
not follow, and the graphs may come from another computer. Graphs from Linux lack
what exists only on Apple systems; a stub takes its place there. The pages of Dokka and rustdoc get the shared links and
the preview note that DocC gets from docs/frame/docc.py.
"""
import html
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "docs/frame"))
import frame  # noqa: E402

DOKKA_STYLE = ("<style>@media(min-width:900px){body{display:flex;flex-direction:column}"
               "body>.root{flex:1 1 0;height:auto;min-height:0}}</style>\n")
TITLES = {"kotlin": "Kotlin", "rust": "Rust"}


# Module, type, and a type of the same kind that every system has.
APPLE = [("CirclePost", "KeychainAuthorizationKeyStore", "CircleStorage", "The keys in the keychain of iOS and macOS."),
         ("CircleChatKit", "LanCarrier", "FormationHub", "Finds other devices in the local network, on iOS and macOS.")]


def stub(graph, name, like, text):
    model = next(s for s in graph["symbols"] if s["pathComponents"] == [like])
    fragments = [{"kind": "keyword", "spelling": model["declarationFragments"][0]["spelling"]},
                 {"kind": "text", "spelling": " "}, {"kind": "identifier", "spelling": name}]
    lines = [text, "", "This reference was built on Linux. Build it on a Mac to see the members of this type."]
    graph["symbols"].append({"kind": model["kind"], "accessLevel": "public", "pathComponents": [name], "declarationFragments": fragments,
                             "identifier": {"precise": f"apple-only:{name}", "interfaceLanguage": "swift"},
                             "names": {"title": name, "subHeading": fragments, "navigator": [{"kind": "identifier", "spelling": name}]},
                             "docComment": {"lines": [{"text": line} for line in lines]}})


def graphs(source, target):
    target.mkdir(parents=True)
    for file in source.glob("Circle*.symbols.json"):
        graph = json.loads(file.read_text(encoding="utf-8"))
        for symbol in graph["symbols"]:
            if "location" in symbol:
                path = ROOT / "Sources" / symbol["location"]["uri"].rpartition("/Sources/")[2]
                assert path.is_file(), f"no source: {symbol['location']['uri']}"
                symbol["location"]["uri"] = path.as_uri()
        for module, name, like, text in APPLE:
            if file.name == f"{module}.symbols.json" and not any(s["pathComponents"] == [name] for s in graph["symbols"]):
                stub(graph, name, like, text)
        (target / file.name).write_text(json.dumps(graph), encoding="utf-8")


def tidy_rust(page, text):
    """Mends links that rustdoc leaves broken without a word."""
    # Comments of dependencies on methods that every type has, such as those of tracing.
    text = re.sub(r' href="(?:[^":]*::[^"]*|dispatcher#[^"]*)"', "", text)
    # A range of lines needs the script. The first line is a real anchor.
    text = re.sub(r'(\.rs\.html#\d+)-\d+"', r'\1"', text)
    text = text.replace('href="javascript:void(0)"', 'href="#"')
    for script in re.findall(r'<script src="([^"]*trait\.impl/[^"]*)"[^>]*></script>', text):
        if not (page.parent / script).resolve().is_file():
            text = re.sub(rf'<script src="{re.escape(script)}"[^>]*></script>', "", text)
    return text


def tidy_kotlin(page, text):
    """Dokka gives the row of a package and its heading the same ID."""
    seen = set()
    return re.sub(r' id="([^"]*)"', lambda m: "" if m[1] in seen or seen.add(m[1]) else m[0], text)


def pages(site, kind, source):
    base = json.loads((ROOT / "docs/site.json").read_text(encoding="utf-8"))["base"]
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    tree = f'{frame.BY_ID["sdk"]["repository"]}/tree/{commit}'
    strip = frame.strip("sdk", base, f"CirclePost SDK · {TITLES[kind]}") + (
        '<div role="note" style="padding:8px 22px;font:14px/1.4 -apple-system,BlinkMacSystemFont,\'Segoe UI\',system-ui,sans-serif;background:#fff4d6;color:#5c4300">'
        f'Development preview. No supported release, no conformance or security claim. Built from commit <a href="{html.escape(tree)}" style="color:#5c4300">{commit[:12]}</a>.</div>\n')
    target = site / "reference" / kind
    target.parent.mkdir(exist_ok=True)
    shutil.copytree(source, target)
    if kind == "rust":
        # rustdoc makes no page above its crates, but links to one.
        (target / "index.html").write_text('<!doctype html><html lang="en"><head><meta charset="utf-8"><title>CirclePost for Rust</title>'
                                           '<meta http-equiv="refresh" content="0; url=circlepost/index.html"></head>'
                                           '<body><a href="circlepost/index.html">circlepost</a></body></html>\n', encoding="utf-8")
    count = 0
    for page in target.rglob("*.html"):
        text = page.read_text(encoding="utf-8")
        body = re.search(r"<body([^>]*)>", text)
        # Dokka's navigation is a fragment, and rustdoc has pages that only redirect.
        if not body or 'http-equiv="refresh"' in text:
            continue
        text = {"rust": tidy_rust, "kotlin": tidy_kotlin}[kind](page, text)
        body = re.search(r"<body([^>]*)>", text)
        if kind == "rust":
            # The body is a row of columns. As on docs.rs, a wrapper takes that over.
            text = text[:body.start()] + f"<body>{strip}<div{body[1]}>" + text[body.end():].replace("</body>", "</div></body>")
        else:
            # Dokka scrolls within the window. The strip takes its height from that.
            text = text[:body.end()] + DOKKA_STYLE + strip + text[body.end():]
        page.write_text(text, encoding="utf-8")
        count += 1
    assert count, f"no page in {source}"
    print(f"PASS {TITLES[kind]}: {count} pages")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["graphs", source, target]:
            graphs(Path(source), Path(target))
        case ["pages", site, ("kotlin" | "rust") as kind, source]:
            pages(Path(site), kind, Path(source))
        case _:
            sys.exit(__doc__)
