# SDK-D23 — Apple distribution and one SQLite

**Status:** ACCEPTED — owner decision 2026-12-22 ("Ja, SQLite vom System": §2 and option A of §3). The Rust side and the workflows are implemented (§6) and checked on a Mac (§5); the first release is `0.1.0` (§6). Releases and tags are made by the owner only.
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

**Oldest system version.** macOS 15.8.3 and the iOS 18.5 simulator contain SQLite 3.43.2 (measured by the workflow of §6); macOS 27.3 and iOS 27.2 contain 3.54.0. rusqlite 0.41 and later call `sqlite3_set_clientdata`, which 3.43.2 does not have: a test bundle with rusqlite 0.43 did not load on macOS 15. The core therefore uses **rusqlite 0.40.2**, the last version without that call. It names 3.34.1 as its lowest supported SQLite.

Consequences: rusqlite stays at 0.40 until the package requires systems with SQLite 3.45.3 or newer. The compiled copy on Linux and Android goes from 3.54.1 to 3.53.2, because one Cargo workspace can hold only one version. If a fix is needed that exists only in a newer rusqlite, B is the fallback; hiding the symbols was tried on Linux and works.

Steps:

1. Cargo change and a CI job on Linux that runs the two crates against an external SQLite of the lowest version we support.
2. On a Mac or a macOS runner: print `sqlite3_libversion()` on the oldest available iOS 18 simulator and macOS 15; run `swift test` and the simulator tests; prove with `nm` that no slice of the XCFramework defines `sqlite3_*`, and with the link map of the demo app that SQLite comes only from the system.
3. Only then the first `bridge-v` release (§2), so that no release carries the second copy.

## 4. Questions for the owner (decided 2026-12-22: both as recommended)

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
| Mac (macOS 27.3, Xcode 27.2): `scripts/build-xcframework.sh`, `scripts/apple-sqlite-check.sh` | pass; no slice (macOS, iOS, iOS simulator) defines SQLite; the system version is 3.54.0 on macOS 27.3 and in the iOS 27.2 simulator |
| the same Mac: `swift test` | 104 tests: 91 pass, 13 skipped, none fail |
| the same Mac: link map of the iOS demo app (simulator, debug) | SQLite comes only from `libsqlite3.tbd` of the iOS SDK; the app defines no `sqlite3_*` function |
| macOS 15 runner (Xcode 26.3), rusqlite 0.43 | XCFramework and symbol check pass; `swift test` does not start: `Symbol not found: _sqlite3_set_clientdata` |
| `scripts/system-sqlite-test.sh` on Linux with rusqlite 0.43 | fails and names `sqlite3_set_clientdata` |
| the same with rusqlite 0.40.2 | 94 tests pass; all 48 SQLite functions the library names exist in 3.43.2, and it defines none |
| release build for a device, physical iOS 18 device | not run |

## 6. Implementation

- `rust/circlepost-mls/Cargo.toml`: `bundled` for every target except Apple. `cargo tree` shows it for Linux and Android and not for `aarch64-apple-ios` and `aarch64-apple-darwin`.
- `Package.swift`: the target `CirclePost` links `sqlite3`.
- `scripts/system-sqlite-test.sh` (CI job `rust`): the two crates on Linux against SQLite 3.43.2 with the options in which Apple's build differs from our copy. 94 tests pass, the static library defines no SQLite function, and every SQLite function it names exists in 3.43.2.
- `scripts/apple-sqlite-check.sh` and `.github/workflows/apple.yml`: XCFramework, symbol check of every slice, SQLite versions and `swift test` on a `macos-15` runner, which has iOS 18 simulators. Both scripts pass on a Mac.
- `.github/workflows/bridge-release.yml`: builds the draft release of §2 step 1, started by hand on `main`.
- `scripts/build-xcframework.sh` builds for iOS 18 and macOS 15.

Prepared on 2026-12-24 for the first release, with the steps in [releasing.md](../releasing.md):

- `Package.swift` has the constant `bridgeRelease` with the version and checksum of the published file. `CIRCLEPOST_FFI_PATH` comes first. The test for a local file is gone.
- `swift-linux` checks the manifest with `swift package dump-package`, without and with `CIRCLEPOST_FFI_PATH`.
- `scripts/swift-consumer-check.sh` builds and runs a new app that depends on the package: by path with the local build, by Git address with the published file.
- `apple.yml` has the job `published-release` for §2 step 3. It runs only in a pull request that changes `bridgeRelease`.
- The draft also carries `THIRD-PARTY-NOTICES.txt`, because the library contains about 190 crates whose licences ask for it. It is marked as a pre-release: the website job stops at the first stable release.

**First release (2026-12-25).** The owner ran `bridge-release.yml` on `23b8bc2` and got `bridge-v0.1.0`, a file of 91 MB. The pull request that names it in `Package.swift` tests the published file with the job `published-release`.

**Compile options.** Apple's SQLite is built with `THREADSAFE=2`, `DEFAULT_WAL_SYNCHRONOUS=1`, `DQS=3` and without extension loading. The core depends on none of the other defaults of our copy:

- Threads: rusqlite opens every connection with `SQLITE_OPEN_NO_MUTEX`, so our copy runs in the same multi-thread mode; the engine keeps its one connection behind a mutex.
- Durability: `synchronous=FULL`, `journal_mode=WAL` and `foreign_keys=ON` are set on every open.
- Extensions, full-text search and sessions are not used.
