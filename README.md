<!-- circlepost-banner:start -->
<h1 align="center" id="circlepost-sdk">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/identity/dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/identity/light.svg">
    <img alt="CirclePost SDK" src="docs/identity/light.png" width="100%">
  </picture>
</h1>
<!-- circlepost-banner:end -->

[![CI](https://github.com/ThorFuchs/CirclePost-SDK/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/ThorFuchs/CirclePost-SDK/actions/workflows/ci.yml)
[![Protocol edition 0.1.0-draft.23](https://img.shields.io/badge/protocol-0.1.0--draft.23-9E1B5B.svg)](https://github.com/ThorFuchs/CirclePost-Spec)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)

**The client SDK for CirclePost: private, end-to-end encrypted Circles without accounts, for Swift and Kotlin apps on a shared Rust core.**

## What CirclePost is

CirclePost lets a small group of two to eight people exchange messages privately. Such a group is called a Circle. There are no accounts, phone numbers or directories: members meet by scanning a QR code or typing a short code. Messages are end-to-end encrypted with MLS ([RFC 9420](https://www.rfc-editor.org/rfc/rfc9420)). The server in between, the Delivery Service, stores the encrypted messages for a limited time and keeps them in order. It cannot read them.

An app uses this SDK to form a Circle, encrypt and sign its messages, send and fetch them, and keep its state on the device.

## How the repositories fit together

```text
app + CirclePost-SDK  --- HTTPS /v1 --->  Delivery Service
encrypts and signs                        stores and orders encrypted messages
                                          (CirclePost-Server or CirclePost-Cloudflare)

CirclePost-Spec defines what both sides must do.
```

| Repository | Role |
|---|---|
| [CirclePost-Spec](https://github.com/ThorFuchs/CirclePost-Spec) | The protocol: normative text, OpenAPI, test vectors and conformance catalogue |
| **CirclePost-SDK** (this repository) | The client side: a Rust core with SDKs for Swift, Kotlin and Rust, a command line tool and demo chats |
| [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server) | A self-hosted Delivery Service in Swift, and the Circle Monitor app for macOS |
| [CirclePost-Cloudflare](https://github.com/ThorFuchs/CirclePost-Cloudflare) | A Delivery Service on Cloudflare Workers and Durable Objects, with a setup page |
| [CirclePost](https://github.com/ThorFuchs/CirclePost) | The start page, and the [Playground](https://thorfuchs.github.io/CirclePost/playground/): a Mac app that runs the server and several people in one window |

The specification decides. A change to the protocol starts there as a numbered [erratum](https://github.com/ThorFuchs/CirclePost-Spec/blob/main/spec/errata/README.md), and the implementations follow.

## Start

[Add it to an app](docs/guides/install.md) has the lines for each language, and [Build it](docs/guides/build.md) the way from a checkout. [Your first Circle](docs/guides/first-circle.md) then shows the same path in every language: form a Circle, send, pull and leave.

**Swift**, for iOS 18 and macOS 15. Add the package `https://github.com/ThorFuchs/CirclePost-SDK.git` with the exact version 0.1.0.

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#member -->
```swift
let member = try await anna.chat(circle.formationID).member
try await member.recover()
let session = try member.session()
```

**Kotlin**, for the JVM and Android 10. The release has a Maven repository as a zip file.

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#member -->
```kotlin
val member = anna.chat(circle.formationId).member
member.recover()
val session = member.session()
```

**Rust**, for macOS, Windows and Linux. Use the crate `circlepost` from Git with the tag `0.1.0`.

<!-- from: rust/circlepost-chat/tests/guide.rs#member -->
```rust
let member = CircleMember::open(engine, client, FormationId::parse(&circle)?, keys).await?;
member.recover().await?;
let session = member.session().await?;
```

**Command line**, for two people in two terminals:

```bash
circlepost-cli -p anna circle new --lan Eva
circlepost-cli -p eva circle join --lan
circlepost-cli -p anna send "Hello Eva"
```

## Status

Version 0.1.0 is a preview for developers. There is no supported release yet, and no conformance or security claim. The tests of the Swift, Kotlin and Rust SDKs run on Linux, macOS, the iOS simulator and the Android emulator, not on real phones. [Status](docs/status.md) lists what was tested where, and the [roadmap](docs/roadmap.md) what comes next.

## Documentation

The [website](https://thorfuchs.github.io/CirclePost-SDK/) shows these pages for the main branch, together with the references for Swift, Kotlin and Rust.

- **Start:** [Add it to an app](docs/guides/install.md) · [Your first Circle](docs/guides/first-circle.md) · [Build it](docs/guides/build.md)
- **Guides:** [Formation](docs/guides/formation.md) · [Sessions](docs/guides/sessions.md) · [Keys and storage](docs/guides/keys-and-storage.md) · [Recovery after a crash](docs/guides/recovery.md) · [The states of a message](docs/guides/message-states.md) · [Client admission](docs/guides/admission.md) · [Command line](docs/guides/command-line.md)
- **Demo apps:** [Circle Chat](docs/guides/demos.md) for iOS, Android and computers
- **Project:** [Work on the SDK](docs/development.md) · [Decisions](docs/decisions.md) · [How the site is built](docs/README.md)

## Contribute

[CONTRIBUTING.md](CONTRIBUTING.md) says how to report something and which checks a change needs, the [changelog](CHANGELOG.md) what has changed. Weaknesses in security are [reported privately](SECURITY.md).
