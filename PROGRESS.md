# Current status · 18 December 2026

## Shipped

[0.10.2](https://github.com/Kaan88/inbound/releases/tag/v0.10.2) shipped on Windows, Linux and both Mac architectures. The tag points to `88e17b03`: six pre-release jobs passed, 24 assets and four update signatures were checked, and upgrade and rollback passed. The Docker image and signed update metadata were published. The earlier 0.10.1 draft was held for an updater timeout; the [IPC fix](src/DownloadManager.Desktop.Rust/src/ipc.rs) shipped in 0.10.2.

Desktop artwork was rebuilt at `27f68aef` under the same version. Replacement hashes and signatures were checked without repeating the test suite. Reinstall to get the artwork on an existing 0.10.2 installation. Use binary hashes as well as the version for comparisons.

Firefox and Edge shipped 0.7.3. Chrome 0.7.3 was submitted; the public listing still showed 0.7.2 on 18 December.

## Repository cleanup

The active tree covers desktop, browser and server products. The [previous tree](https://github.com/Kaan88/inbound/tree/27f68aef) preserves the retired client and historical records. The [S3 conditional upload tests](tests/DownloadManager.Integration.Tests/SiteS3ConditionalUploadTests.cs) now use a [shared loopback fixture](tools/TestServer/s3-conditional-upload-fixture.py). The [lost-acknowledgement regression](tests/DownloadManager.Integration.Tests/HostCommandDispatcherCapturedAdmissionTests.cs) uses the shared IPC request directly.

The [December checks](https://github.com/Kaan88/inbound/blob/27f68aef/PROGRESS.md#desktop-0101-candidate) include 33 read-only TorBox checks and a packaged Windows swarm with four matching file hashes and zero bytes needed on offline recheck. Outstanding verification is grouped by milestone in the [roadmap](ROADMAP.md#deferred-work-and-verification).

## Next handoff

The Rust **window** is in production. The C# Host remains authoritative. The [migration](docs/plans/rust-migration.md) is planned; the [reference runner](docs/plans/rust-host-acceptance.md#first-comparison-to-implement-http-01) is first. The working scope is 38 C# projects and 937 C# files. No replacement Host or cross-resume results yet.

See [open work](ROADMAP.md), [desktop evidence](docs/plans/mdshared-port-antigravity/parity-gaps.md) and the [historical log through the artwork rebuild](https://github.com/Kaan88/inbound/blob/27f68aef/PROGRESS.md). Record new results here by milestone, with links to repeatable checks.
