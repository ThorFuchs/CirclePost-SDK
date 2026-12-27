# Contributing

Thank you for your interest. CirclePost-SDK is a pre-release that one person maintains in spare time, so an answer can take a while. Everyone here follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Where to say what

- **A weakness in security:** never in a public issue. [SECURITY.md](SECURITY.md) says how to report it privately.
- **A bug or an idea:** open an issue. Search for an existing one first.
- **Something about the protocol:** it is decided in [CirclePost-Spec](https://github.com/ThorFuchs/CirclePost-Spec), not here. A gap or a contradiction in the text is an issue there.
- **A larger change:** open an issue before you write it, so that nobody works for nothing. A small fix can be a pull request right away.

## Check your change

[Work on the SDK](docs/development.md) says what is where and what you need. Run the checks for the part you changed:

| You changed | Run |
|---|---|
| Rust | `cargo clippy --locked --workspace --all-targets --manifest-path rust/Cargo.toml -- -D warnings` and `cargo test --locked --workspace --manifest-path rust/Cargo.toml` |
| Swift | On Linux `scripts/circlepost-ffi-swift-smoke.sh`, on a Mac `swift test` |
| Kotlin | `./gradlew test` in `kotlin/` |
| The interface of `rust/circlepost-ffi` or `rust/circlepost-mls` | `scripts/circlepost-ffi-bindings.sh`, which writes the Swift and Kotlin bindings again, then the Swift and Kotlin tests |
| The desktop demo | `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo test --locked --workspace` in `demo/desktop/` |
| A dependency in Rust | `python3 scripts/third-party-notices.py` and `cargo deny --manifest-path rust/Cargo.toml --all-features check advisories sources` |
| What a client sends | `scripts/circle-s04-interop.sh` against a checkout of a server |
| Pages in `docs/` | [How the site is built](docs/README.md) |

## Pull requests

- One change for each pull request, against `main`. Say why, and link the issue.
- Say which checks you did not run. CI runs them all.
- Add a line under "Unreleased" in the [changelog](CHANGELOG.md) if somebody who uses this would notice the change.
- Write English in short sentences. Do not claim conformance, security or readiness for production.
- A decision that lasts gets a record in [docs/decisions](docs/decisions.md). An existing record is not rewritten.

Your contribution is under the [Apache License 2.0](LICENSE), like the rest (section 5 of the licence). There is no other agreement to sign.
