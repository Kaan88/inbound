# Torrent worker for Android (ANDROID.9)

`lib/arm64-v8a/libinbound-torrent.so` in the arm64 APK is `inbound-torrent` from `native/torrent-worker`, built for
Android with the NDK. Android runs a program from an app only out of its native library folder and under a `lib*.so`
name, and its app sandbox needs a bionic build, so the Linux worker cannot be reused.

- Build: `bash native/torrent-worker/build-android.sh` (Git Bash on Windows; NDK 28.2.13676358, API 29, arm64-v8a,
  triplet `native/torrent-worker/triplets/arm64-android-static-rel.cmake`, the vcpkg baseline in
  `native/torrent-worker/vcpkg.json`).
- Statically linked: libtorrent 2.1.3, OpenSSL 3.6.5, Boost 1.92.0, the NDK's libc++. Dynamic: only Android's libc,
  libm and libdl.
- Worker 0.4.1-t3. The pinned file is GitHub's build (owner, 2026-12-13: "change to GitHub builds"): the Android
  workflow (`.github/workflows/android.yml`) built it on 2026-12-12 and 2026-12-13 (runs 49021945438, 49028641032; an
  earlier branch run gave another hash), 11,114,440 bytes, attached to the `android-natives` pre-release.
- SHA-256 `624e36de43f665d01ccc6941a1f4e0da6a9443b4a9932cfbf9e640b3a1d46b46`, pinned in
  `src/DownloadManager.Android/DownloadManager.Android.csproj` and `tools/AndroidApp/check-apk.py`.
- Licenses shipped as APK assets from `android/` (copied from the vcpkg ports' copyright files): `licenses/libtorrent.txt`,
  `licenses/openssl.txt`, `licenses/boost.txt`. `THIRD-PARTY-NOTICES.md` lists all three.
