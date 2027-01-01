// Shown when Inbound did not answer: one tap opens it, and the download goes over as soon as it listens. The service worker
// closes this page once the download is settled.

import type { CopyState, Waiting } from "./messages.ts";
import { ask, byId, sizeText } from "./page.ts";

const AGAIN_MS = 1500;
const id = new URLSearchParams(location.search).get("id") ?? "";
const share = byId<HTMLButtonElement>("share");
const sent = byId<HTMLButtonElement>("sent");

const COPY_TEXT: Record<CopyState, string> = {
  paused: "Edge's own download is paused until you choose.",
  running: "Edge is downloading it too. It could not be paused.",
  complete: "Edge already finished its own copy.",
  stopped: "Edge's own download has stopped.",
  none: "Edge may be downloading it too. It can't be stopped from here.",
};

let item: Waiting | null | undefined;
let opened = false;

function message(text: string): void {
  byId("message").textContent = text;
}

function render(): void {
  byId("gone").hidden = item !== null;
  byId("main").hidden = !item;
  if (!item) return;
  byId("name").textContent = item.name;
  byId("detail").textContent = [new URL(item.url).hostname, sizeText(item.size)].filter(Boolean).join(" · ");
  byId("edge").textContent = COPY_TEXT[item.copy];
  byId("help").hidden = !opened;
}

async function again(): Promise<void> {
  const reply = await ask({ type: "try", id });
  if (reply.ok) {
    item = reply.item ?? null;
    render();
    if (item === null) return;
  }
  setTimeout(() => void again(), AGAIN_MS);
}

byId("openApp").addEventListener("click", () => {
  void ask({ type: "log", text: "Open Inbound tapped" });
  opened = true;
  render();
});

share.addEventListener("click", async () => {
  if (!item) return;
  try {
    // The address alone: no cookie goes through the share list.
    await navigator.share({ url: item.url });
    void ask({ type: "log", text: "share list: an app was picked" });
  } catch (error) {
    const name = error instanceof DOMException ? error.name : "not offered";
    void ask({ type: "log", text: `share list: ${name}` });
    if (name !== "AbortError") return message("Edge offers no share list here.");
  }
  sent.hidden = false;
});

for (const [name, type] of [["sent", "sent"], ["keep", "keep"]] as const) {
  byId(name).addEventListener("click", async () => {
    const reply = await ask({ type, id });
    if (!reply.ok) message(reply.error);
  });
}

void again();
