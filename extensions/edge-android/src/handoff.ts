// The page a caught download opens: one tap shares its link, then one tap says whether Inbound has it.

import type { CopyState, Waiting } from "./messages.ts";
import { ask, byId, sizeText } from "./page.ts";

const id = new URLSearchParams(location.search).get("id") ?? "";
const share = byId<HTMLButtonElement>("share");
const sent = byId<HTMLButtonElement>("sent");
const keep = byId<HTMLButtonElement>("keep");
const copy = byId<HTMLButtonElement>("copy");

const COPY_TEXT: Record<CopyState, string> = {
  paused: "Edge's own download is paused.",
  running: "Edge is downloading it too. It could not be paused.",
  complete: "Edge already finished its own copy.",
  stopped: "Edge's own download has stopped.",
  none: "Edge may be downloading it too. This test can't see or stop that copy.",
};

let item: Waiting | null = null;
/** The share list was opened at least once, so "Did Inbound get it?" makes sense. */
let tried = false;

function message(text: string): void {
  byId("message").textContent = text;
}

function render(): void {
  byId("gone").hidden = item !== null;
  byId("main").hidden = item === null;
  if (!item) return;
  byId("name").textContent = item.name;
  byId("detail").textContent = [new URL(item.url).hostname, sizeText(item.size)].filter(Boolean).join(" · ");
  byId("edge").textContent = COPY_TEXT[item.copy];
  const asked = tried || item.shared;
  byId("title").textContent = asked ? "Did Inbound get it?" : "Send to Inbound";
  byId("steps").hidden = asked;
  sent.hidden = !asked;
  const unfinished = item.copy === "paused" || item.copy === "running" || item.copy === "stopped";
  sent.textContent = unfinished ? "Yes, remove Edge's copy" : "Yes, close";
  share.textContent = asked ? "Send again" : "Send to Inbound";
  share.classList.toggle("primary", !asked);
  // With nothing to resume, the other button only closes the page.
  keep.textContent = item.copy === "paused" || item.copy === "stopped" ? "Download in Edge instead" : "Leave it to Edge";
}

async function refresh(): Promise<void> {
  const reply = await ask({ type: "get", id });
  if (!reply.ok) return message(reply.error);
  item = reply.item ?? null;
  render();
}

share.addEventListener("click", async () => {
  if (!item) return;
  message("");
  if (typeof navigator.share !== "function") {
    void ask({ type: "log", text: "share list: not offered to this page" });
    copy.hidden = false;
    return message("Edge offers no share list here. Copy the link and add it in Inbound.");
  }
  try {
    // The address alone: the app then takes it as it is, and no cookie goes with it.
    await navigator.share({ url: item.url });
    item.shared = true;
    void ask({ type: "log", text: "share list: an app was picked" });
    await ask({ type: "shared", id });
  } catch (error) {
    const name = error instanceof DOMException ? error.name : String(error);
    void ask({ type: "log", text: `share list: ${name}` });
    if (name !== "AbortError") {
      copy.hidden = false;
      message(`The share list did not open (${name}). Copy the link and add it in Inbound.`);
    }
  }
  tried = true;
  await refresh();
});

copy.addEventListener("click", async () => {
  if (!item) return;
  try {
    await navigator.clipboard.writeText(item.url);
    message("Link copied. In Inbound, tap + and paste it.");
    tried = true;
    render();
  } catch {
    message(item.url);
  }
});

for (const [button, type] of [[sent, "sent"], [keep, "keep"]] as const) {
  button.addEventListener("click", async () => {
    const reply = await ask({ type, id });
    // The service worker closes this page when it worked.
    if (!reply.ok) message(reply.error);
  });
}

chrome.runtime.onMessage.addListener((note: { type?: string }) => {
  if (note?.type === "changed") void refresh();
});
void refresh();
