// The built extension in a real desktop Chromium, with a local server. Needs extensions/chrome's packages and its
// Playwright Chromium. It shows the download calls and both pages work; Android's share list is stood in for here, and
// Edge on a phone stays a check by hand.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const { chromium } = createRequire(path.join(root, "..", "chrome", "package.json"))("@playwright/test");
const shots = path.join(root, "dist-shots");
await mkdir(shots, { recursive: true });

const body = Buffer.alloc(6 * 1024 * 1024, "inbound");
const hash = (data) => createHash("sha256").update(data).digest("hex");
const server = createServer((request, response) => {
  if (!request.url.startsWith("/file")) {
    response.setHeader("content-type", "text/html");
    return response.end('<a id="a" href="/file/sample.zip?key=abc">File</a>');
  }
  const from = Number(/bytes=(\d+)-/.exec(request.headers.range ?? "")?.[1] ?? 0);
  response.writeHead(from ? 206 : 200, {
    "content-type": "application/zip", "content-length": body.length - from, "accept-ranges": "bytes", etag: '"one"',
    "content-disposition": 'attachment; filename="sample.zip"',
    ...(from ? { "content-range": `bytes ${from}-${body.length - 1}/${body.length}` } : {}),
  });
  let at = from;
  const timer = setInterval(() => {
    response.write(body.subarray(at, at += 256 * 1024));
    if (at >= body.length) { clearInterval(timer); response.end(); }
  }, 100);
  response.on("close", () => clearInterval(timer));
}).listen(0, "127.0.0.1");
await new Promise((resolve) => server.once("listening", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;

const dist = path.join(root, "dist");
const context = await chromium.launchPersistentContext(await mkdtemp(path.join(tmpdir(), "edge-android-")), {
  channel: "chromium", viewport: { width: 412, height: 800 }, acceptDownloads: true,
  args: [`--disable-extensions-except=${dist}`, `--load-extension=${dist}`],
});
try {
  await context.addInitScript(() => {
    Object.defineProperty(navigator, "share", { configurable: true, value: async (data) => {
      if (!navigator.userActivation.isActive) throw new DOMException("needs a tap", "NotAllowedError");
      globalThis.sharedData = data;
    } });
  });
  const worker = context.serviceWorkers()[0] ?? await context.waitForEvent("serviceworker");
  const copies = () => worker.evaluate(() => chrome.downloads.search({}));
  const until = async (what, check) => {
    for (let attempt = 0; attempt < 150; attempt++) {
      if (await check()) return;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    throw new Error(`Timed out: ${what}. ${JSON.stringify(await copies())}`);
  };
  const page = await context.newPage();
  await page.goto(origin);
  const handoff = async () => {
    const opened = context.waitForEvent("page");
    await page.click("#a");
    const tab = await opened;
    await tab.getByText("Edge's own download is paused.").waitFor();
    return tab;
  };

  // Send, then confirm.
  let tab = await handoff();
  assert.deepEqual((await copies()).map((item) => [item.state, item.paused]), [["in_progress", true]]);
  assert.equal(await tab.locator("#name").textContent(), "sample.zip");
  await tab.screenshot({ path: path.join(shots, "1-send.png") });
  await tab.click("#share");
  await tab.getByText("Did Inbound get it?").waitFor();
  assert.deepEqual(await tab.evaluate(() => globalThis.sharedData), { url: `${origin}/file/sample.zip?key=abc` });
  assert.equal((await copies())[0].paused, true);
  await tab.screenshot({ path: path.join(shots, "2-confirm.png") });
  let closed = tab.waitForEvent("close");
  await tab.click("#sent");
  await closed;
  assert.deepEqual(await copies(), []);
  console.log("ok: paused, shared the address alone, removed after the confirmation");

  // Keep it in the browser.
  tab = await handoff();
  closed = tab.waitForEvent("close");
  await tab.click("#keep");
  await closed;
  await until("the kept download to finish", async () => (await copies())[0]?.state === "complete");
  assert.equal(hash(await readFile((await copies())[0].filename)), hash(body));
  console.log("ok: kept in the browser, file whole");

  // Close the page without an answer.
  tab = await handoff();
  await tab.close();
  await until("the download to finish after its page closed", async () => (await copies()).filter((item) => item.state === "complete").length === 2);
  console.log("ok: page closed unused, the browser finished the file");

  // The popup's page and its report.
  const popup = await context.newPage();
  await popup.goto(`chrome-extension://${new URL(worker.url()).host}/popup.html`);
  await popup.locator("#on").waitFor();
  await popup.screenshot({ path: path.join(shots, "3-popup.png") });
  const { log } = await worker.evaluate(() => chrome.storage.local.get("log"));
  assert.doesNotMatch(log.join("\n"), /127\.0|sample|key=/);
  assert.doesNotMatch(log.join("\n"), /no download event|failed/);
  console.log(log.join("\n"));
} finally {
  await context.close();
  server.close();
}
