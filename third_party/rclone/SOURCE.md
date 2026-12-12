# rclone, for Sites

Sites (`docs/plans/remote-sites.md`) runs rclone as a child process. rclone is free software by Nick Craig-Wood and
contributors, under the MIT licence; `COPYING` here is its own licence text, from
`https://raw.githubusercontent.com/rclone/rclone/v1.76.0/COPYING`
(SHA-256 `8cd2e9e750b90a04b7d82dbbca3930c696ae0309d7c10464f90a44f45754cd04`). Source: https://github.com/rclone/rclone.

rclone is **not** shipped in Setup or the update zip (owner, 2026-11-15). The desktop apps download it from Options ›
Sites, and the Docker image includes it (`Dockerfile`, stage `rclone`). Either way the official release zip is used,
and only its `rclone` binary is kept.

## The tested version

rclone 1.76.0 is the version this Inbound was tested with: the first download, and the floor an update never goes
below (`RclonePinned` in `src/DownloadManager.Sites/RcloneUpdater.cs`). Its hashes are lines of rclone's
`https://downloads.rclone.org/v1.76.0/SHA256SUMS`, which was identical on GitHub's release and carried a good signature
from rclone's release key when checked with gpg on 2026-11-15:

| File | SHA-256 |
| --- | --- |
| rclone-v1.76.0-windows-amd64.zip | 8b4fd2737ade4e70c057ef4a49deb7cffe94b0fb9d7587c189d149823f21a1dc |
| rclone-v1.76.0-windows-arm64.zip | c406c8a69a5a408e50624aa990fbb0a6266b3a4e83782a94de3cb96f50f86f10 |
| rclone-v1.76.0-linux-amd64.zip | b00f00b3266c3764413afe599d3ec316f6f43b3e0ea8a0bc1d186d2133e46df7 |
| rclone-v1.76.0-linux-arm64.zip | ee169016675e23a69d77240565133ff7dbc9b33d16fa8f7053d4af39f1eaeb78 |

The rest (386, osx) are in `RclonePinned`. The linux-amd64 zip was also downloaded and its size (32,194,302 bytes) and
hash checked by hand.

## Newer versions

A newer rclone is installed only if its `SHA256SUMS` comes identical from `downloads.rclone.org` and from the GitHub
release, its signature is good with rclone's release key, and the zip matches its line
(`RcloneReleaseSignature`, `RcloneDownloads`). The key is built in:

- Fingerprint `FBF737ECE9F8AB18604BD2AC93935E02FF3B54FA`, Nick Craig-Wood, as listed on https://rclone.org/release_signing/
  and served by keys.openpgp.org.
- It is DSA-1024 and rclone signs the list with a SHA-1 digest (seen for 1.76.0). That is weak today, which is why
  the signature is one of three checks, not the only one.

If rclone ever changes its key, `RcloneReleaseSignature.KeyFingerprint` and `KeyPacket` change with an Inbound
release, after the new key is checked against rclone's own page.

## To change the tested version

1. Take the new `SHA256SUMS`, check its signature (`gpg --verify`) and that GitHub's copy is identical.
2. Update `RclonePinned` (version and hashes), the `Dockerfile` arguments, this file and `COPYING` if it changed.
3. Run the Sites tests with `INBOUND_RCLONE` (and `INBOUND_RCLONE_ZIP`) pointing at the new version.

## Android Remote Files

The Android arm64 build uses rclone `v1.76.0` at commit
`e982ff36668f5130d94b4f70409babb3d964df42`, Go 1.27.3 for Windows amd64
([archive](https://go.dev/dl/go1.27.3.windows-amd64.zip), SHA-256
`f26081f438319757f8a1b46d7d0b2c5ec7583d4038e485e0aa725cfde7885fff`), and
Android NDK `28.2.13676358`. No binary is checked in.

From this repository, with the pinned source checked out cleanly, run:

```powershell
./tools/AndroidApp/build-rclone-arm64.ps1 `
  -SourceDirectory <rclone-checkout> -Go <go.exe> `
   -NdkDirectory <android-ndk> -Output artifacts/android-app/rclone/arm64-v8a/librclone.so
```

The script builds an Android API 31 PIE with cgo, disables self-update,
and verifies the architecture, Android interpreter and each ELF LOAD
segment's 16 KiB alignment. Create the output's parent directory first.
The standard arm64 phone build requires this file and checks its pinned hash
before packaging. To use a verified copy elsewhere set `InboundRclonePath`
to its absolute path. The binary and `COPYING` are packaged together; rclone
updates ride Android app releases.

For an isolated runtime test instead use `InboundTestBuild=true`,
`RuntimeIdentifier=android-arm64` and `InboundRcloneProbePath` pointing at
the verified binary. ELF checks don't replace execution on a 16 KiB device.
When publishing the probe, pass a dedicated `IntermediateOutputPath`, such as
`obj/arm64-rclone-probe/`, and a fresh `PublishDir`. Do not share intermediates
with a no-rclone build of the same RID: an APK can contain the executable and
have the probe package ID without having compiled the probe hook.

The pinned file is GitHub's build (owner, 2026-12-13: "change to GitHub builds"): the Android workflow
(`.github/workflows/android.yml`) built it to SHA-256
`dad238d094741c2730a5ef05b108289e30084a335483fba79bcb34964e3f4a8f` on every run
from 2026-12-12, and the same file is attached to the `android-natives` pre-release. The earlier pin, built
twice on the owner's PC with separate Go build caches, was the same size (88,586,320 bytes) with SHA-256
`a68c72a4677e2ba27f1ed7c5b388eea24b1088ad2bc389e461cc7a47c6195191`; the difference is not explained.
All four ELF LOAD segments had `p_align=0x4000`.

### 16 KiB runtime check

Use an authorized arm64 ADB target, such as a device reserved from
[Samsung Remote Test Lab's 16 KiB pool](https://developer.samsung.com/remotetestlab/devices/129/16kb-page-size)
or the official `system-images;android-35;google_apis_ps16k;arm64-v8a`
image on an ARM host. Check both `adb shell getconf PAGE_SIZE` (`16384`)
and `adb shell getprop ro.product.cpu.abi` (`arm64-v8a`) before installing.
The S24 FE tested so far reports `4096`; the local emulator is x86-64.

With every ADB command pinned to the authorized serial, install only
`app.inbound.android.rcloneprobe-Signed.apk` and run:

```text
adb -s SERIAL shell am start -W -n app.inbound.android.rcloneprobe/app.inbound.android.MainActivity --ez rclone_probe true
```

Capture the `InboundRcloneProbe` log scoped to the current app PID.
Require Android/arm64, `HTTPS listing succeeded`, and
`PASS: authenticated rc/noop and child … exited`; check that the logged
child PID is gone before uninstalling only `app.inbound.android.rcloneprobe`.
On a rented lab device, use only the isolated probe: no release APK keys,
account credentials, or user data.
