# ADR 0004 — Several inputs, each with its own destinations

- **Status:** accepted
- **Date:** 2026-12-27
- **Tracking issue:** [#256](https://github.com/SupremeCommanderHedgehog/nexthop/issues/256)

## Context

A config had one `[source]` and a list of `[[destinations]]`. Relaying
two unrelated streams took two processes and two files.

## Decision

A config is a list of `[[routes]]`, each with one source and its own
destinations. The single-source form is no longer accepted, rather than
supporting two forms forever. The terminal interface converts old files
and keeps a backup; `--no-gui` refuses them with a message, because a
service should not rewrite its own config.

- Inputs run independently. The process exits with code 1 only when none
  is left running.
- `/health` stays 200 when an input has failed and reports `degraded`.
  Anything else would make a container manager restart the inputs that
  work.
- The rate limit that applies is the destination's, else the input's,
  else the global one.
- An input is identified by its source's `name`, or by protocol and
  address. There is no second name to fill in.
- `/stats` stays a flat array and gains a `route` field. `/metrics` gains
  a `route` label, since two inputs may send to the same address.

## Consequences

- Breaking for every existing config file.
- A failed input does not end the process, so supervisors have to look
  at `/health` or the log to notice it.
