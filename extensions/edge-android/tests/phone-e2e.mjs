// The whole path: the built extension in desktop Chromium, and the real app in an Android emulator, joined by adb (the
// extension's 127.0.0.1:47631 is the app's, and the app's 127.0.0.1 file server is this one). Edge on a phone stays a check by
// hand. Use: node tests/phone-e2e.mjs <app.apk>, with one emulator running and extensions/chrome's packages installed.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { createServer, request as httpRequest } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";

const apk = process.argv[2];
const root = path.resolve(import.meta.dirname, "..");
const { chromium } = createRequire(path.join(root, "..", "chrome", "package.json"))("@playwright/test");
const shots = path.join(root, "dist-shots");
mkdirSync(shots, { recursive: true });
const APP = "app.inbound.android.edgetest";
const ACTIVITY = `${APP}/app.inbound.android.MainActivity`;
const PHONE = 47631;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const adb = (...args) => execFileSync("adb", args, { encoding: "utf8", timeout: 120_000, maxBuffer: 64 * 1024 * 1024 });
const shell = (command) => adb("shell", command);
const hash = (data) => createHash("sha256").update(data).digest("hex");
const step = (text) => console.log(`ok: ${text}`);

async function until(what, check, seconds = 40) {
  let last;
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(400)) {
    try { last = await check(); if (last) return last; } catch (error) { last = error.message; }
  }
  throw new Error(`Timed out: ${what} (${last})`);
}

// --- the phone's screen ---
function screen() {
  shell("uiautomator dump /sdcard/ui.xml >/dev/null 2>&1");
  return [...shell("cat /sdcard/ui.xml").matchAll(/<node [^>]*>/g)].map(([node]) => {
    const get = (name) => (new RegExp(`\\b${name}="([^"]*)"`).exec(node)?.[1] ?? "").replaceAll("&amp;", "&").replaceAll("&#10;", "\n");
    const [x1, y1, x2, y2] = (/bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/.exec(node) ?? []).slice(1).map(Number);
    return { text: get("text"), label: get("content-desc"), checked: get("checked") === "true", x: (x1 + x2) / 2, y: (y1 + y2) / 2, top: y1, bottom: y2 };
  });
}
const named = (nodes, name) => nodes.find((node) => node.text === name || node.label === name || node.label.startsWith(`${name}.`));
async function tap(name) {
  const node = await until(`"${name}" on the screen`, () => named(screen(), name));
  shell(`input tap ${Math.round(node.x)} ${Math.round(node.y)}`);
  await sleep(700);
}
/** The switch itself: the words beside it do nothing, as in the app's other settings. */
async function flip(name) {
  const node = await until(`the switch "${name}"`, () => screen().find((item) => item.label === name));
  shell(`input tap ${Math.round(node.x)} ${Math.round(node.y)}`);
  await sleep(700);
}
async function scrollTo(name) {
  for (let i = 0; i < 6; i++) {
    const node = named(screen(), name);
    if (node && node.bottom - node.top > 40 && node.bottom < 2200) return node;
    shell("input swipe 500 1500 500 900 300");
    await sleep(500);
  }
  throw new Error(`"${name}" not found`);
}
/** A picture for the artifact, and what it says for the log. */
function shot(name) {
  writeFileSync(path.join(shots, `${name}.png`), execFileSync("adb", ["exec-out", "screencap", "-p"], { maxBuffer: 64 * 1024 * 1024 }));
  const words = screen().filter((node) => node.text || node.label).map((node) => `${node.top}-${node.bottom} ${(node.text || `(${node.label})${node.checked ? " on" : ""}`).replaceAll("\n", " / ")}`);
  console.log(`${name}:\n  ${words.join("\n  ")}`);
}
const phoneHash = (file) => shell(`sha256sum "/sdcard/Download/${file}" 2>/dev/null || true`).split(" ")[0];

// --- the site: one file is only for a signed-in browser ---
const body = Buffer.alloc(9 * 1024 * 1024 + 17, "inbound edge ");
const seenByServer = [];
const server = createServer((request, response) => {
  const { pathname } = new URL(request.url, "http://x");
  if (pathname === "/") {
    response.setHeader("set-cookie", "session=topsecretcookie; Path=/; HttpOnly");
    response.setHeader("content-type", "text/html");
    return response.end(["private.zip", "second.zip", "third.zip", "slow.zip"].map((name) => `<p><a id="${name.split(".")[0]}" href="/get/${name}?key=linksecret">${name}</a></p>`).join(""));
  }
  const name = pathname.split("/").pop();
  seenByServer.push({ name, agent: request.headers["user-agent"] ?? "", cookie: request.headers.cookie ?? "", phone: request.socket.localPort });
  if (!/session=topsecretcookie/.test(request.headers.cookie ?? "")) { response.statusCode = 403; return response.end("sign in first"); }
  const range = /bytes=(\d+)-(\d*)/.exec(request.headers.range ?? "");
  const from = Number(range?.[1] ?? 0), to = range?.[2] ? Number(range[2]) : body.length - 1;
  response.writeHead(range ? 206 : 200, {
    "content-type": "application/zip", "content-length": to - from + 1, "accept-ranges": "bytes", etag: '"one"',
    "content-disposition": `attachment; filename="${name}"`, ...(range ? { "content-range": `bytes ${from}-${to}/${body.length}` } : {}),
  });
  let at = from;
  const timer = setInterval(() => {
    response.write(body.subarray(at, Math.min(to + 1, at + 128 * 1024)));
    at += 128 * 1024;
    if (at > to) { clearInterval(timer); response.end(); }
  }, name === "slow.zip" ? 250 : 40);
  response.on("close", () => clearInterval(timer));
}).listen(0, "127.0.0.1");
await new Promise((resolve) => server.once("listening", resolve));
const port = server.address().port;
const origin = `http://127.0.0.1:${port}`;

function raw(headers, method = "POST", where = "/api/ipc", text = "{}") {
  return new Promise((resolve, reject) => {
    const request = httpRequest({ host: "127.0.0.1", port: PHONE, path: where, method, headers: { "content-length": Buffer.byteLength(text), ...headers } }, (response) => {
      response.resume();
      response.on("end", () => resolve(response.statusCode));
    });
    request.on("error", reject);
    request.end(text);
  });
}

const dist = path.join(root, "dist");
let context;
try {
  adb("logcat", "-c");
  adb("install", "-r", "-g", apk);
  adb("forward", `tcp:${PHONE}`, `tcp:${PHONE}`);
  adb("reverse", `tcp:${port}`, `tcp:${port}`);
  shell("rm -f /sdcard/Download/private*.zip /sdcard/Download/second*.zip /sdcard/Download/third*.zip /sdcard/Download/slow*.zip");
  shell(`am start -W -n ${ACTIVITY}`);
  await until("the first screen", () => named(screen(), "Set up Inbound") || named(screen(), "Settings"), 60);
  if (named(screen(), "Set up Inbound")) { await tap(named(screen(), "Start downloading") ? "Start downloading" : screen().filter((node) => node.text && node.text !== "Connect to another Inbound").at(-1).text); }
  await assert.rejects(raw({}), "nothing listens before it is turned on");
  step("off until it is turned on");

  await tap("Settings");
  await scrollTo("Catching links");
  await tap("Catching links");
  await scrollTo("Pair Edge");
  shot("phone-1-off");
  await tap("Pair Edge");
  const code = await until("the pairing code", () => screen().map((node) => node.text).find((text) => /^[A-Z2-9]{4} [A-Z2-9]{4}$/.test(text)));
  shot("phone-2-code");

  context = await chromium.launchPersistentContext(mkdtempSync(path.join(tmpdir(), "edge-android-")), {
    channel: "chromium", viewport: { width: 412, height: 800 }, acceptDownloads: true,
    args: [`--disable-extensions-except=${dist}`, `--load-extension=${dist}`],
  });
  const worker = context.serviceWorkers()[0] ?? await context.waitForEvent("serviceworker");
  const id = new URL(worker.url()).host;
  const copies = () => worker.evaluate(() => chrome.downloads.search({}));
  const log = async () => (await worker.evaluate(() => chrome.storage.local.get("log"))).log ?? [];

  const popup = await context.newPage();
  await popup.goto(`chrome-extension://${id}/popup.html`);
  await popup.locator("#code").waitFor();
  await popup.screenshot({ path: path.join(shots, "edge-1-pair.png") });
  await popup.fill("#code", "WRONGCDE");
  await popup.click("#pairForm button");
  await popup.getByText("That code is wrong").waitFor();
  await popup.fill("#code", code.toLowerCase());
  await popup.click("#pairForm button");
  await popup.getByText("Inbound is listening.").waitFor();
  await popup.screenshot({ path: path.join(shots, "edge-2-paired.png") });
  await until("the app to say it is paired", () => screen().some((node) => /^Paired with Edge on Android/.test(node.text)));
  await sleep(4000); // its message goes away
  shot("phone-3-paired");
  step("paired with the code from the app, a wrong code refused");

  const local = { host: `127.0.0.1:${PHONE}` };
  for (const [what, headers] of [["a web page", { ...local, origin: "https://evil.example" }], ["no origin", local], ["another name", { host: "evil.example", origin: `chrome-extension://${id}` }]])
    assert.equal(await raw(headers), 403, what);
  assert.equal(await raw({ ...local, origin: `chrome-extension://${id}` }), 401, "no token");
  assert.equal(await raw({ ...local, origin: `chrome-extension://${id}`, authorization: "Bearer ibt_wrong" }), 401, "a wrong token");
  // A page in the same browser: its fetch must not get through either.
  const page = await context.newPage();
  await page.goto(origin);
  assert.equal(await page.evaluate((address) => fetch(address, { method: "POST", body: "{}" }).then((response) => response.status, () => "blocked"), `http://127.0.0.1:${PHONE}/api/ipc`), "blocked");
  step("web pages and callers without the token are refused");

  // The app is hidden, as it is while someone uses Edge.
  shell("input keyevent KEYCODE_HOME");
  await sleep(1500);
  const before = context.pages().length;
  await page.click("#private");
  await until("the file on the phone", () => phoneHash("private.zip") === hash(body), 90);
  await until("the browser's copy to be gone", async () => (await copies()).length === 0);
  assert.equal(context.pages().length, before, "no page opened");
  step("one tap on the link: downloaded by the hidden app with the sign-in, whole, and the browser's copy is gone");

  await page.click("#slow");
  await sleep(6000);
  shell("cmd statusbar expand-notifications");
  await sleep(1500);
  shot("phone-4-downloading");
  shell("cmd statusbar collapse");
  await until("the slow file", () => phoneHash("slow.zip") === hash(body), 90);
  await sleep(2500);
  shell("cmd statusbar expand-notifications");
  await sleep(1500);
  shot("phone-5-waiting");
  shell("cmd statusbar collapse");

  // Inbound is not running: the browser's copy waits on a page, and goes over once the app is opened by its link.
  shell(`am force-stop ${APP}`);
  const opened = context.waitForEvent("page");
  await page.click("#second");
  const waiting = await opened;
  await waiting.getByText("Edge's own download is paused until you choose.").waitFor();
  await waiting.screenshot({ path: path.join(shots, "edge-3-not-running.png") });
  assert.equal(await waiting.locator("#openApp").getAttribute("href"), "intent://open#Intent;scheme=inbound;end");
  const closed = waiting.waitForEvent("close", { timeout: 60_000 });
  // What the browser makes of that link on Android.
  shell("am start -W -a android.intent.action.VIEW -c android.intent.category.BROWSABLE -d inbound://open");
  await closed;
  await until("the second file", () => phoneHash("second.zip") === hash(body), 90);
  assert.deepEqual(await copies(), []);
  step("with Inbound closed: opening it by the link is enough, the download follows by itself");

  // Turned off in the app: the browser keeps the download when asked to.
  await tap("Settings");
  await scrollTo("Catching links");
  await tap("Catching links");
  await scrollTo("Pair Edge");
  await flip("Take downloads from Edge");
  await until("the listener to stop", () => raw(local).then(() => false, () => true));
  const again = context.waitForEvent("page");
  await page.click("#third");
  const keep = await again;
  await keep.locator("#keep").click();
  await until("the browser to finish it", async () => (await copies())[0]?.state === "complete");
  assert.equal(phoneHash("third.zip"), "");
  step("turned off: nothing listens, and the browser finishes the download itself");

  const lines = (await log()).join("\n");
  const phoneLog = adb("logcat", "-d", "-s", "Inbound:*", "InboundUpdates:*");
  for (const secret of ["topsecretcookie", "linksecret", "ibt_", code.replace(" ", "")]) {
    assert.ok(!lines.includes(secret), `the extension's log holds ${secret}`);
    assert.ok(!phoneLog.includes(secret), `the app's log holds ${secret}`);
  }
  assert.doesNotMatch(lines, /no download event|failed/);
  assert.doesNotMatch(adb("logcat", "-d", "-b", "crash"), new RegExp(APP.replaceAll(".", "\\.")));
  step("no address, sign-in, token or code in either log, and no crash");
  console.log(lines);
} catch (error) {
  try { shot("phone-failed"); console.log(screen().map((node) => node.text || node.label).filter(Boolean).join(" | ")); } catch { /* no screen */ }
  try { console.log(adb("logcat", "-d", "-s", "Inbound:*", "AndroidRuntime:E").split("\n").slice(-120).join("\n")); } catch { /* no log */ }
  throw error;
} finally {
  await context?.close();
  server.close();
}
