# Inbound for Edge on Android (test)

A separate test extension. It sends downloads in Edge on Android to the Inbound app on the same phone, without a tap. It needs an app with [Downloads from Edge](../../docs/plans/android-edge-link.md). The desktop extension in `../chrome` is unchanged; its capture rules, cookie and cleanup code are reused as they are.

Edge's copy is removed only after the app stored the download. Otherwise Edge carries on with it. If the app isn't running, a page opens it and the download follows.

```
node scripts/build.mjs                         # Node 22.13+, no packages
node --test tests/*.test.mjs
node scripts/pack-crx.mjs <key.pem> <out.crx>  # makes the key if missing; keep it outside the repository
node tests/phone-e2e.mjs <app.apk>             # one running emulator, and ../chrome's packages
```

Load it in Edge Canary: Settings, About, tap the version number until Developer options appear, then **Extension install by crx**.

Only Edge on a phone can show that its download events and pause work, and that its link opens the app. The popup's **Copy test report** lists what the browser answered, with no address, site, file name or token.
