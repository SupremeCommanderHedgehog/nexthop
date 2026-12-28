# nexthop

[![Rust CI](https://github.com/SupremeCommanderHedgehog/nexthop/actions/workflows/rust.yml/badge.svg)](https://github.com/SupremeCommanderHedgehog/nexthop/actions/workflows/rust.yml)
[![Latest release](https://img.shields.io/github/v/release/SupremeCommanderHedgehog/nexthop?sort=semver)](https://github.com/SupremeCommanderHedgehog/nexthop/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE.md)

A raw TCP/UDP relay with cross-protocol forwarding, multicast/broadcast support,
per-destination back-pressure, token-bucket rate limiting, and live config reload.
A single program with an interactive terminal interface, and a headless mode for
running as a service or in CI pipelines.

---

## Download

Every [GitHub release](https://github.com/SupremeCommanderHedgehog/nexthop/releases/latest)
has a zip per platform:

| Platform | File |
|----------|------|
| Windows (x64) | `nexthop-v<version>-windows-x86_64.zip` |
| macOS (Apple Silicon + Intel) | `nexthop-v<version>-macos-universal.zip` |
| Linux (x86_64, glibc 2.35 or newer) | `nexthop-v<version>-linux-x86_64.zip` |

Unzip it anywhere and run `nexthop` from a terminal; there is nothing to install. To
check a download, compare it with the release's `SHA256SUMS`:

```sh
sha256sum --check --ignore-missing SHA256SUMS      # Linux
shasum -a 256 --check --ignore-missing SHA256SUMS  # macOS
Get-FileHash nexthop-*.zip                         # Windows (PowerShell)
```

The checksums show that a download is intact. To check that it was built from this
repository's source by its release workflow, use the
[GitHub CLI](https://cli.github.com):

```sh
gh attestation verify nexthop-*.zip --repo SupremeCommanderHedgehog/nexthop
```

The programs are not signed, so the system may warn about them:

- **Windows** — SmartScreen: choose **More info**, then **Run anyway**.
- **macOS** — remove the download mark with
  `xattr -d com.apple.quarantine nexthop`, run in the unzipped folder.

### Upgrading from the desktop app

Versions up to 0.7 came with a desktop app and installers. The terminal interface
replaces it and opens the same config file, so your settings carry over. Removing the
old app does not need the config; if an uninstaller offers to delete the app's data,
decline.

| Installed from | Remove it with |
|----------------|----------------|
| `.exe`, `.msi` | Windows **Settings → Apps** |
| `.dmg` | Drag **nexthop** from Applications to the Trash |
| `.deb` | `sudo apt remove nexthop` |
| `.rpm` | `sudo dnf remove nexthop` |
| `.AppImage` | Delete the file |

---

## Features

- **Cross-protocol forwarding** — receive on TCP and forward to UDP, or vice versa
- **Unicast, broadcast, and multicast** — IPv4 and IPv6 multicast group membership
- **Several inputs** — each with its own destinations, in one process and one config
- **Multiple destinations** — fan out each input to many endpoints simultaneously
- **Per-destination overflow policy** — `drop_newest` (default) or `block` (back-pressure)
- **Token-bucket rate limiting** — a bytes/sec cap with burst allowance: shared, per input or per destination
- **Transforms** — per destination: filter by size or regex, swap byte order, prepend a timestamp
- **Live config reload** — add, remove and change inputs, destinations and rate limits without a restart; whatever did not change keeps its connections
- **Health endpoint** — optional HTTP `/health`, `/stats`, and Prometheus `/metrics` server for monitoring
- **Terminal interface + headless** — a form for every setting, live statistics and logs; `--no-gui` for server deployments
- **Dark / light theme**

---

## Building

With a current stable [Rust toolchain](https://rustup.rs):

```sh
cargo build --release                        # target/release/nexthop
cargo build --release --no-default-features  # headless only, fewer dependencies
```

---

## Running

### Terminal interface (default)

```sh
nexthop
nexthop --config nexthop.toml
```

Edits the configuration, starts and stops the relay, and shows live statistics and
logs. Without `--config` it uses a config file in your user data folder. See
[MANUAL.md](MANUAL.md#terminal-interface) for its location and the keys.

### Headless mode

```sh
nexthop --no-gui --config /etc/relay/production.toml

# JSON-structured logs for Loki / Datadog / etc.
nexthop --no-gui --log-format json --config production.toml
```

The relay starts immediately and logs to stdout. Ctrl-C triggers a graceful shutdown.

### CLI reference

| Flag | Short | Default | Description |
|------|-------|---------|-------------|
| `--config <FILE>` | `-c` | `nexthop.toml` with `--no-gui`, otherwise in your user data folder | Path to the TOML config file |
| `--log-format <FORMAT>` | — | `text` | `text` or `json`, with `--no-gui` |
| `--no-gui` | — | off | Run headless, without the terminal interface |
| `--tui` | — | on | Run the terminal interface. The default, so rarely needed |
| `--help` | `-h` | — | Print help |
| `--version` | `-V` | — | Print version |

---

## Quick-start config

```toml
[general]
log_level           = "info"
stats_interval_secs = 30
channel_capacity    = 1024
max_payload_size    = 65535

[[routes]]

[routes.source]
protocol = "udp"
mode     = "server"
address  = "0.0.0.0:10000"

[[routes.destinations]]
protocol        = "udp"
mode            = "client"
address         = "127.0.0.1:20000"
overflow_policy = "drop_newest"
```

Save as `nexthop.toml` and run `nexthop --config nexthop.toml`, or fill in the same
settings in the form. [config.example.toml](config.example.toml) has more to copy from,
and [MANUAL.md](MANUAL.md#configuration-file) is the full reference, including multicast,
rate limiting, transforms, and the health endpoint.

---

## Testing

```sh
cargo test --workspace
cargo test --no-default-features  # without the terminal interface
```

---

## Developing

This repo ships a [`pre-commit`](https://pre-commit.com/) configuration that
runs gitleaks on every commit, plus `cargo fmt --check` and
`cargo clippy -- -D warnings` on commits that touch Rust files. Install it once
per checkout so problems are caught locally before they reach CI:

```sh
pip install pre-commit       # one-time, system-wide
pre-commit install           # per-checkout, installs the git hook

# Rescan the whole tree on demand:
pre-commit run --all-files
```

---

## SBOM

Each tagged release ships with two Software Bill of Materials files
attached to the GitHub release page:

| File | Format |
|------|--------|
| `nexthop-vX.Y.Z.spdx.json` | [SPDX JSON](https://spdx.dev/) |
| `nexthop-vX.Y.Z.cdx.json` | [CycloneDX JSON](https://cyclonedx.org/) |

Both are generated by `anchore/syft` in the release workflow and cover
the Rust dependency graph of the tagged commit. Either format
is consumable by standard supply-chain tooling — e.g. Grype, Trivy,
Dependency-Track.

---

## Compatibility

[COMPATIBILITY.md](COMPATIBILITY.md) defines what counts as a breaking
change. The config schema, CLI flags, HTTP endpoints, and exit codes
are the contractual surfaces; internal Rust APIs, log text, and the
terminal interface's layout are not. Read this before you write tooling against `nexthop`.

---

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for dev setup, commit conventions,
signing requirements, and the bar for getting changes merged.

---

## License

GPL-3.0-or-later — see [LICENSE.md](LICENSE.md) for details.
