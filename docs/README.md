# Documentation

- `guides/`, `status.md`, `roadmap.md`, `decisions.md`, `development.md`: the pages. CI runs their commands and compares the output.
- `decisions/`, `spec/`, `history/`: records and specifications of the SDK.
- `reference/`: the overview pages of the Swift reference. Everything else in the references comes from the comments in the source.
- `site.json`: which pages the site has, and in which order.
- `frame/`: a copy of the frame that all CirclePost sites share. Do not edit it; `frame/SOURCE` names the commit of the repository `CirclePost` it came from.
- `identity/`: the banner and the icon.

## Look at the site

You need Rust, Swift 6.4, a JDK 17 or later and Python 3.12, and a commit to build from. With an Android SDK (`ANDROID_HOME`) the Kotlin reference includes the Android library. On Linux the Swift reference only names the types that exist on Apple systems alone; CI takes them from a Mac.

```bash
python3 -m venv /tmp/docs-venv
/tmp/docs-venv/bin/pip install --require-hashes --only-binary=:all: -r docs/frame/requirements.txt
PATH=/tmp/docs-venv/bin:$PATH docs/build.sh /tmp/docs/CirclePost-SDK
python3 -m http.server 8000 --directory /tmp/docs
```

Then open `http://localhost:8000/CirclePost-SDK/`.

## Change a guide

- **Code** in Swift, Kotlin or Rust is a copy of a part of a test. Change the test between `// guide: NAME` and `// guide: end`, copy it, and name the place in a comment `<!-- from: FILE#NAME -->` before the block. `scripts/guide-tests.sh ../CirclePost-Server` runs these tests against a local server.
- **Commands** for two terminals are those of `scripts/tour.py`, which records what the terminals show.
- **The list of the core's types** is generated: `python3 docs/check.py engine GRAPH --write`.
- A new page starts with `<!-- description: … -->`, one sentence for the start page. Add it to `site.json`.
