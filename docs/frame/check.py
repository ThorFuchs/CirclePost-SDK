#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check a built site: links, anchors, leaks, contrast of the palette.

    python3 frame/check.py SITE /CirclePost/

The second argument is the path below which the site is published.
"""
from html.parser import HTMLParser
import itertools
import json
from pathlib import Path
import re
import sys
from urllib.parse import unquote, urlsplit

LEAK = re.compile(r"/[U]sers/|/[h]ome/[a-z]|/[r]oot/|/[_]_w/|[f]ile:///|gh[pousr]_[A-Za-z0-9]{30}|github_[p]at_|-----[B]EGIN [A-Z ]*PRIVATE KEY")
# Text colour and the grounds it stands on.
PAIRS = [("ink", ("wash", "surface", "code-bg", "accent-soft")), ("muted", ("wash", "surface", "accent-soft")),
         ("accent", ("wash", "surface", "accent-soft")), ("accent-strong", ("code-bg", "wash")), ("wash", ("accent", "accent-strong")),
         ("warn-ink", ("warn-bg",))]


class Page(HTMLParser):
    def __init__(self, text):
        super().__init__(convert_charrefs=True)
        self.ids, self.links = [], []
        self.feed(text)

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            self.ids.append(attrs["id"])
        self.links += [attrs[a] for a in ("href", "src") if a in attrs]
        self.links += [entry.split()[0] for entry in attrs.get("srcset", "").split(",") if entry.strip()]


def luminance(colour):
    channels = [int(colour[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    r, g, b = (c / 12.92 if c <= .04045 else ((c + .055) / 1.055) ** 2.4 for c in channels)
    return .2126 * r + .7152 * g + .0722 * b


def contrast(a, b):
    high, low = sorted((luminance(a), luminance(b)), reverse=True)
    return (high + .05) / (low + .05)


def main():
    site, base = Path(sys.argv[1]).resolve(), sys.argv[2]
    pages = {p: Page(p.read_text(encoding="utf-8")) for p in site.rglob("*.html")}
    problems, count = [], 0
    for path, page in pages.items():
        name = path.relative_to(site)
        if len(set(page.ids)) != len(page.ids):
            problems.append(f"{name}: repeated id")
        for link in page.links:
            url = urlsplit(link)
            count += 1
            if url.scheme:
                if url.scheme != "https":
                    problems.append(f"{name}: {link}")
                continue
            if url.path.startswith("/"):
                target = site / unquote(url.path).removeprefix(base) if url.path.startswith(base) else site / ".."
            else:
                target = path.parent / unquote(url.path) if url.path else path
            target = target.resolve()
            target = target / "index.html" if target.is_dir() else target
            if not target.is_relative_to(site) or not target.is_file():
                problems.append(f"{name}: {link} leads nowhere")
            elif url.fragment and url.fragment not in pages[target].ids:
                problems.append(f"{name}: {link} has no such anchor")
    for path in site.rglob("*"):
        if path.is_file() and (found := LEAK.search(path.read_text(encoding="utf-8", errors="replace"))):
            problems.append(f"{path.relative_to(site)}: {found[0]}")
    palette = json.loads((Path(__file__).parent / "palette.json").read_text())["site"]
    lowest = 21.0
    for scheme, (text, grounds) in itertools.product(palette, PAIRS):
        for ground in grounds:
            ratio = contrast(palette[scheme][text], palette[scheme][ground])
            lowest = min(lowest, ratio)
            if ratio < 4.5:
                problems.append(f"{scheme}: {text} on {ground} has a contrast of {ratio:.2f}")
    if problems:
        sys.exit("\n".join(problems))
    print(f"PASS site: {len(pages)} pages, {count} links, lowest contrast {lowest:.1f}")


if __name__ == "__main__":
    main()
