# nexthop Manual

A raw TCP/UDP relay with cross-protocol forwarding, multicast support, per-destination
back-pressure, rate limiting, live config reload, and an interactive terminal interface.

The CLI, the TOML config schema documented below, the `/health` /
`/stats` / `/metrics` endpoints, and the process exit codes are all
contractual surfaces — see [COMPATIBILITY.md](https://github.com/SupremeCommanderHedgehog/nexthop/blob/master/COMPATIBILITY.md) for
what counts as a breaking change.

---

## Command-line options

```
nexthop [OPTIONS]
```

| Flag | Short | Default | Description |
|------|-------|---------|-------------|
| `--config <FILE>` | `-c` | see below | Path to the TOML configuration file. |
| `--log-format <FORMAT>` | — | `text` | Log output format, with `--no-gui`. `text` emits human-readable lines; `json` emits newline-delimited JSON suitable for Loki, Datadog, and similar aggregators. |
| `--no-gui` | — | off | Run the relay without the terminal interface, logging to stdout. |
| `--tui` | — | on | Run the [terminal interface](#terminal-interface). This is the default. Cannot be combined with `--no-gui`. |
| `--help` | `-h` | — | Print help and exit. |
| `--version` | `-V` | — | Print version and exit. |

Without `--config`, `--no-gui` reads `nexthop.toml` in the current folder, and the
terminal interface uses the file in your [user data folder](#terminal-interface).

### Examples

```sh
# Terminal interface (default)
nexthop

# The same, with a config file of your choice
nexthop --config /etc/relay/production.toml

# Headless mode — logs to stdout
nexthop --no-gui --config /etc/relay/production.toml

# Emit JSON logs for a log aggregator (headless)
nexthop --no-gui --log-format json

# Both together
nexthop --no-gui -c /etc/relay/production.toml --log-format json
```

The log level is set by the `general.log_level` config key. The `RUST_LOG` environment
variable is not used.

---

## Terminal interface

`nexthop` runs an interactive interface in the terminal. The path of its config file is
shown at the top of the screen. Without `--config` it is the file the former desktop app
used, so settings made there carry over:

| OS | Default config file |
|----|---------------------|
| Linux | `~/.local/share/me.krypte.nexthop/nexthop.toml` (or under `$XDG_DATA_HOME`) |
| macOS | `~/Library/Application Support/me.krypte.nexthop/nexthop.toml` |
| Windows | `%APPDATA%\me.krypte.nexthop\nexthop.toml` |

Keys that work on every tab:

| Key | Action |
|-----|--------|
| `F1` `F2` `F3`, `Ctrl-N` / `Ctrl-P` | Show a tab; next or previous tab. |
| `Ctrl-R` or `F5` | Start or stop the relay. |
| `Ctrl-S` | Save the configuration (or the preferences, on that tab). |
| `Esc` | Dismiss the status message. |
| `Ctrl-Q`, `Ctrl-C` | Quit. Asks first if the relay is running or there are unsaved changes. |

Tabs, fields and buttons can also be clicked, and the mouse wheel scrolls.

**Configuration** is a form for every setting in the config file. Only fields that apply are shown, and
invalid values are marked as you type.

The form shows one input at a time, with its own destinations and rate limit.
"Show input" at the top switches between them, and the buttons below it add or
remove one. Saving checks all of them. The general settings and the rate limit
at the bottom are shared.

| Key | Action |
|-----|--------|
| `↑` / `↓`, `Tab` | Move between fields. Typing replaces the field's text; press `←`, `→`, `Home` or `End` first to edit it. |
| `←` / `→` | Change a choice. |
| `Enter`, `Space` | Open a pick list, press a button, or show and hide a destination's fields. |
| `Delete` | Remove a destination (on its summary line), a transform, or the shown input (on "Show input"). |
| `Shift` + `↑` / `↓` | On a transform, move it earlier or later in the pipeline. |

Starting the relay saves changes first, and saving needs the relay to be
stopped. Saving rewrites the file without its comments, so the form asks first if there
are any.

A file from version 0.8 or older is converted when you agree to it. The
original, with its comments, is kept beside it as `nexthop.toml.bak`. An
earlier backup is never overwritten; the next one is called `.bak2`.

**Monitoring** shows the live statistics of every input, whether it is
running, off or failed and why, and the log.

| Key | Action |
|-----|--------|
| `+` / `-` | Refresh the statistics less or more often (0.1 s – 60 s). |
| Arrows, `PgUp` / `PgDn` | Scroll. |
| `l` | Switch the log between a panel, full screen and hidden. |
| `s`, `q` | Start or stop the relay; quit. |

**Preferences** switches between the dark and light theme. `Ctrl-S` stores the
choice in `preferences.toml`, next to the config file.

The terminal interface needs an interactive terminal, and exits with code 2 without one. To run the relay
as a service, use `--no-gui`.

---

## Configuration file

The file is [TOML](https://toml.io). It has a list of inputs, called
routes, each with its own destinations:

| Section | Required | Description |
|---------|----------|-------------|
| `[general]` | yes | Global process settings. |
| `[rate_limit]` | no | Token-bucket rate limiter shared by every destination that has no limit of its own or of its input. Omit the section entirely for unlimited throughput. See [Rate limiting](#rate-limiting) for the precedence rules. |
| `[[routes]]` | yes (≥ 1) | One input with its destinations. Repeat the header for each input. The tables below belong to the `[[routes]]` header above them. |
| `[routes.source]` | yes | The endpoint this input reads from. |
| `[routes.rate_limit]` | no | A limit for this input's destinations, used instead of the global one. |
| `[[routes.destinations]]` | yes (≥ 1) | The endpoints this input is sent to. Repeat the header for each destination. |

### Files from version 0.8 and older

Up to 0.8 a file had a single `[source]` and `[[destinations]]` at the top
level. Such a file is no longer accepted: `--no-gui` exits with code 1 and a
message. Open it in the terminal interface to convert it, or edit it by hand:

1. Add a `[[routes]]` line above `[source]`.
2. Rename `[source]` to `[routes.source]`, `[[destinations]]` to
   `[[routes.destinations]]`, and `[[destinations.transforms]]` to
   `[[routes.destinations.transforms]]`.
3. Leave `[rate_limit]` as it is.

---

### `[general]`

```toml
[general]
log_level           = "info"   # optional — default: "info"
stats_interval_secs = 30       # optional — default: 30
channel_capacity    = 1024     # optional — default: 1024
max_payload_size    = 65535    # optional — default: 65535
health_port         = 9090     # optional — omit to disable
health_bind_addr    = "::"     # optional — omit for dual-stack default
```

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `log_level` | string | `"info"` | Minimum log level. Accepted values: `"trace"`, `"debug"`, `"info"`, `"warn"`, `"error"`. |
| `stats_interval_secs` | integer | `30` | How often (in seconds) each endpoint logs a statistics summary. A final summary is also logged on shutdown. |
| `channel_capacity` | integer | `1024` | Depth of the internal per-destination queue (number of payloads). Must be at least 1. When the queue is full the destination's `overflow_policy` determines what happens. |
| `max_payload_size` | integer | `65535` | Maximum payload in bytes. Larger UDP datagrams are dropped and counted in `dropped_oversize`. TCP is a byte stream, so nothing is dropped: each read takes at most this many bytes. Must be > 0. |
| `health_port` | integer | *(disabled)* | TCP port for the built-in HTTP health/stats server. When set, the server listens on both `0.0.0.0` and `::` by default (see `health_bind_addr`). See [Health endpoint](#health-endpoint) below. Omit the key to disable completely. |
| `health_bind_addr` | string | *(dual-stack)* | Override for the health server's bind interface. When omitted, the server binds **both** `0.0.0.0` (IPv4) and `::` (IPv6) so it is reachable on every interface. Set to a specific IP to restrict — e.g. `"127.0.0.1"` for IPv4 loopback only, `"::1"` for IPv6 loopback only, `"::"` for all-IPv6 only. The IPv6 listener is bound with `IPV6_V6ONLY=true` to avoid v4-mapped behaviour differences across platforms. |

---

### `[[routes]]`

```toml
[[routes]]
enabled = true   # optional
```

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `enabled` | boolean | `true` | `false` keeps the input in the file without running it. At least one input must be enabled. |

Inputs run independently. If one fails, for example because its port is in
use, the others carry on, and `/health` and the Monitoring tab name it. It is
not retried by itself: change it in the file, switch it off and on, or restart
the relay. The process exits with code 1 once
no input is left running.

An input is known by its source's `name`, or by its protocol and address
without one. Two inputs cannot share a name or an address.

---

### `[routes.source]`

The endpoint from which this input reads data.

```toml
[routes.source]
name                      = "ingest"      # optional
protocol                  = "udp"         # required: tcp | udp
mode                      = "server"      # required: server | client
address                   = "0.0.0.0:10000" # required
cast_mode                 = "unicast"     # optional: unicast | broadcast | multicast
multicast_interface       = "0.0.0.0"     # optional (multicast IPv4 only)
multicast_interface_index = 0             # optional (multicast IPv6 only)
multicast_ttl             = 2             # optional (multicast IPv4 only)
reconnect_delay_ms        = 2000          # optional (client mode only)
```

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `name` | string | *(address string)* | Human-readable label used in log output and stats reports. Defaults to the `address` value when omitted. Must differ between inputs. |
| `protocol` | string | *(required)* | Transport protocol. `"tcp"` or `"udp"`. |
| `mode` | string | *(required)* | `"server"` — bind and accept/receive incoming connections. `"client"` — connect outward to `address` and reconnect on disconnect. |
| `address` | string | *(required)* | `IP:port` to bind (server mode) or connect to (client mode). Host names are not accepted. Write IPv6 addresses in brackets, e.g. `"[::1]:10000"`. Use `0.0.0.0` to listen on all IPv4 interfaces. |
| `cast_mode` | string | `"unicast"` | UDP delivery mode. `"unicast"` — standard point-to-point. `"broadcast"` — receive from the subnet broadcast address. `"multicast"` — join a multicast group. Ignored for TCP. |
| `multicast_interface` | string | `"0.0.0.0"` | IPv4 address of the local NIC to use when joining a multicast group. Ignored unless `cast_mode = "multicast"`. Must be an IP address, not an interface name. |
| `multicast_interface_index` | integer | `0` | Interface index for IPv6 multicast group membership. Ignored unless `cast_mode = "multicast"` with an IPv6 address. |
| `multicast_ttl` | integer | `16` | IP TTL for multicast datagrams. Ignored unless `cast_mode = "multicast"` with an IPv4 address. |
| `reconnect_delay_ms` | integer | `2000` | Milliseconds to wait before reconnecting after a disconnect or connection failure. Only used in `mode = "client"`. |

---

### `[rate_limit]`

A token-bucket rate limit that destinations acquire from before writing each
packet. Destinations without their own `rate_limit` share this bucket as their
default; destinations with their own override use that instead (see
[Rate limiting](#rate-limiting) for the precedence rules and a note on what
changed in 0.4.0). Omit the section entirely for unlimited throughput by
default.

```toml
[rate_limit]
bytes_per_second = 10485760   # required: 10 MB/s
burst_size       = 131072     # optional: default 131072 (128 KB)
```

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `bytes_per_second` | integer | *(required)* | Sustained throughput cap in bytes per second. Must be > 0. |
| `burst_size` | integer | `131072` | Maximum burst the bucket allows above the sustained rate (bytes). Traffic in excess waits until tokens refill. Must be at least as large as the largest payload; see the warning below. |

> **Keep `burst_size` at or above the largest payload.** The bucket never holds more
> than `burst_size` bytes, so a payload larger than that waits forever, and everything
> behind it in that destination's queue with it. The largest payload is at most
> `general.max_payload_size`, plus 8 bytes with the `prepend_timestamp` transform. The
> default burst is large enough for the default payload size. This applies to every
> rate limit, not only the global one.

The rate limiter uses an atomic compare-and-swap token bucket. It is updated live when
the config is hot-reloaded without restarting the process.

---

### `[[routes.destinations]]`

One entry per outbound endpoint. Repeat the `[[routes.destinations]]` header for each one.
Destinations take the same fields as sources, plus `overflow_policy`, `rate_limit` and
`transforms`.

```toml
[[routes.destinations]]
name                      = "tcp-backend"
protocol                  = "tcp"
mode                      = "client"
address                   = "127.0.0.1:20000"
reconnect_delay_ms        = 3000
overflow_policy           = "drop_newest"
rate_limit                = { bytes_per_second = 1048576, burst_size = 65536 }
```

```toml
[[routes.destinations]]
name      = "udp-mirror"
protocol  = "udp"
mode      = "server"
address   = "0.0.0.0:20001"
```

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `name` | string | *(address string)* | Label used in logs and stats. |
| `protocol` | string | *(required)* | `"tcp"` or `"udp"`. |
| `mode` | string | *(required)* | `"client"` — relay connects outward to `address` and reconnects on failure. `"server"` — relay binds and fans out to every connected peer; peers connect inward. |
| `address` | string | *(required)* | `IP:port` to connect to (client) or bind (server). Host names are not accepted. |
| `cast_mode` | string | `"unicast"` | `"unicast"`, `"broadcast"`, or `"multicast"`. Broadcast and multicast require `protocol = "udp"`. |
| `multicast_interface` | string | `"0.0.0.0"` | IPv4 NIC address for multicast. Must be an IP address, not an interface name. |
| `multicast_interface_index` | integer | `0` | Interface index for IPv6 multicast. |
| `multicast_ttl` | integer | `16` | TTL for IPv4 multicast datagrams. |
| `reconnect_delay_ms` | integer | `2000` | Reconnect pause in milliseconds. Only used in `mode = "client"`. |
| `overflow_policy` | string | `"drop_newest"` | What to do when this destination's internal queue is full. `"drop_newest"` discards the incoming packet and keeps the source running. `"block"` applies back-pressure all the way to the source until the queue drains. Each destination has an independent policy and queue. |
| `rate_limit` | inline table | *(inherit)* | Per-destination token-bucket cap on this destination's egress (`bytes_per_second` + `burst_size`, same shape as the top-level `[rate_limit]`). When omitted, the destination shares its input's `[routes.rate_limit]` bucket, or else the global `[rate_limit]` one (if any). See [Rate limiting](#rate-limiting). |
| `transforms` | array of tables | *(none)* | Ordered list of per-destination payload transforms. Each entry is a `[[routes.destinations.transforms]]` table with a `type` discriminator and transform-specific fields. See [Transforms](#transforms). |

#### Protocol / mode combinations

| Protocol | Mode | Behavior |
|----------|------|----------|
| `tcp` | `client` | Relay connects to `address`; reconnects on error or disconnect. |
| `tcp` | `server` | Relay listens on `address`; fans out every packet to all connected peers. A reconnecting peer evicts its stale entry automatically. |
| `udp` | `client` | Relay sends datagrams to `address` (unicast, broadcast, or multicast). |
| `udp` | `server` | Relay binds `address`; any peer that sends a datagram to the port is registered. The relay then forwards to all registered peers. |

---

## Transforms

Each destination can carry an ordered pipeline of payload **transforms**
that run between the source fan-out and the destination's socket write.
Transforms either pass a payload through (possibly modified) or drop it;
the pipeline short-circuits on the first drop and increments the
destination's `dropped_validation` counter.

The pipeline is per-destination — two destinations forwarding the same
source can each carry different transforms. The pipeline runs **after**
the source fan-out and **before** the destination's rate-limit
acquisition, so a payload dropped by a transform never consumes tokens.

The design and the rationale for shipping only the transforms listed
below are recorded in
[ADR 0002](https://github.com/SupremeCommanderHedgehog/nexthop/blob/master/docs/adr/0002-transform-pipeline.md).

```toml
[[routes.destinations]]
protocol = "udp"
mode     = "client"
address  = "127.0.0.1:5001"

[[routes.destinations.transforms]]
type    = "drop_smaller_than"
n_bytes = 16
```

Order in the TOML is order in the pipeline. The list is rebuilt
whenever this destination's transform list changes across a hot-reload —
see the row for `[[routes.destinations.transforms]]` in the
[Hot reload](#hot-reload) matrix.

### `drop_smaller_than`

Drops payloads strictly smaller than `n_bytes`. Payloads of exactly
`n_bytes` pass.

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `n_bytes` | integer ≥ 0 | yes | Minimum payload size in bytes. |

```toml
[[routes.destinations.transforms]]
type    = "drop_smaller_than"
n_bytes = 16
```

Each drop counts against the destination's `dropped_validation`
sub-counter (visible at `/stats` and as
`nexthop_dropped_validation_total` at `/metrics`).

### `drop_larger_than`

Drops payloads strictly larger than `n_bytes`. Payloads of exactly
`n_bytes` pass. Useful for guarding consumers that cannot handle
PCAP-style oversized frames.

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `n_bytes` | integer ≥ 0 | yes | Maximum payload size in bytes. |

```toml
[[routes.destinations.transforms]]
type    = "drop_larger_than"
n_bytes = 1500
```

Drops count against `dropped_validation`, same as
`drop_smaller_than`.

Combining `drop_smaller_than` and `drop_larger_than` on one
destination implements an inclusive size range. The order does not
matter — both check independently.

### `byte_swap_16` and `byte_swap_32`

Reverse byte order within each 16-bit (resp. 32-bit) word. Useful
for bridging endian-incompatible producers and consumers.

Neither transform takes any parameters:

```toml
[[routes.destinations.transforms]]
type = "byte_swap_16"

[[routes.destinations.transforms]]
type = "byte_swap_32"
```

A payload whose length is not a multiple of the word size (2 for
`byte_swap_16`, 4 for `byte_swap_32`) is **dropped** and counted
against `dropped_validation`. A partial trailing word would corrupt
the framing for any endian-sensitive consumer, so passing it through
would defeat the point of the transform.

Both transforms allocate a fresh `Bytes` for the swapped payload.

### `prepend_timestamp`

Prepend an 8-byte **big-endian u64** timestamp to the payload. The
result is `[timestamp][original payload]`.

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `clock` | string | yes | `"epoch_ns"` or `"monotonic_ns"`. |

```toml
[[routes.destinations.transforms]]
type  = "prepend_timestamp"
clock = "epoch_ns"
```

- `epoch_ns` — nanoseconds since the Unix epoch
  (`SystemTime::now()`). Subject to NTP slews and manual clock
  changes. A payload is dropped (and counted as
  `dropped_validation`) if the system clock is before the Unix
  epoch.
- `monotonic_ns` — nanoseconds since the transform's first packet.
  Anchored on the first call to that transform and stable across
  wall-clock adjustments. Two destinations both using
  `monotonic_ns` will not produce comparable timestamps because each
  anchors independently; use `epoch_ns` for cross-destination
  correlation.

The byte order is **big-endian (network byte order)** so the prefix
is portable across architectures without extra annotation.

The transform always allocates a new `Bytes` of length
`8 + payload.len()` — it cannot avoid the allocation since the
payload is growing.

### `regex_filter`

Match the payload bytes against a regex; drop based on `action`. The
matching itself is allocation-free.

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `pattern` | string | yes | A `regex` crate **bytes** pattern (not PCRE). See the [`regex` syntax reference](https://docs.rs/regex/latest/regex/#syntax). |
| `action` | string | yes | `"drop_match"` to drop matching payloads, or `"drop_non_match"` to drop everything else. |

```toml
[[routes.destinations.transforms]]
type    = "regex_filter"
pattern = "^heartbeat:"
action  = "drop_match"
```

The pattern is compiled once at **config-load time**: a malformed
pattern is rejected by config validation before any runtime tasks
spawn (the error names the destination, the transform index, and the
offending pattern). It can never panic at runtime.

By default the pattern matches as Unicode. Use the `(?-u)` mode flag
to match raw bytes instead — e.g. `(?-u)\xff\xfe` matches the
literal byte sequence `[0xff, 0xfe]` rather than the Unicode code
points `U+00FF U+00FE`.

Drops count against `dropped_validation`.

---

## Rate limiting

Each destination resolves its effective limiter on every write:

1. If the destination has its own `rate_limit` (per-`[[routes.destinations]]` inline
   table), it acquires tokens from that **private** bucket. Nothing else
   shares it.
2. Otherwise, if its input has a `[routes.rate_limit]`, it acquires from
   that bucket, shared with the input's other destinations without a limit.
3. Otherwise, if the top-level `[rate_limit]` section is set, the
   destination acquires from that **shared global** bucket. All destinations
   that fall back to global share the same token budget, across inputs.
4. Otherwise, writes are unlimited.

**Precedence is destination > input > global.** Only the first one that is
set applies; a destination with its own `rate_limit` ignores the others.

All of them live in the destination's write path, not the source:
acquiring tokens gates the *outgoing* write to that destination only, so a
slow consumer is throttled in isolation without back-pressuring the source
or the other destinations. When a destination's bucket is drained, packets
queue in its internal channel; when that channel fills, the destination's
`overflow_policy` takes over (drop or block).

> **Semantics change from 0.3.x:** prior to 0.4.0 the global `[rate_limit]`
> gated bytes read from the source, capping total ingress. As of 0.4.0 it
> applies on the destination side as a shared fallback. The total egress
> cap for a global-only config is unchanged (one bucket, same rate), but
> the failure mode shifts: a bursty source no longer self-throttles, so
> destinations with `overflow_policy = "drop_newest"` may see more drops
> than before under the same load. Add per-destination `rate_limit`
> entries or switch overloaded destinations to `overflow_policy = "block"`
> if that matters for your deployment.

---

## Hot reload

The relay checks the config file for changes twice a second, so a save takes effect within
about a second, whether the file is edited in place or replaced. When a modification is detected the
fields under [Live](#live-no-restart-required) take effect without restarting the
process. Changes to `channel_capacity`, `max_payload_size` and `health_port` log a
warning that a restart is needed. A file that is not valid is reported in the log, and
the relay keeps its current settings.

### Live (no restart required)

| Field | Effect timing |
|-------|----------------|
| `[rate_limit]` (whole section, including removal) | Applied on the next packet at every destination that falls back to the global bucket. |
| Adding, removing or switching `[[routes]]` | Only that input starts or stops. The others keep their connections. |
| `[routes.source]` (any field, including `name`) | That input is stopped and started again with the new settings, which closes its connections and resets its statistics. The others are unaffected. |
| `[routes.rate_limit]` (whole section, including removal) | Applied on the next packet at every destination of this input without a limit of its own. |
| `[[routes.destinations]]` `rate_limit` | New private bucket installed; takes effect on the destination's next write. Removing the per-dest entry reverts that destination to its input's bucket, or the global one. |
| `general.log_level` | Filter is swapped on the underlying `tracing` subscriber; new lines respect the new level immediately. |
| `general.stats_interval_secs` | Each reporter re-reads the value on its next tick. A change applied mid-tick takes effect on the following cycle. |
| `[[routes.destinations]]` `overflow_policy` | Read by the source fan-out per packet, so the next packet observes the new policy. |
| `[[routes.destinations]]` `reconnect_delay_ms` | Read by the destination task on each reconnect attempt; takes effect on the next reconnect, not mid-sleep. |
| Adding a `[[routes.destinations]]` entry | New destination task spawns and joins the fan-out atomically; existing destinations keep running. |
| Removing a `[[routes.destinations]]` entry | Source stops fanning out to it immediately; its task is told to stop and gets up to 5 s to finish the write in progress. Packets still in its queue may be lost. Other destinations are unaffected. |
| Changing a `[[routes.destinations]]` identity field (`protocol`, `mode`, `address`, `cast_mode`, `multicast_interface`, `multicast_interface_index`) | Treated as a remove of the old destination plus an add of the new one. |
| `[[routes.destinations.transforms]]` (whole list, in any order) | Pipelines are built once at spawn and cannot be mutated in place. A transform-list change is treated as an identity change: the destination is removed and respawned with the new pipeline. In-flight payloads queued at the destination are dropped during the swap. |
| `[[routes.destinations]]` `name` | Does not disturb the connection. Queue-overflow and reload messages use the new name at once. `/stats`, `/metrics`, the Monitoring tab and the destination's other log lines keep the old name until it is started again. |

Identity for matching across reloads is `(protocol, mode, address, cast_mode, multicast_interface, multicast_interface_index, transforms)`. Two entries with the same identity are matched and updated in place; otherwise the old is removed and the new is added.

Everything that is removed gives up its ports before anything new opens one, so
inputs and destinations can trade ports in one save. If the change leaves no
input running, for example because the only one now uses a taken port, the
process exits with code 1 as it would at startup.

### Restart required

| Field | Why |
|-------|-----|
| `general.channel_capacity` | Baked into the bounded `mpsc::channel` at construction; would need to recreate every per-destination queue and drain in-flight messages. |
| `general.max_payload_size` | Used by source read loops to size buffers and validate payloads — a mid-flight change would skew accounting. |
| `[[routes.destinations]]` `multicast_ttl` | Set on the socket when the destination starts. Restart the relay, or switch the input off and on. |
| `general.health_port` and `general.health_bind_addr` | Bound once at startup; changing either means listening on a different address, which restart handles cleanly. |

---

## Health endpoint

When `general.health_port` is set, a minimal HTTP server starts on the configured port. By default it listens on **both** `0.0.0.0:<port>` (IPv4) and `[::]:<port>` (IPv6) so it is reachable on every interface; set `general.health_bind_addr` to restrict to a specific interface or address family.

| Path | Method | Response |
|------|--------|----------|
| `/health` | `GET` | `200 OK` — `{"status":"ok"}`, or `{"status":"degraded","failed":["ingest"]}` naming the inputs that failed. Always `200` while the process is alive, so that a container manager does not restart the inputs that still work. |
| `/stats` | `GET` | `200 OK` — JSON array of counter snapshots, one object per endpoint: for each enabled input in config order, its source and then its destinations. |
| `/metrics` | `GET` | `200 OK` — Prometheus text-exposition format (`text/plain; version=0.0.4`). Same counters as `/stats`, labeled by endpoint and route. |

### `/stats` response shape

```json
[
  {
    "label":               "source(ingest)",
    "route":               "ingest",
    "local_addr":          "0.0.0.0:10000",
    "peer_addr":           "(any)",
    "snapshot_at":         1798387200,
    "uptime_s":            120,
    "rx_bytes":            4096000,
    "tx_bytes":            0,
    "messages":            0,
    "active_connections":  1,
    "total_connections":   3,
    "errors":              0,
    "dropped":             0,
    "dropped_overflow":    0,
    "dropped_oversize":    0,
    "dropped_validation":  0,
    "dropped_write_error": 0
  },
  {
    "label":               "dest(tcp-backend)",
    "route":               "ingest",
    "local_addr":          "(auto)",
    "peer_addr":           "10.0.0.1:20000",
    "snapshot_at":         1798387200,
    "uptime_s":            120,
    "rx_bytes":            0,
    "tx_bytes":            4096000,
    "messages":            8000,
    "active_connections":  1,
    "total_connections":   1,
    "errors":              0,
    "dropped":             0,
    "dropped_overflow":    0,
    "dropped_oversize":    0,
    "dropped_validation":  0,
    "dropped_write_error": 0
  }
]
```

`label`, `route`, `local_addr` and `peer_addr` are strings; every other field is an
unsigned 64-bit integer.

- `route` is the input the endpoint belongs to.
- `local_addr` and `peer_addr` come from the config. In server mode `peer_addr` is
  `(any)`; in client mode `local_addr` is `(auto)`.
- `snapshot_at` is when the snapshot was taken, in seconds since the Unix epoch.
- `rx_bytes` on a source counts bytes read from the wire. `tx_bytes` on a destination
  counts bytes successfully written.
- `messages` is counted on destinations only, and is always 0 on a source.

The four `dropped_*` sub-counters partition `dropped` by cause and always sum to
`dropped`:

| Sub-counter | Increment when |
|-------------|----------------|
| `dropped_overflow` | A queue was full when a packet arrived: the destination's own, with `overflow_policy = "drop_newest"`; that of one slow peer of a TCP server destination; or, counted on the source, the receive queue of a UDP source that is waiting for its destinations. |
| `dropped_oversize` | A UDP datagram exceeded `general.max_payload_size`. |
| `dropped_validation` | A `[[routes.destinations.transforms]]` stage returned `Drop` (see [Transforms](#transforms)). |
| `dropped_write_error` | The destination's socket write failed (peer reset, etc.). |

### `/metrics` response shape

Standard Prometheus [text-exposition](https://github.com/prometheus/docs/blob/main/content/docs/instrumenting/exposition_formats.md)
format. Every metric carries two labels: `endpoint`, the display name used in the logs
(e.g. `source(ingest)`, `dest(tcp-backend)`), and `route`, the input it belongs
to.

| Metric | Type | Notes |
|--------|------|-------|
| `nexthop_rx_bytes_total` | counter | Bytes read from the wire by this endpoint. |
| `nexthop_tx_bytes_total` | counter | Bytes successfully written. |
| `nexthop_messages_total` | counter | Discrete messages relayed. Counted on destinations only. |
| `nexthop_errors_total` | counter | Total error events. |
| `nexthop_dropped_total` | counter | Packets dropped (any cause). |
| `nexthop_dropped_overflow_total` | counter | Subtotal: queue-overflow drops. |
| `nexthop_dropped_oversize_total` | counter | Subtotal: payloads exceeding `max_payload_size`. |
| `nexthop_dropped_validation_total` | counter | Subtotal: payloads rejected by a destination's transform pipeline (see [Transforms](#transforms)). |
| `nexthop_dropped_write_error_total` | counter | Subtotal: drops caused by socket-level write errors. |
| `nexthop_connections_opened_total` | counter | Cumulative connections opened. |
| `nexthop_active_connections` | gauge | Currently open connections. |
| `nexthop_uptime_seconds` | gauge | Seconds since the endpoint task started. |

The four `nexthop_dropped_*_total` sub-counters partition
`nexthop_dropped_total` by cause and always sum to it.

Example scrape config:

```yaml
scrape_configs:
  - job_name: nexthop
    static_configs:
      - targets: ['nexthop-host:9090']
```

---

## Full annotated example

```toml
[general]
log_level           = "info"
stats_interval_secs = 60
channel_capacity    = 2048
max_payload_size    = 65535
health_port         = 9090       # /health, /stats and /metrics on port 9090

[rate_limit]
bytes_per_second = 10485760      # 10 MB/s
burst_size       = 262144        # 256 KB burst

[[routes]]

[routes.source]
name     = "ingest"
protocol = "udp"
mode     = "server"
address  = "0.0.0.0:10000"

# Fan out to a persistent TCP backend (relay connects out, reconnects on drop).
[[routes.destinations]]
name               = "tcp-backend"
protocol           = "tcp"
mode               = "client"
address            = "10.0.0.1:20000"
reconnect_delay_ms = 3000
overflow_policy    = "block"     # back-pressure source rather than drop

# Also mirror to a local UDP port (any peer that sends a probe packet is registered).
[[routes.destinations]]
name             = "udp-mirror"
protocol         = "udp"
mode             = "server"
address          = "0.0.0.0:20001"
overflow_policy  = "drop_newest"

# Forward to a multicast group for LAN distribution.
[[routes.destinations]]
name                = "multicast-group"
protocol            = "udp"
mode                = "client"
address             = "239.1.1.1:30000"
cast_mode           = "multicast"
multicast_interface = "0.0.0.0"
multicast_ttl       = 4
overflow_policy     = "drop_newest"

# Forward to an IPv6 multicast group.
[[routes.destinations]]
name                      = "multicast-ipv6"
protocol                  = "udp"
mode                      = "client"
address                   = "[ff02::1]:30001"
cast_mode                 = "multicast"
multicast_interface_index = 2             # OS interface index (e.g. from `ip link`)
overflow_policy           = "drop_newest"

# A second input, with its own destination and limit.
[[routes]]

[routes.source]
name     = "telemetry"
protocol = "tcp"
mode     = "server"
address  = "0.0.0.0:10001"

[routes.rate_limit]
bytes_per_second = 1048576

[[routes.destinations]]
name     = "collector"
protocol = "udp"
mode     = "client"
address  = "10.0.0.2:20000"
```
