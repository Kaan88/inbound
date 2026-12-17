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

## Deferred work and verification

Use the [desktop checklist](docs/plans/mdshared-port-antigravity/parity-gaps.md) for the 36 flow groups and nine audit overrides. Its evidence is dated to 0.10.0. Compare changed screens with the [approved redesign](docs/plans/mdshared-port-antigravity/usability-preview.html).

| Area | Follow-up |
| --- | --- |
| Test coverage (M0, M8) | Distinguish model tests from installed workflows. Expand Unix coverage and fail empty test selections. |
| Data safety (M4, M5) | Show non-default destinations before list import. Review leftover torrent `.parts` after list removal: preserve user files and the shared pieces needed for offline recheck. Keep Unix Trash disabled until interruption recovery and native restore pass. |
| Remote files (M4, M6) | Verify managed transfers, cancellation and server changes. The Rust client's protected upload to a managed Host currently supports one file up to 1 MiB on the default AWS S3 endpoint, with no overwrite. Give actionable connection errors without disclosing credentials. |
| Providers and integrations (M4) | Exercise expired TorBox items and HTML range responses when fixtures are available. Check tracker activity and external JDownloader handoff. Additional providers and generic account browsing remain deferred. The [CLI cuts](docs/plans/feature-cuts.md) still apply. |
| Desktop (M5, M7) | Walk installed Options, Scheduler and Remote files, keyboard focus, Narrator, announcements and high contrast. Check Wayland drag and Finder drops. The owner will check the macOS title bar and long-idle reconnect on the affected machine. |
| Intake (M5, M7) | Explain unsupported Linux filesystems and check names containing literal backslashes. Document limits on symlinked paths, Windows UNC paths for torrent and container intake, and opening downloaded `.torrent` files on Unix. |
| Compatibility (M5, M7) | Preserve older Host safeguards for removal and moves. Verify manual recovery from older updaters. Track extension approvals separately. |

Reproduce before treating these review concerns as defects: Windows pipe identity differences, interference with the local removal reservation, Linux startup failure reporting and rejected Unix destination aliases.
