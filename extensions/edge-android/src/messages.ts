// What the extension's pages and its service worker say to each other, and what goes to the app.

/** The part of the app's handoff.request this build fills in (docs/ipc-protocol.md). */
export interface HandoffPayload {
  requestId: string;
  extensionId: string;
  url: string;
  finalUrl?: string;
  pageUrl?: string;
  referrer?: string;
  userAgent: string;
  suggestedFileName?: string;
  mimeType?: string;
  totalBytes?: number;
  startMode: "startNow";
  isAutoIntercept: true;
  headers: Record<string, string>;
}

/** What Edge is doing with its own copy. "none": Edge has no copy, or this build could not find it. */
export type CopyState = "paused" | "running" | "complete" | "stopped" | "none";

/** A download held because Inbound did not answer. */
export interface Waiting { id: string; url: string; name: string; size: number; copy: CopyState }

export type Request =
  /** Tries the app again for a held download; item null means it is settled. */
  | { type: "try"; id: string }
  /** The link went to the app another way (the share list): drop Edge's copy. */
  | { type: "sent"; id: string }
  /** Download it in Edge after all. */
  | { type: "keep"; id: string }
  | { type: "open"; id: string }
  | { type: "state" }
  | { type: "pair"; code: string; cookies: boolean }
  | { type: "unpair" }
  | { type: "check" }
  | { type: "set"; on?: boolean; cookies?: boolean }
  | { type: "log"; text: string };

export interface State { paired: boolean; on: boolean; cookies: boolean; problem: string; waiting: Waiting[]; log: string[] }
export type Reply = { ok: true; item?: Waiting | null; state?: State } | { ok: false; error: string };
