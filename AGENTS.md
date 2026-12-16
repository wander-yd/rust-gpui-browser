# rust-gpui-browser: guide for AI assistants

A fast, low-memory browser prototype: a Rust shell drawn with GPUI, with the web engine behind a swappable trait (`src/engine.rs`). The live code is on the prototype branch / PRs; the CEF engine (`src/cef_engine/`) is embedded as a windowed child window below the GPUI toolbar. Servo was benchmarked and is not the chosen engine (no WebExtensions support).

The owner writes in English and Chinese and decides what gets built. Reply in the language he writes in. His general working rules are in his private kit (`portable-ai-brain/maintenance/working-rules.md`); this file adds what is specific to this repository and wins where they differ.

## Before planning a new feature

Read `docs/decisions.md` first (and `docs/windows-verification.md` for Windows checks). If a plan conflicts with a recorded decision, name both, explain the trade-off and wait for the owner. Check the owner's reuse index (`portable-ai-brain/maintenance/reuse-index.md`) before building something new.

## Rules, and why

1. **Plan first, wait for "go".** Short step-by-step plan naming model tier and effort. *Why: he wants to see each step before deciding.*
2. **Bugs: failing test first.** *Why: so the bug cannot come back.*
3. **Green CI and a code review before merge.**
4. **One concern per PR; small fixes batched.**
5. **Merge rules:** PRs merge themselves (squash) when CI is green and the review is clean, except the first PR of a new area and anything touching saving, sync or data format (those need the owner's go). Never push prototype code straight to `main`.
6. **Do not ask implementation details.** Decide, document, log deviations in the PR body and `docs/decisions.md`.
7. **Do not mark a task done from memory.** Check the repo and `git log` first.
8. **Measure, don't guess.** Speed and memory claims need numbers from `bench/`.

## Commands

| Task | Command |
|---|---|
| Check | `cargo check` |
| Test | `cargo test` |
| Build | `cargo build --release` (needs CEF libs; see `docs/windows-verification.md`) |
| Windows build | GitHub Actions `windows-build.yml` |
| Benchmark | `python3 bench/measure.py` |

## Code map

| Path | Owns |
|---|---|
| `src/engine.rs` | Engine trait, the swap point |
| `src/cef_engine/` | CEF implementation, key mapping, native child-window code for X11 and Windows |
| `src/shell.rs`, `src/main.rs` | GPUI window and toolbar |
| `src/tabs.rs`, `src/address.rs`, `src/options.rs` | Tab, address and option logic (calculation only) |
| `src/text_input.rs` | Text input with IME |
| `bench/` | Memory/speed measurement scripts |

## Do not

- Skip, disable or delete a test to get green.
- Rewrite or force-push `main`.
- Start work the owner has not said go to.
