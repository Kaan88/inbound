// The IDs the desktop app accepts: BrowserBridge.cs holds the same four. Only these can connect.
const STORE_EXTENSION_ID = "olhbcdbjdnfoiinllnlpandggadfabfm";
const EDGE_STORE_EXTENSION_ID = "ifoagddcenmjpbklkhghbdmgplldcdci";
const UNPACKED_EXTENSION_ID = "pknddmneejadnnngffojnoecojhdfalc";
const FIREFOX_EXTENSION_ID = "inbound-bridge@kaan88";

/** Only a refused copy with an unknown ID needs replacing rather than an app update. */
export function needsStoreCopy(extensionId: string | undefined): boolean {
  return !!extensionId && extensionId !== STORE_EXTENSION_ID && extensionId !== EDGE_STORE_EXTENSION_ID &&
    extensionId !== UNPACKED_EXTENSION_ID && extensionId !== FIREFOX_EXTENSION_ID;
}

export function extensionStoreUrl(): string {
  return navigator.userAgent.includes("Edg/")
    ? `https://microsoftedge.microsoft.com/addons/detail/${EDGE_STORE_EXTENSION_ID}`
    : `https://chromewebstore.google.com/detail/${STORE_EXTENSION_ID}`;
}

/** True when the error means the desktop app is not on this computer at all. */
export function isAppMissing(error: string | undefined): boolean {
  return /not found|no such native application/i.test(error ?? "");
}

/** What a connection error means to someone using the extension, in place of Chrome's wording. */
export function connectionProblem(
  error: string | undefined,
  extensionId: string | undefined = globalThis.chrome?.runtime?.id,
): string {
  if (isAppMissing(error)) {
    return "This extension needs the Inbound Download Manager desktop app, which is not installed.";
  }
  if (/forbidden/i.test(error ?? "")) {
    // Updating the app cannot help a copy whose ID came from its own folder.
    if (needsStoreCopy(extensionId)) {
      return `The desktop app does not accept this copy of the extension (ID ${extensionId}). ` +
        "A store package loaded unpacked gets a new ID from its folder. " +
        "Install the extension from the Chrome Web Store (Chrome) or Microsoft Edge Add-ons (Edge).";
    }
    return "Update the Inbound Download Manager desktop app. The installed version does not recognise this extension.";
  }
  return "Start Inbound Download Manager, or run its installer again.";
}

/** An error ready to show: connection errors in plain words, anything else as it is. */
export function readableError(message: string): string {
  return /native|could not reach/i.test(message) ? connectionProblem(message) : message;
}
