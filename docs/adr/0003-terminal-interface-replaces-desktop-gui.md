# ADR 0003 — The terminal interface replaces the desktop GUI

- **Status:** accepted
- **Date:** 2026-12-27
- **Tracking issue:** [#242](https://github.com/SupremeCommanderHedgehog/nexthop/issues/242)

## Context

The desktop app used Tauri and React. It brought in most of the
project's Rust dependencies, every npm package, a system WebView, and
17 advisory exceptions in `deny.toml`. That meant supply-chain exposure,
slow builds, and a steady stream of update PRs, for a form and a
statistics view.

## Decision

Replace it with a terminal interface built on `ratatui`, run by default.
It covers every config setting, including those the desktop form never
offered. Ship plain zips instead of installers.

- `--no-gui` keeps its name and meaning, since services rely on it.
- `--tui` stays accepted, so commands written for 0.7 keep working.
- The config stays in the desktop app's folder (`me.krypte.nexthop`), so
  settings carry over.
- The crate stays in `src-tauri/`. The name is now historical; renaming
  it is a separate change.

## Consequences

- `Cargo.lock` goes from 492 packages to 171, and npm is gone.
- The interface needs a terminal and is less discoverable than a window.
- Without installers there are no menu entries or automatic uninstall.
