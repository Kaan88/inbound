// The service worker against a stand-in browser: what happens to Edge's copy on every way out. Run scripts/build.mjs first.
import assert from "node:assert/strict";
import { test } from "node:test";
import path from "node:path";
import { pathToFileURL } from "node:url";

const script = pathToFileURL(path.resolve(import.meta.dirname, "..", "dist", "background.js")).href;
let runs = 0;

function event() {
  const listeners = [];
  return { addListener: (listener) => listeners.push(listener), fire: (...args) => listeners.map((listener) => listener(...args)) };
}

/** Loads the service worker with its own browser. Options make one part of the browser fail. */
async function start({ tabsFail = false, pauseFails = false, resumeFails = false, keptStorage = {}, missing = [] } = {}) {
  const store = structuredClone(keptStorage);
  const downloads = new Map();
  const calls = [], opened = [];
  const tabs = new Set();
  let nextTab = 10;
  const need = (id) => { const item = downloads.get(id); if (!item) throw new Error("Invalid download id"); return item; };
  const chrome = {
    runtime: { id: "self", getURL: (file) => `chrome-extension://self/${file}`, sendMessage: async () => undefined, onMessage: event() },
    storage: { local: {
      get: async (keys) => structuredClone(Object.fromEntries(keys.filter((key) => key in store).map((key) => [key, store[key]]))),
      set: async (values) => { Object.assign(store, structuredClone(values)); },
    } },
    downloads: {
      onCreated: event(), onChanged: event(), onErased: event(),
      search: async ({ id }) => downloads.has(id) ? [structuredClone(downloads.get(id))] : [],
      pause: async (id) => { calls.push(`pause ${id}`); if (pauseFails) throw new Error("not in progress"); need(id).paused = true; },
      resume: async (id) => { calls.push(`resume ${id}`); if (resumeFails) throw new Error("cannot resume"); Object.assign(need(id), { paused: false, state: "in_progress" }); },
      cancel: async (id) => { calls.push(`cancel ${id}`); if (need(id).state === "in_progress") Object.assign(need(id), { state: "interrupted", paused: false }); },
      erase: async ({ id }) => { calls.push(`erase ${id}`); downloads.delete(id); return [id]; },
      download: async ({ url }) => { calls.push(`download ${url}`); return 99; },
    },
    tabs: {
      onRemoved: event(),
      query: async () => [{ id: 1 }],
      create: async ({ url }) => { calls.push("open"); if (tabsFail) throw new Error("no tabs"); const id = nextTab++; tabs.add(id); opened.push(url); return { id }; },
      remove: async (id) => { calls.push(`close ${id}`); tabs.delete(id); },
      update: async (id) => { calls.push(`show ${id}`); },
    },
    webRequest: { onHeadersReceived: event() },
  };
  for (const [api, name] of missing) delete chrome[api][name];
  globalThis.chrome = chrome;
  await import(`${script}?run=${++runs}`);
  const send = (request) => new Promise((resolve) => chrome.runtime.onMessage.fire(request, { id: "self" }, resolve));
  return {
    calls, opened, downloads, store, chrome, send,
    records: () => store.records ?? [],
    async begin(extra = {}) {
      const item = {
        id: 7, url: "https://files.example/big.zip?token=secret", finalUrl: "https://files.example/big.zip?token=secret", filename: "",
        mime: "application/zip", state: "in_progress", paused: false, totalBytes: 5000, startTime: new Date().toISOString(), ...extra,
      };
      downloads.set(item.id, item);
      chrome.downloads.onCreated.fire(structuredClone(item));
      await send({ type: "state" }); // waits for the work before it
      return item;
    },
    async closeTab(id) { chrome.tabs.onRemoved.fire(id, {}); await send({ type: "state" }); },
  };
}

test("a download is paused, and a page opens for it", async () => {
  const browser = await start();
  await browser.begin();
  assert.deepEqual(browser.calls, ["pause 7", "open"]);
  const [record] = browser.records();
  assert.deepEqual(browser.opened, [`chrome-extension://self/handoff.html?id=${record.id}`]);
  const { item } = await browser.send({ type: "get", id: record.id });
  assert.equal(item.copy, "paused");
  assert.equal(item.name, "big.zip");
  assert.equal(item.url, "https://files.example/big.zip?token=secret");
});

test("Edge's copy goes only when the user says Inbound has it", async () => {
  const browser = await start();
  await browser.begin();
  const { id } = browser.records()[0];
  await browser.send({ type: "shared", id });
  assert.equal(browser.downloads.get(7).paused, true);
  assert.deepEqual(await browser.send({ type: "sent", id }), { ok: true });
  assert.equal(browser.downloads.size, 0);
  assert.deepEqual(browser.calls.slice(2), ["cancel 7", "erase 7", "close 10", "show 1"]);
  assert.deepEqual(browser.records(), []);
});

test("Download in Edge instead resumes the same copy", async () => {
  const browser = await start();
  await browser.begin();
  await browser.send({ type: "keep", id: browser.records()[0].id });
  assert.deepEqual(browser.calls.slice(2), ["resume 7", "close 10", "show 1"]);
  assert.equal(browser.downloads.get(7).paused, false);
});

test("a copy that can't resume is downloaded again", async () => {
  const browser = await start({ resumeFails: true });
  await browser.begin();
  await browser.send({ type: "keep", id: browser.records()[0].id });
  assert.ok(browser.calls.includes("download https://files.example/big.zip?token=secret"));
});

test("closing the page unused resumes the copy; after a share it stays paused and listed", async () => {
  const unused = await start();
  await unused.begin();
  await unused.closeTab(10);
  assert.ok(unused.calls.includes("resume 7"));
  assert.deepEqual(unused.records(), []);

  const shared = await start();
  await shared.begin();
  await shared.send({ type: "shared", id: shared.records()[0].id });
  await shared.closeTab(10);
  assert.equal(shared.downloads.get(7).paused, true);
  assert.equal(shared.records().length, 1);
  const { state } = await shared.send({ type: "state" });
  assert.equal(state.waiting[0].copy, "paused");
});

test("when the page can't open, Edge carries on", async () => {
  const browser = await start({ tabsFail: true });
  await browser.begin();
  assert.equal(browser.downloads.get(7).paused, false);
  assert.ok(browser.calls.includes("resume 7"));
  assert.deepEqual(browser.records(), []);
});

test("a copy that can't be paused is reported as running, and a finished file is never removed", async () => {
  const browser = await start({ pauseFails: true });
  await browser.begin();
  const { id } = browser.records()[0];
  assert.equal((await browser.send({ type: "get", id })).item.copy, "running");
  browser.downloads.get(7).state = "complete";
  assert.equal((await browser.send({ type: "get", id })).item.copy, "complete");
  await browser.send({ type: "sent", id });
  assert.ok(!browser.calls.some((call) => /^(cancel|erase)/.test(call)));
  assert.ok(browser.downloads.has(7));
});

test("left in Edge: pages, images, blob addresses, its own restarts, old downloads, and everything when off", async () => {
  const browser = await start();
  await browser.begin({ url: "https://a.example/page.html", finalUrl: "https://a.example/page.html", mime: "text/html" });
  await browser.begin({ url: "https://a.example/a.png", finalUrl: "https://a.example/a.png", mime: "image/png" });
  await browser.begin({ url: "blob:https://a.example/1", finalUrl: "blob:https://a.example/1" });
  await browser.begin({ url: "https://me:pw@a.example/a.zip", finalUrl: "https://me:pw@a.example/a.zip" });
  await browser.begin({ byExtensionId: "self" });
  await browser.begin({ startTime: "2026-12-01T00:00:00Z" });
  await browser.begin({ state: "interrupted" });
  await browser.send({ type: "setOn", on: false });
  await browser.begin();
  assert.deepEqual(browser.calls, []);
});

test("the report's log holds no address or file name", async () => {
  const browser = await start();
  await browser.begin();
  const { state } = await browser.send({ type: "state" });
  assert.match(state.log.join("\n"), /download event: \.zip application\/zip, in_progress/);
  assert.doesNotMatch(state.log.join("\n"), /example|secret|big/);
});

const response = { url: "https://files.example/late.zip", method: "GET", statusCode: 200, type: "main_frame",
  responseHeaders: [{ name: "Content-Type", value: "application/zip" }, { name: "Content-Length", value: "2000" }] };

test("a response with no download event still opens the page, and a later event joins it", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const browser = await start();
  browser.chrome.webRequest.onHeadersReceived.fire(response);
  context.mock.timers.tick(2500);
  await browser.send({ type: "state" });
  assert.deepEqual(browser.calls, ["open"]);
  const { id } = browser.records()[0];
  assert.equal((await browser.send({ type: "get", id })).item.copy, "none");

  await browser.begin({ url: response.url, finalUrl: response.url });
  assert.deepEqual(browser.calls, ["open", "pause 7"]);
  assert.equal(browser.records().length, 1);
  assert.equal((await browser.send({ type: "get", id })).item.copy, "paused");
});

test("a response whose download event came opens one page", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const browser = await start();
  browser.chrome.webRequest.onHeadersReceived.fire(response);
  await browser.begin({ url: response.url, finalUrl: response.url });
  context.mock.timers.tick(2500);
  await browser.send({ type: "state" });
  assert.deepEqual(browser.calls, ["pause 7", "open"]);
});

test("a waiting download survives a stopped service worker", async () => {
  const first = await start();
  await first.begin();
  const again = await start({ keptStorage: first.store });
  again.downloads.set(7, first.downloads.get(7));
  assert.equal((await again.send({ type: "state" })).state.waiting[0].copy, "paused");
  await again.send({ type: "keep", id: first.records()[0].id });
  assert.ok(again.calls.includes("resume 7"));
});

test("a browser without some of the events still answers the pages", async () => {
  const browser = await start({ missing: [["downloads", "onCreated"], ["downloads", "onErased"], ["webRequest", "onHeadersReceived"], ["tabs", "onRemoved"]] });
  assert.equal((await browser.send({ type: "state" })).ok, true);
});
