<!-- description: How the SDK gets a version that an app can load. -->
# Release the SDK

There is no release yet. This page is for the owner of the repository: only they publish releases and set tags. Why it works this way is in [SDK-D23](decisions/SDK-D23-apple-distribution-and-sqlite.md) for Swift and in [SDK-D28](decisions/SDK-D28-kotlin-rust-and-command-line-downloads.md) for Kotlin, Rust and the command line.

A version needs two releases, because the package names the checksum of a file that has to exist first:

- **`bridge-vX.Y.Z`** holds `CirclePostFFI.xcframework.zip`, the Rust core for iOS, the iOS simulator and macOS.
- **`X.Y.Z`** is the tag that apps use. Its `Package.swift` names the file above. The release carries the Maven repository for Kotlin and the command line tool, and Rust uses the tag itself.

Both numbers start at `0.1.0` and need not be equal later: a version that changes only Swift files keeps the last bridge.

## Steps

1. **Build the draft.** On GitHub, open *Actions*, *Bridge release draft*, *Run workflow*, and enter the version without a `v`, such as `0.1.0`. The workflow builds the XCFramework from `main`, runs the checks and the Swift tests against it, and creates a draft. Its summary shows the line for step 3.
2. **Publish the draft.** On *Releases*, open the draft, keep *Set as a pre-release* selected, and publish it. This sets the tag `bridge-v0.1.0`. From here on the file must not change.
3. **Name the file in the package.** A pull request puts the line from step 1 into `Package.swift`, replaces “There is no release” in the documentation and dates the section in `CHANGELOG.md`. Its job `published-release` downloads the published file, compares the checksum, runs `swift test` and builds a new app that loads the package by address.
4. **Set the version.** After the merge, set the tag on that commit. Do not create the release by hand: the workflow *Packages* builds the files, tries them on every system and then creates the pre-release with the text from `CHANGELOG.md`.

   ```text
   git fetch origin main
   git tag 0.1.0 origin/main
   git push origin 0.1.0
   ```

The bridge and the Swift files must have the same interface. So nothing that changes the interface of `rust/circlepost-ffi` may reach `main` between steps 1 and 4. If it did, start again with the next bridge version.

Both releases stay marked as pre-releases until the SDK is supported. The website shows `main` and refuses to publish once there is a stable release.

## After the first release

- `Package.swift` always takes the published file. To work on the SDK with your own build, set `CIRCLEPOST_FFI_PATH`:

  ```text
  scripts/build-xcframework.sh
  export CIRCLEPOST_FFI_PATH=build/xcframework/CirclePostFFI.xcframework
  swift test
  ```

- On `main`, the Swift files may be ahead of the last bridge. The library then stops the app at its first call. Apps therefore use a version, not the branch `main`.
- `scripts/third-party-notices.py` writes the licences of all crates in the library. The release carries them, and CI fails when they are out of date.
