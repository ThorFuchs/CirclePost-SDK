# The shared frame

Every CirclePost site has the same header, footer, preview note and colours. The other repositories keep a copy of this directory, so that no build loads anything from another repository.

- `frame.py`: the header, the preview note and the footer as HTML, the tags that describe a page to search engines and chats, and a strip with the same links for generated references.
- `site.css`, `site.js`, `icon.svg`: used by every page. The pages work without the script.
- `check.py`, `browser-check.cjs`: check a built site: links, anchors, leaks and contrast, then the pages in Chromium.
- `guides.py`: builds a site from Markdown guides that also read well on GitHub. `docs/site.json` in each repository names the pages. It needs `markdown-it-py` as pinned in `requirements.txt`.
- `run-guides.py`: runs the commands of the guides and compares what they print with the text on the page.
- `docc.py`: adds DocC references with the shared links, colours and preview note.
- `palette.json`: the colours. `theme-settings.json` holds the same colours for DocC.
- `links.json`: the address of each site. While `published` is `false`, links lead to the repository.
- `SHA256SUMS`: one line for each file.

## Take a copy

1. Copy the whole directory and write the commit it came from into a file `SOURCE` next to it.
2. Run `python3 frame/frame.py` in CI. It compares the files with `SHA256SUMS` and the style with the palette.

Change the frame here first, run `python3 frame/frame.py --write`, and then renew the copies.

## What each site publishes about itself

The status page reads `build-info.json` from the root of every published site:

```json
{
  "part": "sdk",
  "edition": "0.1.0-draft.23",
  "commit": "the full commit ID the site was built from",
  "platforms": ["Linux x86_64"],
  "open": ["No supported release"]
}
```

`platforms` names only platforms on which the tests ran for that commit. A simulator or an emulator is named as such.

The layout is adapted from the sites of Swift Math Engine and Swift Content Collections (Apache License 2.0).
