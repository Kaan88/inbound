# Inbound for Edge on Android (test)

A separate test extension. It pauses a download in Edge on Android and opens a page that hands the link to the Inbound Android app (0.1.5, source in the tree at `27f68aef`) through Android's share list. The desktop extension in `../chrome` is unchanged; only its capture rules are reused.

Edge's copy is removed only after the user says Inbound has the link. Closing the page unused, or a page that can't open, lets Edge finish the download. No cookie is read or sent.

```
node scripts/build.mjs                       # Node 22.13+, no packages
node --test tests/*.test.mjs
node scripts/pack-crx.mjs <key.pem> <out.crx>  # makes the key if missing; keep it outside the repository
```

Load it in Edge Canary: Settings, About, tap the version number until Developer options appear, then **Extension install by crx**.

## Why a share and not a direct open

Chromium opens another app from a page only when the app's filter has `android.intent.category.BROWSABLE`. The app's `ACTION_SEND` filter in `MainActivity` has only `DEFAULT`, so an `intent:` link can't reach it. Adding `Intent.CategoryBrowsable` to that filter would allow a one-tap open without the share list. That is an app change and is not made here.

## Not shown by the checks

Only Edge on a phone can show that its download events and pause work, and how its share list answers. The popup's **Copy test report** lists what the browser answered, with no address, site or file name.
