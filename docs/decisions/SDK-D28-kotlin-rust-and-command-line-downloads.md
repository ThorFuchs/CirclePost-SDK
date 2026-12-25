# SDK-D28 — Downloads for Kotlin, Rust and the command line

**Status:** PROPOSED on 2026-12-25. The owner has approved the wave that asks for these packages; merging the pull request with this record accepts the choices of §2.
**Date:** 2026-12-25
**Baseline:** [SDK-D23](SDK-D23-apple-distribution-and-sqlite.md), which covers the Swift package. No wire format and no public interface changes.

## 1. Problem

The Swift package loads its Rust core from a release. Whoever uses Kotlin, Rust or the command line tool has to build from a checkout, with Rust, a JDK and for Android the NDK.

## 2. Choices

| | Choice | Why not the usual place |
|---|---|---|
| Kotlin and Android | A Maven repository as a zip file in the GitHub release. An app unpacks it and names the directory | Maven Central needs an account, a proven name and a signing key of the owner, and nothing there can ever be deleted. GitHub Packages asks for a login even to read |
| Rust | The Git address with the tag | crates.io can't delete a version either, and all crates would have to go there, also the inner ones |
| Command line | One file for each system in the GitHub release | |

- The Maven group is `io.github.thorfuchs.circlepost`. Maven Central gives that name to the owner of the GitHub account, so a later move there changes no app. The packages in the code stay `org.circlepost`.
- On a computer an app adds `circlepost-natives`, one jar with the Rust library for Linux, macOS (both x86-64 and ARM64) and Windows (x86-64). JNA finds it there. An Android app gets the libraries from `circlepost-android`.
- The Linux files are built on Ubuntu 22.04 and need glibc 2.35 or later.
- Nothing is signed by a known publisher. macOS and Windows warn about the command line tool if a browser loaded it.
- All packages have one version, checked by `scripts/release-version.sh`.

## 3. How a release is made

`.github/workflows/packages.yml` builds everything and tries it in new apps: on the JVM of four systems, as an Android app, and as a Rust program from Git. It does so in pull requests too. Only a tag of the owner publishes, see [Release the SDK](../releasing.md).

## 4. Evidence (Linux container, 2026-12-25)

| Check | Result |
|---|---|
| `scripts/kotlin-consumer-check.sh` with the library for Linux x86-64 | a new app loads the library from the jar and opens the engine |
| `scripts/rust-consumer-check.sh` | a new program builds from Git without our lock file and opens the engine |
| Android, macOS, Windows, Linux on ARM64 | not run here; `packages.yml` does it |
| Publishing | not run; it needs a tag |
