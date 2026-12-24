#!/usr/bin/env python3
"""Write the licences of everything compiled into the library circlepost_ffi.

    scripts/third-party-notices.py            # writes rust/circlepost-ffi/THIRD-PARTY-NOTICES.txt
    scripts/third-party-notices.py --check    # fails if that file is out of date

A binary release has to carry these texts (SDK-D23). The list is the union over
the Apple and Android targets, and takes the licence files that each crate
ships. The crates in MISSING ship none: scripts/licenses holds the files of
their repositories. A new crate without a licence file is an error.
"""
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "rust/circlepost-ffi/THIRD-PARTY-NOTICES.txt"
TARGETS = ["aarch64-apple-ios", "aarch64-apple-ios-sim", "x86_64-apple-ios", "aarch64-apple-darwin", "x86_64-apple-darwin",
           "aarch64-linux-android", "armv7-linux-androideabi", "x86_64-linux-android"]
MISSING = [(r"openmls(_.+)?", "openmls.txt"), (r"hax-lib", "hax.txt"), (r"libcrux-.+", "libcrux.txt"),
           (r"hpke-rs(-.+)?|uniffi(_.+)?", "MPL-2.0.txt")]
LICENSE_FILE = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense)", re.I)
INTRO = """Third-party notices for CirclePostFFI and libcirclepost_ffi

The library contains the crates below, on some platforms only a part of them.
Each is named with its licence and the address of its source code; the
number refers to the licence texts at the end. No crate was modified. Its
exact source is also on https://crates.io under the name and version given.

The library also contains the Rust standard library, which is licensed under
MIT or Apache-2.0 (https://github.com/rust-lang/rust), and on Android the
SQLite library, which is in the public domain (https://sqlite.org/copyright.html).
"""


def cargo(*arguments):
    command = ["cargo", *arguments, "--locked", "--manifest-path", str(ROOT / "rust/Cargo.toml")]
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True).stdout


def notices():
    packages = {(p["name"], p["version"]): p for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]}
    used = set()
    for target in TARGETS:
        tree = cargo("tree", "-p", "circlepost-ffi", "-e", "normal,no-proc-macro", "--target", target, "--prefix", "none", "-f", "{p}")
        used |= {(line.split()[0], line.split()[1].removeprefix("v")) for line in tree.splitlines() if line}

    texts, numbers, rows = [], {}, []
    for key in sorted(used):
        package = packages[key]
        if package["source"] is None:
            continue  # of this repository
        folder = Path(package["manifest_path"]).parent
        files = sorted(f for f in folder.iterdir() if f.is_file() and LICENSE_FILE.match(f.name))
        if not files:
            files = [ROOT / "scripts/licenses" / name for pattern, name in MISSING if re.fullmatch(pattern, key[0])]
        if not files:
            sys.exit(f"{key[0]} {key[1]} has no licence file: add the one of {package['repository']} to scripts/licenses")
        found = []
        for file in files:
            text = "\n".join(line.rstrip() for line in file.read_text(encoding="utf-8", errors="replace").splitlines()).strip("\n")
            same = " ".join(text.split())
            if same not in numbers:
                texts.append(text)
                numbers[same] = len(texts)
            if numbers[same] not in found:
                found.append(numbers[same])
        rows.append(f"{key[0]} {key[1]}\n    {package['license']}, texts {', '.join(map(str, found))}\n    {package['repository'] or 'https://crates.io/crates/' + key[0]}")
    line = "=" * 78
    parts = [INTRO + "\n" + "\n".join(rows)] + [f"{line}\nText {n}\n{line}\n\n{text}" for n, text in enumerate(texts, 1)]
    return "\n\n".join(parts) + "\n", len(rows)


text, count = notices()
if "--check" in sys.argv[1:]:
    if not OUT.exists() or OUT.read_text(encoding="utf-8") != text:
        sys.exit(f"{OUT.relative_to(ROOT)} is out of date: run scripts/third-party-notices.py")
    print(f"PASS notices of {count} crates")
else:
    OUT.write_text(text, encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}: {count} crates")
