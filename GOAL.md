# Inbound: complete the Rust migration

Replace the remaining C# implementation and required .NET tooling while matching or improving every supported function. The Rust desktop stays a client of a separate Host so downloads survive closing or restarting the window. The standalone server embeds the same runtime.

Scope: Windows, Linux and macOS desktop, CLI, browser bridge and extensions, standalone server, Docker, web UI, tests, benchmarks and release tooling. Keep working native helpers and the web and extension frontends. Preserve data, credentials, permissions, update trust and rollback.

[Roadmap](ROADMAP.md) · [Current evidence](PROGRESS.md) · [Acceptance protocol](docs/plans/rust-host-acceptance.md)
