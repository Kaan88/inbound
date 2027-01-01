// The hand-off page against a stand-in page and service worker: what is shared, and what it says at each step.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

const dist = path.resolve(import.meta.dirname, "..", "dist");
const ids = [...(await readFile(path.join(dist, "handoff.html"), "utf8")).matchAll(/\bid="([^"]+)"/g)].map((match) => match[1]);
const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
let runs = 0;

async function open(copy, share) {
  const elements = Object.fromEntries(ids.map((id) => [id, {
    hidden: false, textContent: "", classes: new Set(), listeners: [],
    classList: { toggle(name, on) { on ? elements[id].classes.add(name) : elements[id].classes.delete(name); } },
    addEventListener(_, listener) { this.listeners.push(listener); },
  }]));
  const sent = [], shared = [];
  const item = { id: "1", url: "https://files.example/a.zip?key=1", name: "a.zip", size: 2048, shared: false, copy };
  globalThis.document = { getElementById: (id) => elements[id] ?? null };
  globalThis.location = { search: "?id=1" };
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: {
    ...(share ? { share: (data) => { shared.push(data); return share(); } } : {}),
    clipboard: { writeText: async (text) => { shared.push(text); } },
  } });
  globalThis.chrome = { runtime: {
    onMessage: { addListener() {} },
    sendMessage: async (request) => {
      sent.push(request.type);
      if (request.type === "shared") item.shared = true;
      return request.type === "get" ? { ok: true, item: { ...item } } : { ok: true };
    },
  } };
  await import(`${pathToFileURL(path.join(dist, "handoff.js")).href}?run=${++runs}`);
  await settle();
  return { elements, sent, shared, tap: async (id) => { elements[id].listeners.forEach((listener) => listener()); await settle(); } };
}

test("one tap shares the address alone, then the page asks whether Inbound got it", async () => {
  const page = await open("paused", async () => undefined);
  assert.equal(page.elements.edge.textContent, "Edge's own download is paused.");
  assert.equal(page.elements.detail.textContent, "files.example · 2.0 KB");
  assert.equal(page.elements.sent.hidden, true);
  await page.tap("share");
  assert.deepEqual(page.shared, [{ url: "https://files.example/a.zip?key=1" }]);
  assert.ok(page.sent.includes("shared"));
  assert.equal(page.elements.title.textContent, "Did Inbound get it?");
  assert.equal(page.elements.sent.textContent, "Yes, remove Edge's copy");
  await page.tap("sent");
  assert.equal(page.sent.at(-1), "sent");
});

test("a closed share list is not taken as sent, but the answer stays possible", async () => {
  const page = await open("paused", async () => { throw new DOMException("closed", "AbortError"); });
  await page.tap("share");
  assert.ok(!page.sent.includes("shared"));
  assert.equal(page.elements.sent.hidden, false);
  await page.tap("keep");
  assert.equal(page.sent.at(-1), "keep");
});

test("without a share list the link can be copied", async () => {
  const page = await open("running", undefined);
  assert.equal(page.elements.keep.textContent, "Leave it to Edge");
  await page.tap("share");
  assert.equal(page.elements.copy.hidden, false);
  await page.tap("copy");
  assert.deepEqual(page.shared, ["https://files.example/a.zip?key=1"]);
});
