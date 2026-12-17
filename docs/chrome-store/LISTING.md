# Chrome Web Store listing kit

Everything to paste into the Developer Dashboard, for `artifacts\chrome-store\inbound-bridge-<version>-chrome.zip`.
Build the zip with `scripts\package-extension-store.ps1`. Images are in `images\`.

## Do these in this order

The store gives the extension a new ID, and the desktop app refuses any extension whose ID it does not
know. So the app has to learn the ID before anyone can test the listing. The Item ID is
`olhbcdbjdnfoiinllnlpandggadfabfm`, and the app accepts it from 0.4.0.

1. Upload the zip as a new item. **Do not submit it yet.** The Item ID appears at the top of the item.
2. Tell the app about that ID, and publish a desktop release that accepts it. Done in 0.4.0: the IDs
   are in `BrowserBridge.cs` (used by `NativeHost\Program.cs` and `Runtime\Ipc\HostCommandDispatcher.cs`),
   `installer\DownloadManager.iss` and `scripts\register-native-host.ps1`. The old ID stays, because
   the unpacked build still uses it.
3. Install that release and the extension together, and check they connect.
4. Put the privacy policy online, and fill in the tabs below.
5. Submit.

The ID stays the same when you upload new versions of this item. Deleting the item and adding it again
gives a new one.

## Testing before the listing is public

Do not unpack the zip or the CRX and load that folder. The store package has no `key`, so Chrome gives
it an ID from its folder, and the app refuses it. Chrome reports `Access to the specified native
messaging host is forbidden`, and this is not a fault in the package or in Setup. The store's own
install does not have this problem, because the store signs the package with the store's key.

- To test the package you uploaded: run `scripts\make-store-id-test.ps1`, remove any other copy in
  `chrome://extensions`, and use Load unpacked on `artifacts\chrome-store\store-id-test`. It has the
  same files plus the store's public key, so it runs under the store ID. Never upload that folder.
- To use the extension day to day: Load unpacked on the `extension` folder in the app's install folder.

## Account

- One-time registration fee; the payment screen shows the amount. 2-Step Verification is required.
- The developer email cannot be changed later.
- **Trader or non-trader:** an EU legal declaration only you can make. A free project unrelated to any
  business points to non-trader, but the decision is yours.

## Store listing tab

**Name** (comes from the zip): Inbound Download Manager Bridge

**Summary** (comes from the zip):
Sends downloads to Inbound Download Manager on Windows, macOS and Linux. Install the desktop app separately.

**Category:** Productivity, Tools

**Language:** English

**Icon:** comes from the zip.

**Screenshots:** all 1280 x 800, 24-bit RGB PNG without alpha, in this order:

1. `images\screenshot-1-popup.png`: "Your downloads, one click away" (the popup with This PC and a server, dark)
2. `images\screenshot-2-ask.png`: "Choose where each download goes" (Ask where to save in the popup, light)
3. `images\screenshot-3-batch.png`: "Download all links on a page" (Add links, dark)
4. `images\screenshot-4-options.png`: "Your rules, your folders" (Options > General, light)
5. `images\screenshot-5-app.png`: "Everything in the desktop app" (the desktop window with the same four downloads, dark)

Before submitting extension 0.7.0, retake images 1 (the popup now has the finished rows and the Clear finished button) and
4 (Options now has the "When a download finishes" choice with "Show a notification"): update
`extensions\chrome\tests\fixtures\screens-data.json` if the data should show them, then `npm run screens`.

Images 1 to 4 and the promo tile are made by `extensions\chrome\scripts\store-screens.mjs` (`npm run screens` in
`extensions\chrome`, from Bash or a normal terminal) from the real extension pages and invented data
(`extensions\chrome\tests\fixtures\screens-data.json`); two runs give byte-identical files. Image 5 frames, in the same
style, a capture of the desktop window: a test instance in dark mode with the fixtures' four downloads from a local file
server (invented names and sizes; the file types are .iso, .bin and .exe, which show only Windows' own icons, never a
third-party app's), taken with `scripts\ui-capture.ps1` with the window's status bar and its 8 px invisible side
borders cropped off, then `SCREENS_APP_CAPTURE=<that PNG> SCREENS_ONLY=screenshot-5 npm run screens`.

**Small promo tile:** `images\promo-small-440x280.png`. The marquee image is optional and not included.

**Homepage URL:** `https://github.com/Kaan88/inbound`

**Support URL:** `https://github.com/Kaan88/inbound/issues`

**Description:**

```text
Sends your Chrome downloads to the Inbound Download Manager desktop app, which keeps the download list and, on sites that allow it, can resume interrupted transfers and speed up large files.

THE DESKTOP APP IS REQUIRED
This extension works with the Inbound Download Manager app for Windows, macOS and Linux, which you install separately. Without the app it cannot send anything: your downloads stay in Chrome and the extension tells you what is missing.

WHAT IT DOES
- Right-click a link, image, video or audio file and choose "Download with Inbound Download Manager". You can name the file and choose a folder first.
- "Download all links" lists the links on the current page, so you can filter them and send the ones you pick.
- Automatic sending, on from install. You can turn it off in Options. Downloads that match your rules stop in Chrome and start again in the app, and they leave Chrome's download list. If the app is not installed or cannot be reached, or it refuses a download, the download stays in Chrome. It also stays in Chrome if the extension has no access to the site, because then it cannot read the site's cookies; the popup says so. Once the app has accepted one, Chrome's copy is gone, so a file from a submitted form or a link that works only once can fail in the app. Pause sending from the toolbar popup before downloading those.
- The toolbar popup lists the app's newest 20 downloads (and your server's newest 20, if you paired one). You can pause, resume, retry or delete them there, and delete the file too if you tick that.
- When a download you sent from the browser finishes, the toolbar icon shows a finished mark until you open the popup, which lists it on top. In Options you can instead have the popup open, or a notification with Open and Show in folder buttons, or nothing.
- Optional: pair the extension with an Inbound server you run yourself (the Docker or Linux version), and send downloads there instead.
- Rules for which file types and sites to send. Hold Delete while clicking an ordinary link to keep that one download in Chrome, or pause sending for five minutes from the toolbar popup. Use the pause for buttons and for links inside embedded frames, where holding Delete does not work.

YouTube is not supported.

WHAT IT SHARES WITH THE APP
For each download you send, the extension gives the desktop app, on the same computer:
- the file's address and the address of the page it came from
- your browser's user agent
- your cookies for that site, which can include the ones that keep you signed in, so the app can download files that need your own login

The app keeps these on your computer with the download, the cookies encrypted, until you remove it, and it sends the cookies only to that site. The address can also stay in the app's list of recent addresses. If you paired your own Inbound server and send a download there, the same details go to that server instead. Nothing is sent to the developer: there is no analytics, advertising or tracking. See the privacy policy for the full details.

The first time you install it, Options opens and explains automatic sending. It is on from install, so you can turn it off there before your first download.
```

## Release notes — 0.7.3

For Chrome, Edge and Firefox:

```text
- Drag completed local files from the toolbar popup on Linux and macOS when the installed Inbound app supports it. On older versions of the app on Linux and macOS, use Open containing folder.
- Automatic and right-click downloads can use category folders on supported versions of Inbound. An explicitly chosen folder still takes precedence.
- When a download stays in the browser because the extension lacks site access, the popup links directly to Site access in Options.
- The popup gives a clearer next step when the app refuses the extension. Options now explains that settings may have been saved even if the reply timed out.
```

## Privacy tab

**Single purpose:**

```text
Sends downloads from Chrome to the Inbound Download Manager desktop app installed on the same computer, or to an Inbound server the user runs and paired. It sends matching downloads automatically (on from install, and the user can turn it off), lets the user send an item from the right-click menu or links chosen from the current page, and shows and controls the app's newest downloads in the toolbar popup. Without the desktop app or a paired server, downloads stay in Chrome.
```

**Permission justifications:**

| Permission | Justification |
|---|---|
| `downloads` | Detects when Chrome starts a download and reads its address, file name, type and size to apply the user's rules. While automatic sending is on (the default; the user can turn it off), a matching download is paused while the desktop app is asked to take it. Chrome's copy is cancelled and removed from Chrome's list only after the app accepts; otherwise the download resumes in Chrome. |
| `contextMenus` | Adds one command, "Download with Inbound Download Manager", to the right-click menu on links, images, video and audio, so the user can send that item to the desktop app and choose its name and folder first. |
| `storage` | Saves the user's settings and the temporary "pause sending" timer on this device. Keeps a right-click download waiting for confirmation (its address, page address, referrer, browser user agent and file name) in session storage, because the background worker can stop in between. Also keeps, in session storage (cleared when the browser closes), the ids and file names of the downloads sent from this browser that finished since the popup was last opened (for the toolbar icon's finished mark and the popup's top rows), and the ids of finished downloads the user hid with "Clear finished" in the popup. Sync storage is not used and cookie values are not kept here. |
| `cookies` | Many downloads work only with the user's login for that site. When a download is sent, the extension reads the cookies for that download's address and passes them through native messaging to the desktop app on the same computer, so the app can make the request as the user. If the user paired the extension with an Inbound server of their own and sends a download there, the cookies go to that server instead, over the address the user typed. The extension has no server of the developer's and sends them nowhere else. The app stores them encrypted on the device with that download and sends them only to that download's own site. |
| `nativeMessaging` | The only channel to the Inbound Download Manager desktop app on the same computer, which the user installs separately. Used to send downloads, check the connection, list the app's newest 20 downloads in the popup and pause, resume, retry or delete them (and delete the file, if the user ticks that), open the app, open a finished download or show it in its folder (from the popup and from the "Download finished" notification's Open and Show in folder buttons), and show a folder picker. A paired Inbound server of the user's own is reached over its address instead, not through native messaging. Connecting starts the app's background process if it is not already running. |
| `notifications` | Shows a desktop notification with the result of a download being sent (sent to the app, already in the app, rejected, or app unavailable) and says why a right-clicked link cannot be sent. Without it, a sent download would disappear from Chrome with no explanation. It also shows a "Download finished" notification, with the file's name and Open and Show in folder buttons that act on the app, when the user chooses "Show a notification" under "When a download finishes" in Options (the default is to flash the toolbar icon, which needs no notification). The user can turn these off in Options, apart from the one saying a site is not supported. |
| Host permission (`http://*/*`, `https://*/*`) | Downloads can start from any website, so the sites cannot be listed in advance. Access is used to read the cookies for an address being sent, and to read a tab's address and title for the source page and package name. The extension makes no network requests of its own, except to an Inbound server the user runs and paired in Options (its address is asked for at pairing). Page contents are not collected through this permission and nothing is sent to the developer. |
| Content script (all http and https pages, top frame) | Lists the addresses of the page's links, images, video and audio when the user opens Download All. Only while automatic sending is on, checks whether the Delete key is held during a click, so that one download can stay in Chrome; it keeps no record of keystrokes. It adds nothing to the page. Page data goes only to the extension and, for downloads the user picks, to the desktop app. |

**Are you using remote code?** No.

**Data usage.** Tick these, and check the labels against the form:

| Category | Tick | Why |
|---|---|---|
| Authentication information | Yes | Cookies for the download's address, which can include sign-in cookies. |
| Web history | Yes | Addresses of downloads and the pages they came from. |
| User activity | Yes | While automatic sending is on: watches new browser downloads, and whether Delete is held during a click. |
| Website content | Yes | Link addresses and labels on a page, when the user opens Download All. |
| Personally identifiable information | No | Nothing targets it. It could appear only by accident inside an address or file name. |
| Health, financial, personal communications, location | No | Nothing reads these. |

**Certifications:** tick all three (not sold or transferred outside the approved uses; not used for
unrelated purposes; not used for creditworthiness or lending). The code supports each one.

**Privacy policy URL:**
`https://github.com/Kaan88/inbound/blob/main/docs/chrome-extension-privacy.md`

It must be online before you submit, so `docs\chrome-extension-privacy.md` has to be pushed first.

## Distribution tab

- **Payments:** free.
- **Visibility:** all three options get the same review, so this only decides who can install it.
  **Private** with your own email as a tester is closest to private use. **Unlisted** lets anyone with the
  link install it. **Public** lists it in the store.
- **Regions:** all, or just your own.

## Test instructions tab

Fill in `<version>` and `<sha256>` from the release made in step 2.

```text
This extension is the browser half of a desktop app for Windows, macOS and Linux. It cannot be fully tested without the app.

Tested on Windows 11 x64; the installer also accepts 64-bit Windows 10 version 1809 or later. No account is needed.

Install the desktop app:
https://github.com/Kaan88/inbound/releases/download/v<version>/InboundSetup-<version>.exe
SHA-256: <sha256>
The installer is not code-signed, so Windows SmartScreen may warn about it (More info, then Run anyway).

Then:
1. Install the extension. Options opens by itself. "Automatically send downloads to the desktop app" is already ticked; leave it on.
2. Click the extension's toolbar icon (under the puzzle-piece icon until it is pinned). It should say "Connected to the desktop app".
3. Download any direct link to a .zip file. The download should leave Chrome's list and appear in the Inbound Download Manager window (click Open app in the popup if the window is closed).
4. Right-click any link and choose "Download with Inbound Download Manager". A window opens to confirm the name and folder.
5. In the toolbar popup, click "Download all links..." on a page with links. Pick some and click "Download selected".
6. Open the toolbar popup again. It lists these downloads, newest first, with Pause, Resume and Delete.

Pairing with an Inbound server is optional and needs a server of your own, so it is not part of these steps.

Without the desktop app: the popup says the app is required and links to it, and downloads stay in Chrome. That is the expected behaviour, not a fault.

YouTube is deliberately not supported.
```
