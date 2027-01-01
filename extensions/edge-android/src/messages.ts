// What the extension's pages and its service worker say to each other.

/** What Edge is doing with its own copy. "none": Edge has no copy, or this build could not find it. */
export type CopyState = "paused" | "running" | "complete" | "stopped" | "none";

export interface Waiting {
  id: string;
  url: string;
  name: string;
  size: number;
  /** The share list reported that an app was picked. It can't say which one, or whether the app took the link. */
  shared: boolean;
  copy: CopyState;
}

export type Request =
  | { type: "get"; id: string }
  | { type: "shared"; id: string }
  /** The user says Inbound has it: drop Edge's copy. */
  | { type: "sent"; id: string }
  /** Download it in Edge after all. */
  | { type: "keep"; id: string }
  | { type: "open"; id: string }
  | { type: "state" }
  | { type: "setOn"; on: boolean }
  | { type: "log"; text: string };

export interface State { on: boolean; waiting: Waiting[]; log: string[] }
export type Reply = { ok: true; item?: Waiting | null; state?: State } | { ok: false; error: string };
