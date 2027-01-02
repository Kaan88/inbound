# Downloads from Edge on the same phone

2027-01-02. Owner: make the Edge on Android handoff automatic. Test branch `edge-android-auto`, cut from 27f68aef; main no longer has the phone app. Not merged, not released.

## How it works

1. In the app, **Settings, Catching links, Downloads from Edge** turns on a listener on `127.0.0.1:47631`. It is off until then. A foreground service holds it, and its notification says what it is for and has **Turn off**.
2. **Pair Edge** shows a code (8 characters, 10 minutes, one use, 20 wrong tries). The [extension](../../extensions/edge-android/README.md) exchanges it for a token.
3. The extension pauses each caught download, checks that the paired app is the one answering, sends the link, and removes Edge's copy only after the Host stored the job. On a refusal or failure Edge carries on.
4. When nothing answers, a page offers `intent://open#Intent;scheme=inbound;end`. It carries no address. The download goes over once the app listens.

Code: [listener, pairing and mapping](../../src/DownloadManager.Mobile/BrowserLink), [service](../../src/DownloadManager.Android/Background/BrowserLink.cs), [tests](../../tests/DownloadManager.Mobile.Tests/BrowserLinkTests.cs), [whole path in an emulator](../../extensions/edge-android/tests/phone-e2e.mjs).

## Protocol

The paired server's, so far as it is needed: `POST /api/pair`, `POST /api/ipc` with `host.ping` and `handoff.request`, `DELETE /api/pair/self`. New: `POST /api/pair/hello {nonce}` answers an HMAC keyed with PBKDF2-SHA256(code, "inbound-pair", 100,000), checked before the code is sent. `POST /api/hello {nonce}` answers `HMAC-SHA256(SHA256(token), "inbound-phone\n" + origin + "\n" + nonce)`.

## Who can reach it

- Any app or page on the phone can reach a loopback port. A request must name `127.0.0.1` or `localhost` with the port as its Host (no DNS rebinding) and come from a `chrome-extension://` origin, which a web page can't claim. Commands also need the token, from the origin that paired.
- Another app could hold the port while Inbound is closed. The extension sends nothing but a nonce until the app proves that it shows the code (pairing) or knows the token (every download). The app shows a code only while it is the one listening.
- Only the token's SHA-256 is kept, sealed with the Keystore key. One browser at a time.
- Of what the browser sends, the Host gets the address, name, type, referrer, user agent and Cookie. Never a folder, queue or package.
- Cookies go only to this app, over loopback, when the extension's switch is on (shown when pairing). They are never in an intent, a share or a log. This differs from a remote host, where the app asks each time (see [link catching](android-links.md)).
- `inbound://open` opens the app and nothing else (any extras are dropped), so a page that uses it gains nothing.

## Limits

- After Android ends the service, or a force stop, the app has to be opened once. After a restart of the phone it starts by itself, unless the crash guard stopped downloads.
- The answer to a form (POST) and a file the page makes itself (`blob:`) stay in Edge. So does a small file that Edge finished before it could be paused.
- Another app on the phone can keep the listener busy or use up a code with wrong tries. Downloads then stay in Edge or wait; nothing is given away.
- The test app is a release build with package `app.inbound.android.edgetest`, debug-signed, its updater off. It installs beside Inbound and shares nothing with it but the Download folder.
