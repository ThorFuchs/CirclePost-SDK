# Working on CirclePost-SDK

- The protocol is decided in [CirclePost-Spec](https://github.com/ThorFuchs/CirclePost-Spec). Never redefine wire semantics here. A disagreement becomes an erratum proposal there.
- Target exactly one edition. Change the copied fixtures only together with it, byte for byte.
- [docs/development.md](docs/development.md) says what is where. [CONTRIBUTING.md](CONTRIBUTING.md) says which checks belong to which change. Say what you did not run.
- Protocol rules belong in `rust/circlepost-core`, which does no input or output and has no clock. Swift, Kotlin and the Rust SDK call it and do not repeat a rule.
- Never edit generated files by hand: the UniFFI bindings (`scripts/circlepost-ffi-bindings.sh`), `THIRD-PARTY-NOTICES.txt` (`scripts/third-party-notices.py`) and the list of engine types (`docs/check.py engine`).
- An `=` in a `Cargo.toml` is a decision. The cryptographic crates were checked against vectors, and `rusqlite` stays at 0.40 because of the SQLite of iOS 18 and macOS 15. Change one only with a new decision record.
- Code in the guides is a copy of a test, and the commands come from scripts. Change the source first, see [docs/README.md](docs/README.md).
- A decision record is not rewritten later. Add a new one, and a row in `docs/decisions.md`.
- Do not claim conformance, security or readiness for production. All catalogue cases are NOT_RUN, and nothing has run on a real phone.
- Only the owner sets tags and publishes releases, see [docs/releasing.md](docs/releasing.md). Releases stay pre-releases.
- `docs/frame/` is a copy from the repository `CirclePost`. Change it there.
- Write English in short sentences. Do not name apps that use the SDK, or private projects.
