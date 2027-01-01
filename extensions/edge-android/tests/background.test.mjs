// The service worker against a stand-in browser and a stand-in app that speaks the real protocol: what happens to Edge's copy
// and to the sign-in on every way out. Run scripts/build.mjs first.
import assert from "node:assert/strict";
import { createHash, createHmac } from "node:crypto";
import path from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

const script = pathToFileURL(path.resolve(import.meta.dirname, "..", "dist", "background.js")).href;
const SELF = "abcdefghijklmnopabcdefghijklmnop";
const TOKEN = "ibt_test";
let runs = 0;

function event() {
  const listeners = [];
  return { addListener: (listener) => listeners.push(listener), fire: (...args) => listeners.map((listener) => listener(...args)) };
}
const settle = async () => { for (let i = 0; i < 60; i++) await new Promise((resolve) => setImmediate(resolve)); };

/** Loads the service worker with its own browser and app. Options make one part fail. */
async function start({ tabsFail = false, pauseFails = false, resumeFails = false, paired = true, storage = {}, missing = [], cookies } = {}) {
  const store = structuredClone({ ...(paired ? { pairing: { token: TOKEN, pairedAt: 1 } } : {}), ...(cookies === undefined ? {} : { cookies }), ...storage });
  const downloads = new Map();
  const calls = [], opened = [];
  const tabs = new Set([1]);
  let nextTab = 10;
  const need = (id) => { const item = downloads.get(id); if (!item) throw new Error("Invalid download id"); return item; };
  const chrome = {
    runtime: { id: SELF, getURL: (file) => `chrome-extension://${SELF}/${file}`, onMessage: event(), onInstalled: event(), onStartup: event() },
    storage: { local: {
      get: async (keys) => structuredClone(Object.fromEntries(keys.filter((key) => key in store).map((key) => [key, store[key]]))),
      set: async (values) => { Object.assign(store, structuredClone(values)); },
    } },
    cookies: { getAll: async ({ url }) => { calls.push("cookies"); return new URL(url).hostname === "files.example" ? [{ name: "session", value: "secret", path: "/" }] : []; } },
    downloads: {
      onCreated: event(),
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
      get: async (id) => { if (!tabs.has(id)) throw new Error("No tab"); return { id }; },
      create: async ({ url }) => { calls.push("open"); if (tabsFail) throw new Error("no tabs"); const id = nextTab++; tabs.add(id); opened.push(url); return { id }; },
      remove: async (id) => { calls.push(`close ${id}`); tabs.delete(id); chrome.tabs.onRemoved.fire(id, {}); },
      update: async (id) => { if (!tabs.has(id)) throw new Error("No tab"); calls.push(`show ${id}`); },
    },
    webRequest: { onHeadersReceived: event() },
  };

  // mode: how the app behaves. "on" is the paired app; "impostor" answers the port without knowing the token.
  const app = { mode: "on", requests: [], ack: { accepted: true } };
  const fetch = async (url, init) => {
    assert.ok(url.startsWith("http://127.0.0.1:47631/api/"), url);
    assert.equal(init.credentials, "omit");
    const where = url.slice("http://127.0.0.1:47631".length);
    const body = init.body ? JSON.parse(init.body) : undefined;
    if (app.mode === "off") throw new TypeError("Failed to fetch");
    app.requests.push({ where, body, authorization: init.headers.Authorization });
    const reply = (status, value) => ({ status, text: async () => value === undefined ? "" : JSON.stringify(value) });
    if (where === "/api/pair") return body.code === "GOODCODE" ? reply(200, { ok: true, token: TOKEN }) : reply(403, { error: "That code is wrong." });
    if (app.mode === "unpaired") return reply(401, { error: "no" });
    if (where === "/api/hello") {
      const key = app.mode === "impostor" ? "guess" : createHash("sha256").update(TOKEN).digest();
      return reply(200, { proof: createHmac("sha256", key).update(`inbound-phone\nchrome-extension://${SELF}\n${body.nonce}`).digest("hex") });
    }
    assert.equal(init.headers.Authorization, `Bearer ${TOKEN}`);
    if (where === "/api/pair/self") return reply(204);
    if (app.mode === "drops answer") { app.mode = "on"; throw new TypeError("Failed to fetch"); }
    return reply(200, { v: 1, type: "handoff.ack", replyTo: body.id, payload: app.ack });
  };

  for (const [api, name] of missing) delete chrome[api][name];
  Object.assign(globalThis, { chrome, fetch });
  await import(`${script}?run=${++runs}`);
  const send = (request) => new Promise((resolve) => chrome.runtime.onMessage.fire(request, { id: SELF }, resolve));
  return {
    app, calls, opened, downloads, store, chrome, send,
    held: () => store.held ?? [],
    sent: () => app.requests.filter(({ where }) => where === "/api/ipc").map(({ body }) => body.payload),
    async begin(extra = {}) {
      const item = {
        id: 7, url: "https://files.example/big.zip?token=x", finalUrl: "https://files.example/big.zip?token=x", filename: "",
        mime: "application/zip", referrer: "https://files.example/", state: "in_progress", paused: false, totalBytes: 5000, startTime: new Date().toISOString(), ...extra,
      };
      downloads.set(item.id, item);
      chrome.downloads.onCreated.fire(structuredClone(item));
      await settle();
      return item;
    },
    async closeTab(id) { tabs.delete(id); chrome.tabs.onRemoved.fire(id, {}); await settle(); },
  };
}

test("a download goes to Inbound without a tap, and Edge's copy goes after the app took it", async () => {
  const browser = await start();
  await browser.begin();
  assert.deepEqual(browser.calls, ["pause 7", "cookies", "cancel 7", "erase 7"]);
  const [payload] = browser.sent();
  assert.equal(payload.url, "https://files.example/big.zip?token=x");
  assert.deepEqual(payload.headers, { Cookie: "session=secret" });
  assert.equal(payload.suggestedFileName, undefined, "a name guessed from the address is not passed off as the site's");
  assert.deepEqual(browser.held(), []);
  assert.equal(browser.downloads.size, 0);
});

test("without the sign-in switch no cookie is read or sent", async () => {
  const browser = await start({ cookies: false });
  await browser.begin();
  assert.ok(!browser.calls.includes("cookies"));
  assert.deepEqual(browser.sent()[0].headers, {});
});

test("an app that took the port gets neither the token, the link nor the sign-in", async () => {
  const browser = await start();
  browser.app.mode = "impostor";
  await browser.begin();
  assert.ok(browser.app.requests.length > 0);
  for (const { where, authorization, body } of browser.app.requests) {
    assert.equal(where, "/api/hello");
    assert.equal(authorization, undefined);
    assert.deepEqual(Object.keys(body), ["nonce"]);
  }
  assert.ok(!browser.calls.includes("cookies"));
  assert.equal(browser.downloads.get(7).paused, true);
  assert.equal(browser.opened.length, 1);
});

test("when Inbound isn't running a page opens, and the download goes over once it is", async () => {
  const browser = await start();
  browser.app.mode = "off";
  await browser.begin();
  const [{ id }] = browser.held();
  assert.deepEqual(browser.opened, [`chrome-extension://${SELF}/handoff.html?id=${id}`]);
  const waiting = await browser.send({ type: "try", id });
  assert.equal(waiting.item.copy, "paused");
  assert.equal(waiting.item.name, "big.zip");
  browser.app.mode = "on";
  assert.equal((await browser.send({ type: "try", id })).item, null);
  await settle();
  assert.equal(browser.sent().length, 1);
  assert.equal(browser.downloads.size, 0);
  assert.deepEqual(browser.calls.slice(-2), ["close 10", "show 1"]);
  assert.ok(!browser.calls.some((call) => call.startsWith("resume")));
});

test("an answer that got lost is asked for again under the same id", async () => {
  const browser = await start();
  browser.app.mode = "drops answer";
  await browser.begin();
  const sent = browser.sent();
  assert.equal(sent.length, 2);
  assert.equal(sent[0].requestId, sent[1].requestId);
  assert.equal(browser.downloads.size, 0);
});

for (const [what, set] of [["refuses it", (app) => { app.ack = { accepted: false, error: "No space." }; }], ["forgot the pairing", (app) => { app.mode = "unpaired"; }]]) {
  test(`when Inbound ${what}, Edge carries on and the popup says why`, async () => {
    const browser = await start();
    set(browser.app);
    await browser.begin();
    assert.ok(browser.calls.includes("resume 7"));
    assert.equal(browser.downloads.get(7).paused, false);
    assert.deepEqual(browser.held(), []);
    assert.match((await browser.send({ type: "state" })).state.problem, /No space|Pair it again/);
  });
}

test("closing the page, or choosing Edge, resumes the same copy", async () => {
  for (const close of [true, false]) {
    const browser = await start();
    browser.app.mode = "off";
    await browser.begin();
    if (close) await browser.closeTab(10);
    else await browser.send({ type: "keep", id: browser.held()[0].id });
    await settle();
    assert.equal(browser.calls.filter((call) => call === "resume 7").length, 1);
    assert.equal(browser.downloads.get(7).paused, false);
    assert.deepEqual(browser.held(), []);
  }
});

test("a page closed while an attempt runs leaves nothing paused", async () => {
  const browser = await start();
  browser.app.mode = "off";
  await browser.begin();
  const trying = browser.send({ type: "try", id: browser.held()[0].id });
  await browser.closeTab(10);
  await trying;
  await settle();
  assert.equal(browser.downloads.get(7).paused, false);
  assert.deepEqual(browser.held(), []);
});

test("when the page can't open either, Edge carries on", async () => {
  const browser = await start({ tabsFail: true });
  browser.app.mode = "off";
  await browser.begin();
  assert.equal(browser.downloads.get(7).paused, false);
  assert.deepEqual(browser.held(), []);
});

test("a copy that can't resume is downloaded again, and one that can't pause is still removed", async () => {
  const stuck = await start({ resumeFails: true });
  stuck.app.ack = { accepted: false };
  await stuck.begin();
  assert.ok(stuck.calls.includes("download https://files.example/big.zip?token=x"));

  const running = await start({ pauseFails: true });
  await running.begin();
  assert.equal(running.downloads.size, 0);
});

test("a file Edge already finished is never removed", async () => {
  const browser = await start();
  browser.app.mode = "off";
  await browser.begin();
  Object.assign(browser.downloads.get(7), { state: "complete", paused: false });
  browser.app.mode = "on";
  await browser.send({ type: "try", id: browser.held()[0].id });
  assert.ok(browser.downloads.has(7));
  assert.ok(!browser.calls.some((call) => /^(cancel|erase)/.test(call)));
});

test("left in Edge: unpaired, off, pages, images, blob addresses, its own restarts and old downloads", async () => {
  const unpaired = await start({ paired: false });
  await unpaired.begin();
  assert.deepEqual(unpaired.calls, []);
  const browser = await start();
  await browser.begin({ url: "https://a.example/page.html", finalUrl: "https://a.example/page.html", mime: "text/html" });
  await browser.begin({ url: "https://a.example/a.png", finalUrl: "https://a.example/a.png", mime: "image/png" });
  await browser.begin({ url: "blob:https://a.example/1", finalUrl: "blob:https://a.example/1" });
  await browser.begin({ byExtensionId: SELF });
  await browser.begin({ startTime: "2026-12-01T00:00:00Z" });
  await browser.begin({ state: "interrupted" });
  await browser.send({ type: "set", on: false });
  await browser.begin();
  assert.deepEqual(browser.calls, []);
  assert.equal(browser.app.requests.length, 0);
});

const response = { url: "https://files.example/late", method: "GET", statusCode: 200, type: "main_frame",
  responseHeaders: [{ name: "Content-Type", value: "application/zip" }, { name: "Content-Disposition", value: 'attachment; filename="late.zip"' }] };

test("the site's file name goes along", async () => {
  const browser = await start();
  browser.chrome.webRequest.onHeadersReceived.fire(response);
  await browser.begin({ url: response.url, finalUrl: response.url });
  assert.equal(browser.sent()[0].suggestedFileName, "late.zip");
});

test("a response with no download event is sent, its late event only removes Edge's copy, and a second tap is new", async (context) => {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const browser = await start();
  browser.chrome.webRequest.onHeadersReceived.fire(response);
  context.mock.timers.tick(2500);
  await settle();
  assert.equal(browser.sent().length, 1);
  await browser.begin({ url: response.url, finalUrl: response.url });
  assert.equal(browser.sent().length, 1);
  assert.equal(browser.downloads.size, 0);
  await browser.begin({ id: 8, url: response.url, finalUrl: response.url });
  assert.equal(browser.sent().length, 2);
});

test("what a stopped browser left held goes back to Edge", async () => {
  const first = await start();
  first.app.mode = "off";
  await first.begin();
  const held = first.held().map((item) => ({ ...item, at: Date.now() - 120_000 }));
  const again = await start({ storage: { held } });
  again.downloads.set(7, first.downloads.get(7));
  again.chrome.runtime.onStartup.fire();
  await settle();
  assert.ok(again.calls.includes("resume 7"));
  assert.deepEqual(again.held(), []);
});

test("pairing stores the token, unpairing forgets it here and in the app", async () => {
  const browser = await start({ paired: false });
  assert.deepEqual(await browser.send({ type: "pair", code: "no", cookies: true }), { ok: false, error: "The code has 8 letters and digits." });
  assert.equal((await browser.send({ type: "pair", code: "WRONGONE", cookies: true })).ok, false);
  assert.equal((await browser.send({ type: "pair", code: "good code", cookies: false })).ok, true);
  const { state } = await browser.send({ type: "state" });
  assert.equal(state.paired, true);
  assert.equal(state.cookies, false);
  assert.doesNotMatch(JSON.stringify(state), /ibt_/);
  assert.equal((await browser.send({ type: "check" })).ok, true);
  await browser.send({ type: "unpair" });
  assert.equal((await browser.send({ type: "state" })).state.paired, false);
  assert.ok(browser.app.requests.some(({ where }) => where === "/api/pair/self"));
});

test("the report's log holds no address, file name or secret", async () => {
  const browser = await start();
  await browser.begin();
  const log = browser.store.log.join("\n");
  assert.match(log, /download event: \.zip application\/zip, in_progress/);
  assert.match(log, /sent to Inbound, Edge's copy removed/);
  assert.doesNotMatch(log, /example|token|big|secret|ibt_/);
});

test("a browser without some of the events still answers the pages", async () => {
  const browser = await start({ missing: [["downloads", "onCreated"], ["webRequest", "onHeadersReceived"], ["tabs", "onRemoved"], ["runtime", "onStartup"]] });
  assert.equal((await browser.send({ type: "state" })).ok, true);
});
