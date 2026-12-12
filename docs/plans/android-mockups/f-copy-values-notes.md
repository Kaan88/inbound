# F07: copy exact values on Android Details (mockup notes)

Approved by the owner, 2026-12-12 ("yep"); drawn the same day. Mockup: `f-copy-values.html` (#f1 to #f5, add `-light` for the light theme, 412x892 at device scale 3). Same tokens as `y-sftp-key.html`; the Details layout is `a6-details.png`. PNGs are not rendered yet: the browser download was not available in the session that drew this. Render them before or with the build.

## What the owner sees

- f1: long-press a line of Details. The line is held in the selection colour while the finger is down. The value on screen stays short.
- f2: Android 13 and newer. On release the exact value goes to the clipboard and the system shows its own preview, so the app adds no message.
- f3: Android 12 and older (the API 30 test phone). A snackbar names what was copied ("Full path copied") for 2 s, with no action.
- f4: long-press the title copies the whole file name ("File name copied" on 12 and older).
- f5: on a paired PC, "Saved to" copies the PC's own path as Windows writes it.

## What each line copies

| Line | Copies | Snackbar (12 and older) |
|---|---|---|
| Title | the full file name | File name copied |
| From | the full address; when the address is hidden, the site as shown | Address copied / Site copied |
| Saved to | the full folder path on the host that holds the file (phone or paired PC) | Full path copied |
| Queue | the queue name | Queue name copied |
| Added | the exact local time with seconds, then the source ("2026-12-12 14:01:37, from Chrome") | Time added copied |
| Network | the text as shown | Network copied |

A line with nothing behind it (a Host that sent no folder) copies nothing and says nothing. The whole address is marked sensitive, so Android 13+ masks it in its preview (the "Copy address" and "Copy magnet link" menus do the same). A paired PC's Saved to line shows its whole folder part by part, keeping its root ("D: / Downloads / Disc images", "/ srv / media").

Torrent details: the Overview lines (Seeds, Peers, Ratio, Pieces, Saved to, Network, Added) work the same way, each copying its exact value.

## Accessibility

Each line and the title get a TalkBack custom action "Copy", which does the same as a long-press. A long-press gives the usual haptic tick.

## Not in this change

No new menu item; the existing "Copy address" and "Copy magnet link" stay. Nothing is copied on a plain tap.
