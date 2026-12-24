#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Add the DocC references of one repository to its built site.

    python3 frame/docc.py docs/site.json --site SITE --graphs DIRECTORY...

Every entry of "references" in site.json that names a "module" and a "catalog"
becomes SITE/reference/<module>/. The directories hold the symbol graphs of
`swift package dump-symbol-graph`. Each page gets the shared links, the preview
note and the colours. Any warning of DocC fails the build. DocC renders its
pages with JavaScript.

The steps are adapted from Scripts/CI/docs.sh of Swift Math Engine (Apache-2.0).
"""
import argparse
import html
import json
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import frame  # noqa: E402


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("config", type=Path)
    parser.add_argument("--site", required=True, type=Path)
    parser.add_argument("--graphs", required=True, nargs="+", type=Path)
    args = parser.parse_args()
    config = json.loads(args.config.read_text(encoding="utf-8"))
    git = lambda *a: subprocess.check_output(["git", *a], cwd=args.config.resolve().parent, text=True).strip()
    root, commit = Path(git("rev-parse", "--show-toplevel")), git("rev-parse", "HEAD")
    repository, base = frame.BY_ID[config["part"]]["repository"], config["base"]
    docc = ["xcrun", "docc"] if platform.system() == "Darwin" else ["docc"]
    note = html.escape(f'Development preview. {config.get("notice", "")} No supported release, no conformance or security claim. Built from commit ')
    for reference in config["references"]:
        if "module" not in reference:
            continue
        module = reference["module"]
        header = frame.strip(config["part"], base, f'{config["title"]} · {module}') + (
            '<div role="note" style="padding:8px 22px;font:14px/1.4 -apple-system,BlinkMacSystemFont,\'Segoe UI\',system-ui,sans-serif;background:#fff4d6;color:#5c4300">'
            f'{note}<a href="{repository}/tree/{commit}" style="color:#5c4300">{commit[:12]}</a>.</div>\n')
        with tempfile.TemporaryDirectory() as work:
            catalog, graphs = Path(work) / f"{module}.docc", Path(work) / "graphs"
            shutil.copytree(root / reference["catalog"], catalog)
            shutil.copy(HERE / "theme-settings.json", catalog)
            (catalog / "header.html").write_text(header, encoding="utf-8")
            graphs.mkdir()
            found = [f for d in args.graphs for f in [*d.glob(f"{module}.symbols.json"), *d.glob(f"{module}@*.symbols.json")]]
            assert found, f"no symbol graph of {module}"
            for file in found:
                shutil.copy(file, graphs)
            out = args.site / "reference" / module
            out.parent.mkdir(exist_ok=True)
            subprocess.run([*docc, "convert", str(catalog), "--fallback-display-name", module,
                            "--fallback-bundle-identifier", f"circlepost.{module}", "--additional-symbol-graph-dir", str(graphs),
                            "--output-path", str(out), "--transform-for-static-hosting", "--hosting-base-path", f"{base.strip('/')}/reference/{module}",
                            "--source-service", "github", "--source-service-base-url", f"{repository}/blob/{commit}", "--checkout-path", str(root),
                            "--experimental-enable-custom-templates", "--warnings-as-errors"], check=True)
        page = args.site / reference["address"] / "index.html"
        assert page.is_file(), f"site.json names another address than DocC: {page}"
        print(f"PASS {module}")


if __name__ == "__main__":
    main()
