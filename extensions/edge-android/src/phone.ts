// The Inbound app on this phone: its listener on 127.0.0.1 (src/DownloadManager.Mobile/BrowserLink in the app's tree).
// Before a link or a cookie is sent, the app proves that it is the paired one: another app could take the port while
// Inbound is not running, and it would otherwise be handed the token and the sign-in.

import type { HandoffPayload } from "./messages.ts";

export const PHONE_ADDRESS = "http://127.0.0.1:47631";

export interface Pairing { token: string; pairedAt: number }

/** Nothing answers, or not the paired app: Inbound has to be opened (or its listening turned on). */
export class PhoneAway extends Error {}
/** The app is there but no longer knows this browser. */
export class PhoneUnpaired extends Error {}

export type FetchLike = typeof fetch;

async function call(fetchImpl: FetchLike, method: string, path: string, body: unknown, timeoutMs: number, token?: string): Promise<{ status: number; body: any }> {
  const response = await fetchImpl(PHONE_ADDRESS + path, {
    method,
    headers: { ...(body === undefined ? {} : { "Content-Type": "application/json" }), ...(token ? { Authorization: `Bearer ${token}` } : {}) },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    signal: AbortSignal.timeout(timeoutMs),
    credentials: "omit",
    cache: "no-store",
    redirect: "error",
  });
  const text = await response.text();
  let parsed: any;
  try { parsed = text ? JSON.parse(text) : undefined; } catch { parsed = undefined; }
  return { status: response.status, body: parsed };
}

const hex = (data: ArrayBuffer) => [...new Uint8Array(data)].map((byte) => byte.toString(16).padStart(2, "0")).join("");

/** What the app must answer to this nonce: an HMAC keyed with the token's SHA-256, as the app computes it. */
export async function proofFor(token: string, origin: string, nonce: string): Promise<string> {
  const text = new TextEncoder();
  const key = await crypto.subtle.importKey("raw", await crypto.subtle.digest("SHA-256", text.encode(token)), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return hex(await crypto.subtle.sign("HMAC", key, text.encode(`inbound-phone\n${origin}\n${nonce}`)));
}

/** The code as shown in Inbound, without spaces and dashes; null when it can't be one. */
export function cleanCode(input: string): string | null {
  const code = input.replace(/[\s-]+/g, "").toUpperCase();
  return /^[A-Z0-9]{8}$/.test(code) ? code : null;
}

export async function pair(input: string, fetchImpl: FetchLike = fetch): Promise<Pairing> {
  const code = cleanCode(input);
  if (!code) throw new Error("The code has 8 letters and digits.");
  let answer: { status: number; body: any };
  try {
    answer = await call(fetchImpl, "POST", "/api/pair", { code, name: "Edge on Android" }, 10_000);
  } catch {
    throw new Error("Inbound isn't answering. Turn on Take downloads from Edge in Inbound first.");
  }
  if (answer.status !== 200 || typeof answer.body?.token !== "string" || !answer.body.token.startsWith("ibt_"))
    throw new Error(typeof answer.body?.error === "string" ? answer.body.error : "Another app answered instead of Inbound.");
  return { token: answer.body.token, pairedAt: Date.now() };
}

/** Throws unless the paired app itself answers. Nothing secret is sent. */
export async function greet(pairing: Pairing, origin: string, fetchImpl: FetchLike = fetch, timeoutMs = 2000): Promise<void> {
  const nonce = hex(crypto.getRandomValues(new Uint8Array(32)).buffer);
  let answer: { status: number; body: any };
  try { answer = await call(fetchImpl, "POST", "/api/hello", { nonce }, timeoutMs); }
  catch { throw new PhoneAway("Inbound isn't answering."); }
  // An impostor can say this too. It only costs the pairing's use for this download: the token stays, and is never sent.
  if (answer.status === 401) throw new PhoneUnpaired("Inbound no longer knows this browser. Pair it again.");
  if (answer.status !== 200 || answer.body?.proof !== await proofFor(pairing.token, origin, nonce)) throw new PhoneAway("Something other than Inbound answered.");
}

/** Resolves once the app has stored the download. A refusal throws with the app's reason. */
export async function send(pairing: Pairing, payload: HandoffPayload, fetchImpl: FetchLike = fetch): Promise<void> {
  const answer = await call(fetchImpl, "POST", "/api/ipc", { v: 1, type: "handoff.request", id: crypto.randomUUID(), payload }, 30_000, pairing.token);
  if (answer.status === 401) throw new PhoneUnpaired("Inbound no longer knows this browser. Pair it again.");
  const ack = answer.body?.type === "handoff.ack" ? answer.body.payload : undefined;
  if (ack?.accepted !== true) throw new Error(typeof ack?.error === "string" && ack.error ? ack.error : `Inbound did not take it (HTTP ${answer.status}).`);
}

/** Also ends the pairing in the app, when it answers. */
export async function unpair(pairing: Pairing, origin: string, fetchImpl: FetchLike = fetch): Promise<void> {
  try {
    await greet(pairing, origin, fetchImpl);
    await call(fetchImpl, "DELETE", "/api/pair/self", undefined, 4000, pairing.token);
  } catch { /* not there: forgetting the token here is enough to stop sending */ }
}
