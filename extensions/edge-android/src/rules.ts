// Which downloads this build hands over, on top of the desktop extension's own rules (../../chrome/src).

import { DEFAULT_SETTINGS, decideCapture, extensionOf } from "../../chrome/src/capture-rules.ts";
import { chooseDownloadFileName } from "../../chrome/src/download-filename.ts";

/** The Inbound app ignores a longer address (LinkRules.MaxUrl in the Android app, tree 27f68aef). */
export const MAX_URL = 8192;

export interface SeenDownload {
  url: string;
  finalUrl?: string;
  referrer?: string;
  mime?: string;
  filename?: string;
}

export type Choice = { take: true; url: string; name: string } | { take: false; why: string };

/** Whether the app would accept this address from a share: HTTP(S), not too long, and no name or password in it. */
export function shareable(url: string): boolean {
  if (url.length > MAX_URL || /\s/.test(url)) return false;
  try {
    const parsed = new URL(url);
    return (parsed.protocol === "http:" || parsed.protocol === "https:") && !parsed.username && !parsed.password;
  } catch {
    return false;
  }
}

export function choose(item: SeenDownload): Choice {
  const url = item.finalUrl || item.url;
  // On Android the browser may name the file by a content: address, which holds no file name.
  const given = item.filename && !/^content:/i.test(item.filename) ? item.filename : undefined;
  const name = chooseDownloadFileName(given, item.url, item.finalUrl);
  const decision = decideCapture({ url: item.url, finalUrl: item.finalUrl, referrer: item.referrer, mime: item.mime, fileName: name }, DEFAULT_SETTINGS);
  if (!decision.capture) return { take: false, why: decision.reason ?? "not a web address" };
  if (!shareable(url)) return { take: false, why: "the app would not accept this address" };
  return { take: true, url, name };
}

/** A download for the test report: its type only, never its address, site or name. */
export function describe(name: string, mime: string | undefined): string {
  return `.${extensionOf(name) || "?"} ${(mime ?? "").split(";")[0] || "no type"}`;
}
