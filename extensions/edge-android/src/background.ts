// Edge on Android: hands each download to the Inbound app on the same phone, without a tap. The download is paused, the app
// proves it is the paired one, and Edge's copy goes only after the app has stored the download. When the app does not answer,
// a page offers to open it and sends the download as soon as it does.
//
// Nothing is lost on any path: whenever Inbound does not take a download, Edge carries on with it.

import { browserCookieHeaders } from "../../chrome/src/browser-cookies.ts";
import { removeAcceptedBrowserDownload } from "../../chrome/src/browser-download-cleanup.ts";
import { responseDownload } from "../../chrome/src/response-download.ts";
import type { CopyState, HandoffPayload, Reply, Request, Waiting } from "./messages.ts";
import { greet, pair, PhoneAway, PhoneUnpaired, send, unpair, type Pairing } from "./phone.ts";
import { choose, describe } from "./rules.ts";

/** A download that was caught and is not settled yet. Kept in storage, so a stopped service worker loses none. */
interface Held {
  /** Also the request id: the app takes a repeat of the same one as the same download. */
  id: string;
  url: string;
  finalUrl?: string;
  referrer?: string;
  mime?: string;
  /** For the page. The app is told a name only when the browser or the site gave one. */
  name: string;
  givenName?: string;
  size: number;
  downloadId: number | null;
  tabId: number | null;
  openerTabId: number | null;
  at: number;
}
interface Stored { on: boolean; cookies: boolean; pairing: Pairing | null; problem: string; held: Held[]; log: string[]; sawEvent: boolean }

/** How long a response may go without its download event before it is sent anyway. */
const NO_EVENT_MS = 2500;
/** A download event this much later still belongs to a response already sent. */
const SAME_DOWNLOAD_MS = 60_000;
const LOG_LINES = 60;

const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);
const origin = () => `chrome-extension://${chrome.runtime.id}`;

// Storage is changed one step at a time, so two downloads at once can't overwrite each other's record. The network is never
// waited for inside.
let queue: Promise<unknown> = Promise.resolve();
function locked<T>(work: () => Promise<T>): Promise<T> {
  const result = queue.then(work);
  queue = result.catch(() => undefined);
  return result;
}

async function load(): Promise<Stored> {
  const stored = await chrome.storage.local.get(["on", "cookies", "pairing", "problem", "held", "log", "sawEvent"]) as Partial<Stored>;
  return {
    on: stored.on !== false,
    cookies: stored.cookies !== false,
    pairing: typeof stored.pairing?.token === "string" ? stored.pairing : null,
    problem: typeof stored.problem === "string" ? stored.problem : "",
    held: Array.isArray(stored.held) ? stored.held : [],
    log: Array.isArray(stored.log) ? stored.log : [],
    sawEvent: stored.sawEvent === true,
  };
}

const save = (values: Partial<Stored>) => chrome.storage.local.set(values);

function note(text: string): Promise<void> {
  return locked(async () => {
    const { log } = await load();
    await save({ log: [...log, `${new Date().toISOString().slice(11, 19)} ${text}`].slice(-LOG_LINES) });
  });
}

// Downloads this run of the service worker looks after. One that is held but not in here was left by a run that was stopped.
const mine = new Set<string>();
const SWEEP = "sweep";

async function add(held: Held): Promise<void> {
  mine.add(held.id);
  await locked(async () => save({ held: [...(await load()).held, held] }));
  // Wakes the service worker if the browser stops it before this one is settled.
  void chrome.alarms?.create(SWEEP, { periodInMinutes: 1 });
}
/** Changes a held download as it is stored now. Undefined when it was settled meanwhile. */
const change = (id: string, values: Partial<Held>) => locked(async () => {
  const { held } = await load();
  const now = held.find((item) => item.id === id);
  if (now) await save({ held: held.map((item) => item.id === id ? { ...item, ...values } : item) });
  return now && { ...now, ...values };
});
async function drop(id: string): Promise<void> {
  await locked(async () => save({ held: (await load()).held.filter((item) => item.id !== id) }));
  mine.delete(id);
}
const find = async (id: string) => (await load()).held.find((item) => item.id === id);

async function copyState(held: Held): Promise<CopyState> {
  if (held.downloadId === null) return "none";
  const [item] = await chrome.downloads.search({ id: held.downloadId });
  if (!item) return "none";
  if (item.state === "complete") return "complete";
  if (item.state === "interrupted") return "stopped";
  return item.paused ? "paused" : "running";
}

async function view(held: Held): Promise<Waiting> {
  const { id, url, name, size } = held;
  return { id, url, name, size, copy: await copyState(held) };
}

/** Lets Edge finish the download itself. Throws when neither its own copy nor a new one could be started. */
async function keepInEdge(held: Held): Promise<void> {
  const copy = await copyState(held);
  // Finished, still going, or not ours to see: nothing to start.
  if (copy !== "paused" && copy !== "stopped") return;
  try {
    await chrome.downloads.resume(held.downloadId!);
    return;
  } catch (error) {
    await note(`resume failed: ${errorText(error)}`);
  }
  await chrome.downloads.download({ url: held.url });
}

/** Removes Edge's unfinished copy. A finished file is the user's and stays. */
async function removeCopy(held: Held): Promise<boolean> {
  const copy = await copyState(held);
  if (copy === "complete" || copy === "none") return true;
  return removeAcceptedBrowserDownload(chrome.downloads, held.downloadId!);
}

/** Sends a held download. Resolves when the app has stored it; throws PhoneAway when the app has to be opened first. */
async function handOver(held: Held): Promise<void> {
  const { pairing, cookies } = await load();
  if (!pairing) throw new PhoneUnpaired("This browser isn't paired with Inbound.");
  await greet(pairing, origin());
  const payload: HandoffPayload = {
    requestId: held.id,
    extensionId: chrome.runtime.id,
    url: held.url,
    finalUrl: held.finalUrl,
    pageUrl: held.referrer,
    referrer: held.referrer,
    userAgent: navigator.userAgent,
    suggestedFileName: held.givenName,
    mimeType: held.mime,
    totalBytes: held.size || undefined,
    startMode: "startNow",
    isAutoIntercept: true,
    // Read after the app has proved itself, and only for the file's own site.
    headers: cookies ? await browserCookieHeaders(held.url, {}, held.finalUrl) : {},
  };
  try {
    await send(pairing, payload);
  } catch (error) {
    // The answer may have been lost after the app stored it; the same request id makes asking again safe.
    if (error instanceof PhoneUnpaired || !(error instanceof TypeError || (error as Error)?.name === "TimeoutError")) throw error;
    await greet(pairing, origin());
    await send(pairing, payload);
  }
}

// One attempt at a time for each download: the page asks again every moment.
const attempts = new Map<string, Promise<boolean>>();

/** Whether the download is settled: the app has it, or Edge keeps it. False when the app still has to be opened. */
function settle(held: Held): Promise<boolean> {
  const running = attempts.get(held.id);
  if (running) return running;
  const attempt = (async () => {
    try {
      await handOver(held);
    } catch (error) {
      if (error instanceof PhoneAway) return false;
      const problem = errorText(error);
      await note(`not taken: ${error instanceof PhoneUnpaired ? "not paired" : "refused or failed"}, kept in Edge`);
      await locked(() => save({ problem }));
      // The user may have chosen something else meanwhile.
      if (await find(held.id)) await keepInEdge(await find(held.id) ?? held);
      return finish(held.id);
    }
    await locked(() => save({ problem: "" }));
    // Accepted: from here on Edge must not start it again, whatever fails.
    const latest = await find(held.id) ?? held;
    if (latest.downloadId === null) sentFromResponse.set(held.url, Date.now());
    const removed = await removeCopy(latest).catch(() => false);
    await note(`sent to Inbound${latest.downloadId === null ? ", Edge's copy not seen" : removed ? ", Edge's copy removed" : ", but Edge's copy could not be removed"}`);
    return finish(held.id);
  })().finally(() => attempts.delete(held.id));
  attempts.set(held.id, attempt);
  return attempt;
}

async function finish(id: string): Promise<true> {
  const held = await find(id);
  await drop(id);
  if (held) await closePage(held);
  return true;
}

async function openPage(held: Held): Promise<void> {
  const url = chrome.runtime.getURL(`handoff.html?id=${held.id}`);
  let tab: chrome.tabs.Tab;
  try {
    tab = await chrome.tabs.create({ url, active: true, ...(held.openerTabId === null ? {} : { openerTabId: held.openerTabId }) });
  } catch {
    // The page that started the download may have closed itself, or the browser may not take an opener.
    tab = await chrome.tabs.create({ url, active: true });
  }
  await change(held.id, { tabId: tab.id ?? null });
}

async function closePage(held: Held): Promise<void> {
  if (held.tabId === null) return;
  await chrome.tabs.remove(held.tabId).catch(() => undefined);
  if (held.openerTabId !== null) await chrome.tabs.update(held.openerTabId, { active: true }).catch(() => undefined);
}

async function activeTab(): Promise<number | null> {
  try {
    const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
    return tab?.id ?? null;
  } catch {
    return null;
  }
}

/** Sends it, or opens the page that waits for Inbound. */
async function dispatch(held: Held): Promise<void> {
  if (await settle(held)) return;
  await note("Inbound did not answer, page opened");
  try {
    await openPage(held);
  } catch (error) {
    await note(`page did not open: ${errorText(error)}`);
    await keepInEdge(await find(held.id) ?? held);
    await drop(held.id);
  }
}

// Kept for a minute, by address. seen: its download event arrived. sentFromResponse: Inbound has it, and its event has not
// come. names: the name the site gave. posted: the answer to a form, which a link alone can't ask for again.
const seen = new Map<string, number>();
const sentFromResponse = new Map<string, number>();
const posted = new Map<string, number>();
const names = new Map<string, { at: number; name: string }>();
function forgetOld(): void {
  const old = Date.now() - SAME_DOWNLOAD_MS;
  for (const map of [seen, sentFromResponse, posted]) for (const [url, at] of map) if (at < old) map.delete(url);
  for (const [url, { at }] of names) if (at < old) names.delete(url);
}

async function onCreated(item: chrome.downloads.DownloadItem): Promise<void> {
  if (item.byExtensionId === chrome.runtime.id) return;
  // A browser can report its old downloads when it starts.
  const started = Date.parse(item.startTime);
  if (item.state === "interrupted" || (Number.isFinite(started) && Date.now() - started > SAME_DOWNLOAD_MS)) return;

  const address = item.finalUrl || item.url;
  const siteName = names.get(address)?.name;
  const choice = choose({ ...item, filename: item.filename || siteName });
  const { on, pairing, sawEvent } = await load();
  if (!sawEvent) await locked(() => save({ sawEvent: true }));
  const why = !pairing ? "not paired" : !on ? "catching is off" : !choice.take ? choice.why : posted.has(address) ? "the answer to a form" : "";
  const event = `download event: ${describe(choice.take ? choice.name : item.filename || item.url, item.mime)}, ${item.state}${why && `, left in Edge: ${why}`}`;
  if (why || !choice.take || item.state !== "in_progress") return note(event);

  const given = item.filename && !/^content:/i.test(item.filename) ? item.filename.split(/[\\/]/).pop() : undefined;
  const held: Held = {
    // A link that only led on from a form is not asked for again: the file's own address is.
    id: crypto.randomUUID(), url: posted.has(item.url) ? address : item.url, finalUrl: item.finalUrl || undefined, referrer: item.referrer || undefined,
    mime: item.mime || undefined, name: choice.name, givenName: siteName || given || undefined,
    size: item.totalBytes > 0 ? item.totalBytes : 0, downloadId: item.id, tabId: null, openerTabId: null, at: Date.now(),
  };
  // Already sent from its response (below): only Edge's copy is left to remove. Once: the same link tapped again is new.
  const late = async () => note(`late download event, ${await removeCopy(held) ? "Edge's copy removed" : "Edge's copy could not be removed"}`);
  if (sentFromResponse.delete(address)) return late();
  // Its response is being sent, or its page is open: that settles this copy too.
  const waiting = (await load()).held.find((other) => other.downloadId === null && other.url === address);
  if (waiting && !await change(waiting.id, { downloadId: item.id })) return sentFromResponse.delete(address) ? late() : undefined;

  // Recorded before it is paused, so a stopped service worker leaves nothing paused and forgotten. Nothing else comes first:
  // a small file is finished in a moment.
  if (!waiting) await add(held);
  const pause = await chrome.downloads.pause(item.id).then(() => "", (error) => `pause failed: ${errorText(error)}`);
  const copy = await copyState(held);
  await note(event);
  await note(pause || `pause: ${copy}`);
  if (waiting) {
    // Settled while this one was being paused: it goes the same way.
    if (await find(waiting.id)) return;
    return sentFromResponse.delete(address) ? late() : keepInEdge(held);
  }
  if (copy === "complete") {
    await note("already finished, left in Edge");
    return drop(held.id);
  }
  const openerTabId = await activeTab();
  await dispatch(await change(held.id, { openerTabId }) ?? held);
}

/** Settles what a stopped service worker or browser left held with no page to answer on. */
async function sweep(): Promise<void> {
  const { held: all } = await load();
  if (all.length === 0) void chrome.alarms?.clear(SWEEP);
  for (const held of all) {
    if (mine.has(held.id)) continue;
    if (held.tabId !== null && await chrome.tabs.get(held.tabId).then(() => true, () => false)) continue;
    if (mine.has(held.id)) continue;
    mine.add(held.id);
    await note("left over");
    // Inbound may have it already: the same request id makes asking again safe, and then Edge must not finish it too.
    if (await settle(held)) continue;
    await note("kept in Edge");
    await keepInEdge(held).catch(failed("left over"));
    await drop(held.id);
  }
}

const failed = (what: string) => (error: unknown) => void note(`${what}: ${errorText(error)}`);

// Edge on Android may lack one of these events. A missing one is skipped, so the rest and the test report still work.
chrome.downloads?.onCreated?.addListener((item) => {
  forgetOld();
  for (const url of [item.url, item.finalUrl]) if (url) seen.set(url, Date.now());
  onCreated(item).then(sweep).catch(failed("catch failed"));
});

// The site's own file name comes with the response, before the browser's download has one. And if Edge on Android never
// reports a download, its response is what sends it: then Edge's own copy can't be stopped from here. Only a response the
// site itself marks as a file counts for that, since Edge may show the others, and only one the page itself went to. The
// first download event ends this for good: from then on a response without one is a download Edge did not allow.
chrome.webRequest?.onHeadersReceived?.addListener((details) => {
  if (details.method === "GET") posted.delete(details.url);
  else posted.set(details.url, Date.now());
  const found = responseDownload(details as Parameters<typeof responseDownload>[0]);
  if (!found) return undefined;
  forgetOld();
  if (found.fileName) names.set(details.url, { at: Date.now(), name: found.fileName });
  const attachment = details.responseHeaders?.some(({ name, value }) => name.toLowerCase() === "content-disposition" && /^\s*attachment\b/i.test(value ?? ""));
  const referrer = (details as { initiator?: string }).initiator;
  const choice = choose({ url: details.url, filename: found.fileName, mime: found.mime });
  if (!attachment || !choice.take || details.method !== "GET" || details.type !== "main_frame") return undefined;
  setTimeout(() => {
    void (async () => {
      const { on, pairing, sawEvent } = await load();
      if (!pairing || !on || sawEvent || seen.has(details.url)) return;
      await note(`no download event after ${NO_EVENT_MS / 1000} s: ${describe(choice.name, found.mime)}`);
      const held: Held = {
        id: crypto.randomUUID(), url: details.url, referrer: referrer && /^https?:/.test(referrer) ? `${referrer}/` : undefined, mime: found.mime || undefined,
        name: choice.name, givenName: found.fileName || undefined, size: found.totalBytes ?? 0, downloadId: null, tabId: null, openerTabId: await activeTab(), at: Date.now(),
      };
      await add(held);
      await dispatch(held);
    })().catch(failed("response failed"));
  }, NO_EVENT_MS);
  return undefined;
}, { urls: ["http://*/*", "https://*/*"], types: ["main_frame", "sub_frame"] }, ["responseHeaders"]);

chrome.tabs?.onRemoved?.addListener((tabId) => {
  void (async () => {
    const open = (await load()).held.find((item) => item.tabId === tabId);
    if (!open) return;
    // A running attempt may still hand it over.
    await attempts.get(open.id);
    const held = await find(open.id);
    if (!held) return;
    await note("page closed, kept in Edge");
    await keepInEdge(held);
    await drop(held.id);
  })().catch(failed("after closing"));
});

// At every start of the service worker, and every minute while something is held.
chrome.runtime.onStartup?.addListener(() => void sweep().catch(failed("left over")));
chrome.alarms?.onAlarm?.addListener(({ name }) => { if (name === SWEEP) void sweep().catch(failed("left over")); });
void sweep().catch(failed("left over"));

chrome.runtime.onInstalled?.addListener(({ reason }) => {
  // Pairing comes first: without it every download stays in Edge.
  if (reason === "install") void chrome.tabs.create({ url: chrome.runtime.getURL("popup.html") }).catch(() => undefined);
});

async function answer(request: Request): Promise<Reply> {
  switch (request.type) {
    case "log":
      await note(request.text.slice(0, 200));
      return { ok: true };
    case "set":
      await locked(() => save({ ...(typeof request.on === "boolean" ? { on: request.on } : {}), ...(typeof request.cookies === "boolean" ? { cookies: request.cookies } : {}) }));
      return { ok: true };
    case "state": {
      const { pairing, on, cookies, problem, held, log } = await load();
      return { ok: true, state: { paired: pairing !== null, on, cookies, problem, log, waiting: await Promise.all(held.map(view)) } };
    }
    case "pair": {
      const pairing = await pair(request.code, origin());
      await locked(() => save({ pairing, cookies: request.cookies, problem: "" }));
      await note("paired");
      return { ok: true };
    }
    case "unpair": {
      const { pairing } = await load();
      await locked(() => save({ pairing: null, problem: "" }));
      if (pairing) await unpair(pairing, origin());
      await note("unpaired");
      return { ok: true };
    }
    case "check": {
      const { pairing } = await load();
      if (!pairing) return { ok: false, error: "Not paired." };
      await greet(pairing, origin());
      return { ok: true };
    }
  }

  const held = await find(request.id);
  if (!held) return { ok: true, item: null };
  switch (request.type) {
    case "try": {
      if (await settle(held)) return { ok: true, item: null };
      const now = await find(held.id);
      return { ok: true, item: now ? await view(now) : null };
    }
    case "open":
      // Its page may still be open behind the popup.
      try {
        if (held.tabId === null) throw new Error("closed");
        await chrome.tabs.update(held.tabId, { active: true });
      } catch {
        await openPage({ ...held, openerTabId: null });
      }
      return { ok: true };
    case "keep":
      try {
        await keepInEdge(held);
      } catch (error) {
        await note(`keep failed: ${errorText(error)}`);
        return { ok: false, error: "Edge could not start it again. Tap the link on the page once more." };
      }
      await note("kept in Edge");
      break;
    case "sent":
      if (!await removeCopy(held)) return { ok: false, error: "Edge kept its copy. Cancel it in Edge's Downloads." };
      await note("shared by hand, Edge's copy removed");
      break;
  }
  await finish(held.id);
  return { ok: true, item: null };
}

chrome.runtime.onMessage.addListener((request: Request, sender, reply: (value: Reply) => void) => {
  if (sender.id !== chrome.runtime.id) return false;
  answer(request).then(reply, (error) => reply({ ok: false, error: errorText(error) }));
  return true;
});
