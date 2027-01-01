import type { State } from "./messages.ts";
import { ask, byId, sizeText } from "./page.ts";

const on = byId<HTMLInputElement>("on");
let state: State = { on: true, waiting: [], log: [] };

async function refresh(): Promise<void> {
  const reply = await ask({ type: "state" });
  if (!reply.ok) {
    byId("message").textContent = reply.error;
    return;
  }
  state = reply.state ?? state;
  on.checked = state.on;
  byId("waiting").hidden = state.waiting.length === 0;
  byId("list").replaceChildren(...state.waiting.map((item) => {
    const row = document.createElement("button");
    row.textContent = [item.name, sizeText(item.size)].filter(Boolean).join(" · ");
    row.addEventListener("click", () => void ask({ type: "open", id: item.id }));
    return row;
  }));
}

/** What only the phone can show: which parts of the browser answered. No address, site or file name. */
function report(): string {
  const has = (name: string, there: boolean) => `${name}: ${there ? "yes" : "no"}`;
  return [
    `Inbound Edge test ${chrome.runtime.getManifest().version}`,
    navigator.userAgent,
    has("share list", typeof navigator.share === "function"),
    has("download events", !!chrome.downloads?.onCreated),
    has("pause", !!chrome.downloads?.pause),
    has("responses", !!chrome.webRequest?.onHeadersReceived),
    ...state.log,
  ].join("\n");
}

on.addEventListener("change", () => void ask({ type: "setOn", on: on.checked }));
byId("report").addEventListener("click", async () => {
  await refresh();
  const text = report();
  try {
    await navigator.clipboard.writeText(text);
    byId("message").textContent = "Copied.";
  } catch {
    const box = byId<HTMLTextAreaElement>("text");
    box.hidden = false;
    box.value = text;
    box.select();
    byId("message").textContent = "Copy the text below.";
  }
});
chrome.runtime.onMessage.addListener((note: { type?: string }) => {
  if (note?.type === "changed") void refresh();
});
void refresh();
