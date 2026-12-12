# SDK-D12 — Linux terminal client: TUI library spike

**Status:** ACCEPTED — owner decision 2026-12-11: SwiftTUI/swift-tui ("Wir gehen mit Swift TUI")
**Superseded:** 2026-12-12 by [SDK-D16](SDK-D16-rust-sdk-architecture.md) for the terminal client. The Linux terminal chat (S18) builds on the Rust crate `circlepost-cli`. This record stays as the evaluation of the two Swift libraries.
**Date:** 2026-12-11
**Method:** architecture and API review of the two repositories the owner shortlisted. Nothing was built or run. Read-only clones at the commits below.

| | wadetregaskis/TUI | SwiftTUI/swift-tui |
|---|---|---|
| Commit reviewed | `aac8172bf` (2026-12-08) | `72e35cd32` (2026-12-03), latest tag 0.27.0 |
| Version | 0.6.0 in `VERSION`, "not released yet" | public beta, 133 tags |
| Size | ~567k lines source, ~490k tests, ~40 modules | ~235k lines source, ~383k tests, 10 targets |
| Swift floor | tools 6.2, macOS 15 | tools 6.4 (6.4.3 pinned), macOS 15 / iOS 18 |
| Runtime dependencies | none (swift-syntax only for opt-in macros, still resolved) | swift-collections (pinned 1.7.5..<1.7.6), swift-async-algorithms, swift-argument-parser |
| Linux CI | swift 6.2/6.3/6.4 noble, arm64 + x86_64 | ubuntu-24.04 container with swift 6.4.3, plus Windows build |
| Licence | MIT | MIT |
| People | 2 (9,253 + ~790 commits) | 1 (4,379 commits; next human 14) |
| API stability | "public API can change in any commit"; deprecated spellings deleted outright | explicit compatibility policy from 0.21.0 through the rest of 0.x (`docs/MIGRATION-0.21.md`, `docs/COMPATIBILITY.md`), public API baseline CI |
| Concurrency | `@MainActor` App, frame loop suspends per frame | `@MainActor` RunLoop, `@isolated(any)` tasks, NonisolatedNonsendingByDefault |
| Rendering | per-frame body evaluation, line diff, one write per frame, idle when static | cell damage diffing, synchronized output (CSI ?2026), DECSTBM scroll regions |
| Test harness | `TUITesting.TestApp` (public): press, type, paste, resize, virtual clock, snapshots | `RunLoopTestHarness` (`@_spi(Testing)`, covered by the policy): press, paste, mouse, resize, virtual clock, frames |
| Chat fit | `NavigationSplitView`, `defaultScrollAnchor(.bottom)`, `TextField(axis: .vertical)` with Return to submit | no split view (`HStack`), bottom-follow via `ScrollViewReader`, Enter-to-send via `.onKeyPress(.return)` on `TextEditor` |
| Colour fallback | none/16/256/truecolor, NO_COLOR, plain-text mode | none/16/256/truecolor, NO_COLOR, TERM=dumb, ASCII fallback without UTF-8 locale, reader mode |

## Assessment

Both are serious SwiftUI-shaped frameworks with headless test harnesses, Linux CI and good terminal fallbacks. Both have a bus factor of one or two and a very high change rate. Neither is 1.0.

**Recommendation: SwiftTUI/swift-tui**, for architectural reasons:

1. **A stability contract.** It promises source and behaviour compatibility across 0.x from 0.21 and checks it in CI against a public API baseline. wadetregaskis/TUI explicitly allows breaking changes in any commit and removes old spellings without deprecation. For a dependency of a product, a written compatibility policy outweighs a richer API.
2. **Same toolchain as ours.** It targets Swift 6.4.3, which the container and CI already use.
3. **Smaller and more focused.** About 40% of the source size, fewer modules to build, no swift-syntax in the graph.
4. **Rendering designed for terminals.** Cell damage, synchronized output and scroll regions help a growing message log over SSH and tmux.

What we give up: wadetregaskis/TUI is closer to SwiftUI for our screens (split view, scroll anchor, Return-to-submit in a multi-line field). With swift-tui these are three small, local workarounds (`HStack`, `ScrollViewReader`, `.onKeyPress(.return)`).

## Mitigation for either choice

- All chat logic stays in UI-independent `@MainActor @Observable` view models in CircleChatKit (shared with the macOS app). The TUI layer only renders and maps keys, so a later switch costs one thin target.
- Pin an exact version (swift-tui `0.27.0` or later reviewed tag), not a range.
- Keep the TUI in its own SwiftPM target (`circle-chat-tui`) so the framework's build time affects only that target.
- A short build-and-render check on Linux comes first in the TUI phase: one screen in the harness, rendered headless, before any further UI work.
