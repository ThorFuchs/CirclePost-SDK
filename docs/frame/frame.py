# SPDX-License-Identifier: Apache-2.0
"""Header, preview note, footer and link strip that all CirclePost sites share.

The other repositories hold a copy of this directory with its SHA256SUMS and
the commit it came from. Nothing here reads the network.
"""
import hashlib
import html
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
H = html.escape
PARTS = json.loads((HERE / "links.json").read_text(encoding="utf-8"))["parts"]
BY_ID = {part["id"]: part for part in PARTS}
# Pages of the start page's own site.
HOME = ("home", "playground", "status")


def href(part_id):
    """The site of a part or, until that is published, its repository."""
    part = BY_ID[part_id]
    return part["site"] if part["published"] else part["repository"]


def status_href():
    return BY_ID["home"]["site"] + "status/" if BY_ID["home"]["published"] else BY_ID["sdk"]["repository"] + "#status"


def playground_href():
    return BY_ID["home"]["site"] + "playground/"


def links(current, root):
    """Title, address and whether it is the current one. `root` leads from the
    page to the start page of its own site."""
    yield "Playground", root + "playground/" if current in HOME else playground_href(), current == "playground"
    for part in PARTS[1:]:
        yield part["title"], root if part["id"] == current else href(part["id"]), part["id"] == current
    yield "Status", root + "status/" if current in HOME else status_href(), current == "status"
    yield "GitHub", BY_ID["home" if current in HOME else current]["repository"], False


def head(part_id, address, title, description):
    """Title, description and what a chat or a social network shows for a link.
    `address` is the page below the site of the part, or None for the 404 page,
    which has no address of its own. The start page publishes the picture."""
    tags = f'<title>{H(title)}</title>\n<meta name="description" content="{H(description)}">\n'
    if address is None:
        return tags + '<meta name="robots" content="noindex">'
    url = H(BY_ID[part_id]["site"] + address)
    return tags + f'''<link rel="canonical" href="{url}">
<meta property="og:type" content="website">
<meta property="og:site_name" content="CirclePost">
<meta property="og:url" content="{url}">
<meta property="og:title" content="{H(title)}">
<meta property="og:description" content="{H(description)}">
<meta property="og:image" content="{H(BY_ID["home"]["site"])}social.png">
<meta property="og:image:width" content="1280">
<meta property="og:image:height" content="640">
<meta property="og:image:alt" content="CirclePost: encrypted group messages for two to eight people, without accounts">
<meta name="twitter:card" content="summary_large_image">'''


def header(current, root="./"):
    """`current` is the ID of a part, "playground" or "status"."""
    mark = {True: ' aria-current="page"', False: ""}
    items = "\n".join(f'      <a href="{H(a)}"{mark[now]}>{H(title)}</a>' for title, a, now in links(current, root))
    home = root if current in HOME else href("home")
    return f'''<a class="skip" href="#main">Skip to content</a>
<header class="top">
  <div class="wrap top-row">
    <a class="brand" href="{H(home)}"><img src="{H(root)}icon.svg" width="32" height="32" alt=""><span>CirclePost</span></a>
    <button class="nav-toggle" type="button" aria-expanded="false" aria-controls="site-nav">Menu</button>
    <nav id="site-nav" class="site-nav" aria-label="CirclePost">
{items}
    </nav>
  </div>
</header>'''


def preview(part_id, commit, notice=""):
    """Stands on every page until the part has a stable release."""
    tree = f'{BY_ID[part_id]["repository"]}/tree/{commit}'
    return (f'<aside class="preview" aria-label="Development preview"><div class="wrap"><strong>Development preview.</strong> {H(notice) + " " if notice else ""}No supported release, '
            f'no conformance or security claim. Built from commit <a href="{H(tree)}"><code>{H(commit[:12])}</code></a>.</div></aside>')


def footer(part_id, commit):
    part = BY_ID[part_id]
    return f'''<footer class="foot">
  <div class="wrap foot-grid">
    <p>CirclePost {H(part["title"]) + " " if part_id != "home" else ""}is open source under the <a href="{H(part["repository"])}/blob/{H(commit)}/LICENSE">Apache License 2.0</a>.</p>
    <p>Commit <a href="{H(part["repository"])}/tree/{H(commit)}"><code>{H(commit[:12])}</code></a></p>
  </div>
</footer>'''


def strip(part_id, site_root, label):
    """The same links as one strip for generated references: DocC, Dokka, rustdoc and the editions of the
    protocol. They keep their own style, so the strip needs no stylesheet, script or image."""
    mark = {True: ' aria-current="page"', False: ""}
    items = "".join(f'<a href="{H(a)}"{mark[now]} style="color:#fff{";font-weight:650" if now else ""}">{H(title)}</a>' for title, a, now in links(part_id, site_root))
    return ('<div class="cp-strip" role="navigation" aria-label="CirclePost" style="display:flex;flex-wrap:wrap;align-items:center;gap:6px 18px;'
            "padding:8px 22px;font:14px/1.4 -apple-system,BlinkMacSystemFont,'Segoe UI',system-ui,sans-serif;background:#7c1246;color:#fff\">"
            f'<a href="{H(href("home"))}" style="color:#fff;font-weight:650;text-decoration:none">CirclePost</a>{f"<span>{H(label)}</span>" if label else ""}'
            f'<span style="margin-left:auto;display:flex;flex-wrap:wrap;gap:4px 16px">{items}</span></div>\n')


def files():
    return sorted(p for p in HERE.iterdir() if p.is_file() and p.name not in ("SHA256SUMS", "SOURCE"))


def sums():
    return "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in files())


if __name__ == "__main__":
    import sys
    if sys.argv[1:] == ["--write"]:
        (HERE / "SHA256SUMS").write_text(sums())
    elif (HERE / "SHA256SUMS").read_text() != sums():
        sys.exit("the frame differs from its SHA256SUMS")
    palette = json.loads((HERE / "palette.json").read_text())["site"]
    light, dark = (HERE / "site.css").read_text().split("@media (prefers-color-scheme: dark)", 1)
    for values, css in ((palette["light"], light), (palette["dark"], dark)):
        for name, value in values.items():
            assert f"--{name}: {value};" in css, f"site.css has another value for {name}"
    print(f"PASS frame: {len(files())} files, colours as in palette.json")
