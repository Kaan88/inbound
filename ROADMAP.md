# Roadmap

The [migration plan](docs/plans/rust-migration.md) defines dependencies, stop conditions and the first five pull requests. The [inventory](docs/plans/rust-migration-inventory.md) tracks replacement scope. A release is not proof of feature parity.

| Stage | Required evidence before advancing |
| --- | --- |
| **M0 — next** | Pin the released C# binaries and source. Run HTTP-01 twice on independent roots with one and eight connections. Prove the runner detects bad bytes, missing events and checkpoints, extra requests, repeated effects and forbidden writes. Then verify transport and read-only state access. |
| M1 | Isolated Rust writer, real HTTP transfers, interruption and bidirectional resume. Never run two writers on the same profile. |
| M2–M4 | Durable transfers, scheduling, providers, archives, Remote files and torrents against the reference Host. |
| M5–M7 | Client, server and desktop integration, browser handoff, native lifecycle, maintenance and packages. |
| M8 | Replace the build, test, benchmark and release dependencies on .NET. |
| M9 | Prove reverse handoff, rollback, endurance and clean builds before removing the C# reference. |

## Existing product follow-up

- Carry the [desktop parity checklist](docs/plans/mdshared-port-antigravity/parity-gaps.md) and its nine audit overrides into the comparison cases. Use the [approved redesign](docs/plans/mdshared-port-antigravity/usability-preview.html) for changed flows.
- Confirm the macOS title bar and long-idle reconnect on the affected machine. Keep Unix Trash unavailable until recovery and native restore are verified. Check Wayland drag, live tracker and accessibility behavior on their actual targets.
- Track store approval separately from desktop releases. Preserve old-client update and manual recovery paths.
