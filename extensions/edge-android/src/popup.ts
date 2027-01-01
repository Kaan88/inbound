import type { State } from "./messages.ts";
import { PHONE_ADDRESS } from "./phone.ts";
import { ask, byId, sizeText } from "./page.ts";

const on = byId<HTMLInputElement>("on");
const cookies = byId<HTMLInputElement>("cookies");
const pairCookies = byId<HTMLInputElement>("pairCookies");
const code = byId<HTMLInputElement>("code");
let state: State | undefined;

function message(text: string): void {
  byId("message").textContent = text;
}

async function refresh(): Promise<void> {
  const reply = await ask({ type: "state" });
  if (!reply.ok) return message(reply.error);
  state = reply.state;
  if (!state) return;
  byId("unpaired").hidden = state.paired;
  byId("paired").hidden = !state.paired;
  on.checked = state.on;
  cookies.checked = state.cookies;
  byId("problem").textContent = state.problem && `Last download stayed in Edge: ${state.problem}`;
  byId("waiting").hidden = state.waiting.length === 0;
  byId("list").replaceChildren(...state.waiting.map((item) => {
    const row = document.createElement("button");
    row.textContent = [item.name, sizeText(item.size)].filter(Boolean).join(" · ");
    row.addEventListener("click", () => void ask({ type: "open", id: item.id }));
    return row;
  }));
}

async function check(): Promise<void> {
  const reply = await ask({ type: "check" });
  byId("status").textContent = reply.ok ? "Inbound is listening." : reply.error;
  // Paired here but no longer there: the code can be entered right away.
  if (!reply.ok && /Pair it again/.test(reply.error)) byId("unpaired").hidden = false;
}

byId("pairForm").addEventListener("submit", async (event) => {
  event.preventDefault();
  message("Pairing…");
  const reply = await ask({ type: "pair", code: code.value, cookies: pairCookies.checked });
  if (!reply.ok) return message(reply.error);
  code.value = "";
  message("Paired. Downloads now go to Inbound.");
  await refresh();
  await check();
});
byId("unpair").addEventListener("click", async () => {
  await ask({ type: "unpair" });
  message("");
  await refresh();
});
on.addEventListener("change", () => void ask({ type: "set", on: on.checked }));
cookies.addEventListener("change", () => void ask({ type: "set", cookies: cookies.checked }));

/** What only the phone can show: which parts of the browser answered. No address, site, file name or token. */
function report(reached: string): string {
  const has = (name: string, there: boolean) => `${name}: ${there ? "yes" : "no"}`;
  return [
    `Inbound Edge test ${chrome.runtime.getManifest().version}`,
    navigator.userAgent,
    has("paired", state?.paired === true),
    `Inbound (${PHONE_ADDRESS}): ${reached}`,
    has("download events", !!chrome.downloads?.onCreated),
    has("pause", !!chrome.downloads?.pause),
    has("cookies", !!chrome.cookies?.getAll),
    has("responses", !!chrome.webRequest?.onHeadersReceived),
    ...(state?.log ?? []),
  ].join("\n");
}

byId("report").addEventListener("click", async () => {
  const reply = await ask({ type: "check" });
  await refresh();
  const text = report(reply.ok ? "answers" : reply.error);
  try {
    await navigator.clipboard.writeText(text);
    message("Copied.");
  } catch {
    const box = byId<HTMLTextAreaElement>("text");
    box.hidden = false;
    box.value = text;
    box.select();
    message("Copy the text below.");
  }
});

void refresh().then(() => { if (state?.paired) void check(); });
