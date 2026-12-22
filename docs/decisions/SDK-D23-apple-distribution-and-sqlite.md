# SDK-D23 — Apple distribution and one SQLite

**Status:** PROPOSED. Nothing here is implemented; the owner decides §4. Releases and tags are made by the owner only.
**Date:** 2026-12-22
**Baseline:** [SDK-D21](SDK-D21-s16b-circlepost-ffi.md) (one binary target `CirclePostFFI`, one module `CirclePost`). No wire format and no public Swift API changes.

## 1. Problems

1. **An app cannot use the package by URL.** `Package.swift` adds its products only if `build/xcframework/CirclePostFFI.xcframework` exists in the checkout. That file is not committed, so a package loaded by URL has no products.
2. **An app can end up with the wrong SQLite, without a message.** `circlepost-mls` compiles its own SQLite (3.54.1, rusqlite feature `bundled`) into the static library, and its C functions are visible to the linker (287 `sqlite3` symbols). Swift-SQLite links the SQLite of the operating system. A linker takes the first definition it finds. The test in §5 shows that a program that wants the external SQLite silently gets the one of the Rust library if that library comes first, and the external one in the opposite order. It was run on Linux; the Apple linker was not tested.

## 2. Distribution

1. The owner starts a GitHub workflow by hand on a commit of `main`. A macOS runner runs `scripts/build-xcframework.sh`, which also checks that the committed bindings match the library, and uploads `CirclePostFFI.xcframework.zip` with its checksum to a **draft** release `bridge-vX.Y.Z`.
2. The owner publishes the draft. A pull request then sets the address and checksum in `Package.swift`:

   ```swift
   .binaryTarget(
       name: "CirclePostFFI",
       url: "https://github.com/ThorFuchs/CirclePost-SDK/releases/download/bridge-vX.Y.Z/CirclePostFFI.xcframework.zip",
       checksum: "…"
   )
   ```
3. CI of that pull request downloads the published file, compares the checksum and runs `swift test` on macOS against it.
4. After the merge the owner sets the version tag that apps use, starting with `0.1.0`.

The file-existence test goes away. For work on the SDK itself, the environment variable `CIRCLEPOST_FFI_PATH` selects a locally built XCFramework; without it the manifest always names the release.

Consequences:

- The Swift sources and the binary must come from the same interface. UniFFI checks this at run time and stops the program on a mismatch. Apps therefore use version tags, not `main`, where the sources may be ahead of the last binary.
- The root package names an Apple binary on Linux too. The CI job `swift-linux` then checks the manifest only (`swift package dump-package`). The Swift tests on Linux run in the smoke package as today.
- `scripts/build-xcframework.sh` builds for iOS 17 and macOS 14, the package requires iOS 18 and macOS 15. The script is raised to the values of the package.

## 3. SQLite on Apple platforms

| | A. System SQLite | B. Own copy, hidden | C. As today |
|---|---|---|---|
| Copies in the app | one | two | two |
| Wrong copy possible | no | no | yes |
| SQLite version | follows the operating system | fixed by us | fixed by us, if the linker picks it |
| Security fixes | with the system update | need an SDK release | need an SDK release |
| Work | Cargo feature per platform | extra step that hides the symbols of each library slice | none |

**Recommended: A.** `circlepost-mls` gets `bundled` only where the target vendor is not Apple; Linux and Android keep the compiled copy. The core does not need a fixed version or functions of its own: it uses STRICT tables, foreign keys, WAL and `synchronous=FULL`, and sets these itself on every open instead of relying on compile options.

**Open risk.** rusqlite 0.43 states SQLite 3.45.3 as its lowest supported version. Which version iOS 18.0 and macOS 15.0 contain is not confirmed: no reliable source was found, and it has to be read on a device or simulator. The core was therefore tested with the older 3.43.2 (§5): all tests of the two crates pass. If the system version is below 3.45.3, this combination is tested by us but not supported by rusqlite, and each rusqlite update needs the same test again. If the Mac check in step 2 below fails, B is the fallback; hiding the symbols was tried on Linux and works.

Steps:

1. Cargo change and a CI job on Linux that runs the two crates against an external SQLite of the lowest version we support.
2. On a Mac: print `sqlite3_libversion()` on the oldest supported iOS simulator and macOS; run `swift test` and the simulator tests; prove with `nm` that no slice of the XCFramework defines `sqlite3_*`, and with the link map of the demo app that SQLite comes only from the system.
3. Only then the first `bridge-v` release (§2), so that no release carries the second copy.

## 4. Questions for the owner

1. **Distribution as in §2.** Recommended: yes.
2. **SQLite on Apple.** Recommended: A, with B as fallback.

## 5. Evidence (Linux container, 2026-12-22)

| Check | Result |
|---|---|
| `cargo test -p circlepost-mls -p circlepost-ffi` without `bundled`, against a separately built SQLite 3.43.2 | 94 pass, none fail; the test binary defines no `sqlite3_*` function and loads the external library |
| `nm` on the static library as built today (debug) | 287 global `sqlite3_*` symbols |
| C program that prints `sqlite3_libversion()`, linked with our static library first, then SQLite 3.43.2 | prints 3.54.1 |
| the same with the order swapped | prints 3.43.2 |
| the same with our library first and its SQLite symbols hidden (`ld -r`, `objcopy --localize-symbols`) | prints 3.43.2 |
| Apple linker, iOS, macOS | not run |
