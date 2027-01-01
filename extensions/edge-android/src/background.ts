// Edge on Android: pause a download, open a page that hands its link to the Inbound app, and keep Edge's copy until the
// user says Inbound has it. The app takes links only from Android's share list (ACTION_SEND without the BROWSABLE
// category, so an intent: link from a browser can't reach it), and a share needs a tap on a page.
//
// Nothing is lost on any path: if the page can't open, or is closed unused, Edge carries on. No cookie is ever read.

import { removeAcceptedBrowserDownload } from "../../chrome/src/browser-download-cleanup.ts";
import { responseDownload } from "../../chrome/src/response-download.ts";
import type { CopyState, Reply, Request, Waiting } from "./messages.ts";
import { choose, describe } from "./rules.ts";

interface Record_ {
  id: string;
  url: string;
  name: string;
  size: number;
  shared: boolean;
  downloadId: number | null;
  tabId: number | null;
  openerTabId: number | null;
  at: number;
}
interface Stored { on: boolean; records: Record_[]; log: string[] }

/** How long a response may go without its download event before the page opens anyway. */
const NO_EVENT_MS = 2500;
/** A download event this much later still belongs to the page opened for its response. */
const SAME_DOWNLOAD_MS = 60_000;
const LOG_LINES = 60;

const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);

// One change at a time, so two downloads at once can't overwrite each other's record.
let queue: Promise<unknown> = Promise.resolve();
function locked<T>(work: () => Promise<T>): Promise<T> {
  const result = queue.then(work);
  queue = result.catch(() => undefined);
  return result;
}

async function load(): Promise<Stored> {
  const stored = await chrome.storage.local.get(["on", "records", "log"]) as Partial<Stored>;
  return {
    on: stored.on !== false,
    records: Array.isArray(stored.records) ? stored.records : [],
    log: Array.isArray(stored.log) ? stored.log : [],
  };
}

async function note(text: string): Promise<void> {
  const { log } = await load();
  log.push(`${new Date().toISOString().slice(11, 19)} ${text}`);
  await chrome.storage.local.set({ log: log.slice(-LOG_LINES) });
}

async function put(record: Record_): Promise<void> {
  const { records } = await load();
  await chrome.storage.local.set({ records: [...records.filter((item) => item.id !== record.id), record] });
}

async function drop(id: string): Promise<void> {
  const { records } = await load();
  await chrome.storage.local.set({ records: records.filter((item) => item.id !== id) });
}

async function find(id: string): Promise<Record_ | undefined> {
  return (await load()).records.find((item) => item.id === id);
}

async function copyState(record: Record_): Promise<CopyState> {
  if (record.downloadId === null) return "none";
  const [item] = await chrome.downloads.search({ id: record.downloadId });
  if (!item) return "none";
  if (item.state === "complete") return "complete";
  if (item.state === "interrupted") return "stopped";
  return item.paused ? "paused" : "running";
}

async function view(record: Record_): Promise<Waiting> {
  const { id, url, name, size, shared } = record;
  return { id, url, name, size, shared, copy: await copyState(record) };
}

/** Tells an open page to look again. No page open is fine. */
function changed(): void {
  void chrome.runtime.sendMessage({ type: "changed" }).catch(() => undefined);
}

async function openPage(record: Record_): Promise<void> {
  const url = chrome.runtime.getURL(`handoff.html?id=${record.id}`);
  let tab: chrome.tabs.Tab;
  try {
    tab = await chrome.tabs.create({ url, active: true, ...(record.openerTabId === null ? {} : { openerTabId: record.openerTabId }) });
  } catch {
    // The page that started the download may have closed itself, or the browser may not take an opener.
    tab = await chrome.tabs.create({ url, active: true });
  }
  await put({ ...record, tabId: tab.id ?? null });
}

async function closePage(record: Record_): Promise<void> {
  if (record.tabId !== null) await chrome.tabs.remove(record.tabId).catch(() => undefined);
  if (record.openerTabId !== null) await chrome.tabs.update(record.openerTabId, { active: true }).catch(() => undefined);
}

async function activeTab(): Promise<number | null> {
  try {
    const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
    return tab?.id ?? null;
  } catch {
    return null;
  }
}

async function newRecord(url: string, name: string, size: number | undefined, downloadId: number | null): Promise<Record_> {
  return {
    id: crypto.randomUUID(), url, name, size: size && size > 0 ? size : 0, shared: false, downloadId,
    tabId: null, openerTabId: await activeTab(), at: Date.now(),
  };
}

/** Lets Edge finish the download itself. Throws when neither its own copy nor a new one could be started. */
async function keepInEdge(record: Record_): Promise<void> {
  const copy = await copyState(record);
  // Finished, still going, or not ours to see: nothing to start.
  if (copy !== "paused" && copy !== "stopped") return;
  try {
    await chrome.downloads.resume(record.downloadId!);
    return;
  } catch (error) {
    await note(`resume failed: ${errorText(error)}`);
  }
  await chrome.downloads.download({ url: record.url });
}

// Addresses whose download event arrived, so the response watcher below stays out of the way.
const seen = new Map<string, number>();
function rememberSeen(...urls: Array<string | undefined>): void {
  const now = Date.now();
  for (const [url, at] of seen) if (now - at > SAME_DOWNLOAD_MS) seen.delete(url);
  for (const url of urls) if (url) seen.set(url, now);
}

async function onCreated(item: chrome.downloads.DownloadItem): Promise<void> {
  if (item.byExtensionId === chrome.runtime.id) return;
  // A browser can report its old downloads when it starts.
  const started = Date.parse(item.startTime);
  if (item.state === "interrupted" || (Number.isFinite(started) && Date.now() - started > SAME_DOWNLOAD_MS)) return;

  const choice = choose(item);
  const stored = await load();
  await note(`download event: ${describe(choice.take ? choice.name : item.filename || item.url, item.mime)}, ${item.state}` +
    (!stored.on ? ", catching is off" : choice.take ? "" : `, left in Edge: ${choice.why}`));
  if (!stored.on || !choice.take) return;

  const waiting = stored.records.find((record) => record.downloadId === null && record.url === choice.url && Date.now() - record.at < SAME_DOWNLOAD_MS);
  const record = waiting
    ? { ...waiting, downloadId: item.id }
    : await newRecord(choice.url, choice.name, item.totalBytes, item.id);
  await put(record);
  try {
    await chrome.downloads.pause(item.id);
    await note(`pause: ${await copyState(record)}`);
  } catch (error) {
    await note(`pause failed: ${errorText(error)}`);
  }
  if (waiting) return changed();
  try {
    await openPage(record);
  } catch (error) {
    await note(`page did not open: ${errorText(error)}`);
    await keepInEdge(record);
    await drop(record.id);
  }
}

// Edge on Android may lack one of these events. A missing one is skipped, so the rest and the test report still work.
chrome.downloads?.onCreated?.addListener((item) => {
  rememberSeen(item.url, item.finalUrl);
  void locked(() => onCreated(item)).catch((error) => locked(() => note(`catch failed: ${errorText(error)}`)));
});

chrome.downloads?.onChanged?.addListener(() => changed());
chrome.downloads?.onErased?.addListener(() => changed());

// If Edge on Android shows a download's response but never reports the download, the link can still be sent; Edge's own
// copy then can't be stopped from here, and the page says so.
chrome.webRequest?.onHeadersReceived?.addListener((details) => {
  const found = responseDownload(details as Parameters<typeof responseDownload>[0]);
  if (!found) return undefined;
  const choice = choose({ url: details.url, filename: found.fileName, mime: found.mime });
  if (!choice.take) return undefined;
  setTimeout(() => {
    if (seen.has(details.url)) return;
    void locked(async () => {
      if (seen.has(details.url) || !(await load()).on) return;
      await note(`no download event after ${NO_EVENT_MS / 1000} s: ${describe(choice.name, found.mime)}`);
      const record = await newRecord(choice.url, choice.name, found.totalBytes, null);
      await put(record);
      try {
        await openPage(record);
      } catch (error) {
        await note(`page did not open: ${errorText(error)}`);
        await drop(record.id);
      }
    }).catch(() => undefined);
  }, NO_EVENT_MS);
  return undefined;
}, { urls: ["http://*/*", "https://*/*"], types: ["main_frame", "sub_frame"] }, ["responseHeaders"]);

chrome.tabs?.onRemoved?.addListener((tabId) => {
  void locked(async () => {
    const record = (await load()).records.find((item) => item.tabId === tabId);
    if (!record) return;
    const copy = await copyState(record);
    // After a share the app may have it, so Edge's paused copy waits in the popup for an answer.
    if (record.shared && copy === "paused") {
      await note("page closed after a share, copy left paused");
      return put({ ...record, tabId: null });
    }
    await note(`page closed, copy ${copy}`);
    // Stopped here means the user stopped it in Edge's own list.
    if (copy === "paused") await keepInEdge(record);
    await drop(record.id);
  }).catch((error) => locked(() => note(`after closing: ${errorText(error)}`)));
});

async function answer(request: Request): Promise<Reply> {
  if (request.type === "log") {
    await note(request.text.slice(0, 200));
    return { ok: true };
  }
  if (request.type === "setOn") {
    await chrome.storage.local.set({ on: request.on });
    return { ok: true };
  }
  if (request.type === "state") {
    const { on, records, log } = await load();
    return { ok: true, state: { on, log, waiting: await Promise.all(records.map(view)) } };
  }

  const record = await find(request.id);
  if (!record) return { ok: true, item: null };
  switch (request.type) {
    case "get":
      return { ok: true, item: await view(record) };
    case "shared":
      await put({ ...record, shared: true });
      return { ok: true };
    case "open":
      // Its page may still be open behind the popup.
      try {
        if (record.tabId === null) throw new Error("closed");
        await chrome.tabs.update(record.tabId, { active: true });
      } catch {
        await openPage({ ...record, openerTabId: null });
      }
      return { ok: true };
    case "keep":
      try {
        await keepInEdge(record);
      } catch (error) {
        await note(`keep failed: ${errorText(error)}`);
        return { ok: false, error: "Edge could not start it again. Tap the link on the page once more." };
      }
      await note("kept in Edge");
      break;
    case "sent": {
      const copy = await copyState(record);
      // A finished file is the user's; only an unfinished copy is removed.
      if (copy !== "complete" && copy !== "none" && !await removeAcceptedBrowserDownload(chrome.downloads, record.downloadId!)) {
        await note("sent, but Edge's copy could not be removed");
        return { ok: false, error: "Edge kept its copy. Cancel it in Edge's Downloads." };
      }
      await note(`sent, copy was ${copy}`);
      break;
    }
  }
  await drop(record.id);
  await closePage(record);
  return { ok: true };
}

chrome.runtime.onMessage.addListener((request: Request, sender, reply: (value: Reply) => void) => {
  if (sender.id !== chrome.runtime.id) return false;
  locked(() => answer(request)).then(reply, (error) => reply({ ok: false, error: errorText(error) }));
  return true;
});
