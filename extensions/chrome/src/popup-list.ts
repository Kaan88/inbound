// The popup's download rows (EXT.R8 §3.1): one list, 56 px rows of constant height (name and size, status line, a
// reserved bar slot), at most two buttons in a fixed column, and group rows "This PC" / "<server> (server)" when a
// server is paired. Rows are keyed by place and job id and updated in place, never rebuilt, so a focused button
// keeps its focus across the 1 s poll. Words and numbers are the web UI's (webui/src/lib/format.ts), which are the
// desktop list's.

import { bytes, duration, speed, statusText, tone } from "../../../webui/src/lib/format";
import type { Job } from "../../../webui/src/lib/types";
import { fileIcon, icon } from "./ui/icon";
import { actionsFor, groupLabel, latestJobs, opensFile, POPUP_JOB_LIMIT, showsDragButton, showsFolderButton, waitsInApp, type JobAction, type JobSummary, type RowAction } from "./job-list";

export interface PopupListView {
  /** A server is paired and this PC is used too: rows come in two groups. */
  paired: boolean;
  serverName: string;
  /** Whether each place answered the last jobs query. */
  groupsOk: Partial<Record<"local" | "server", boolean>>;
  /** EXT.R14: downloads that finished since the popup was last opened, newest first: they come first in the list. */
  finishedFirst?: readonly string[];
  /** EXT.R16: finished downloads the user cleared from this list ("Clear finished"); they are not drawn or counted. */
  hiddenIds?: ReadonlySet<string>;
}

/** The words of the divider above the downloads that finished since the popup was last opened (EXT.R16). */
export const FINISHED_DIVIDER = "Finished just now";

/** EXT.R16: the jobs without the cleared finished ones. */
export function withoutCleared(jobs: readonly JobSummary[], hiddenIds: ReadonlySet<string> | undefined): JobSummary[] {
  if (!hiddenIds || hiddenIds.size === 0) return [...jobs];
  return jobs.filter((job) => !(job.state === "completed" && hiddenIds.has(job.id)));
}

/** The rows with the just-finished downloads first (newest finish first); the rest keep their order. */
export function finishedOnTop(jobs: readonly JobSummary[], finishedFirst: readonly string[] | undefined): JobSummary[] {
  if (!finishedFirst || finishedFirst.length === 0) return [...jobs];
  const rank = new Map(finishedFirst.map((id, index) => [id, index] as const));
  const first = jobs.filter((job) => rank.has(job.id)).sort((a, b) => rank.get(a.id)! - rank.get(b.id)!);
  return [...first, ...jobs.filter((job) => !rank.has(job.id))];
}

export interface PopupListHandlers {
  onAction: (job: JobSummary, action: JobAction) => void;
  onOpen: (job: JobSummary) => void;
  /** EXT.R11: the folder button (Explorer with the file selected). */
  onReveal?: (job: JobSummary) => void;
  /** Issue #68: the Drag button (a tile over the row in the app, to drag the file from); the row and the click go along. */
  onDrag?: (job: JobSummary, row?: HTMLElement, pointer?: MouseEvent) => void;
  /** EXT.R11: the row's menu, from a right-click (at the pointer) or the Menu key / Shift+F10 (under the row). */
  onMenu?: (job: JobSummary, row: HTMLElement, at?: { x: number; y: number }) => void;
}

/** Issue #68: the Drag button's words. */
export const DRAG_LABEL = "Drag file";

/** The folder button's words (GitHub #4). */
export const REVEAL_LABEL = "Open containing folder";

/** The words of a row's "open" button: a download that waits for the user in the app. */
export const OPEN_IN_APP_LABEL = "Open in app";
/** The detail of such a row, after its status. */
export const WAITS_IN_APP_NOTE = "Waiting for you in the app";
/** The same detail for a paired server's row: the choice is made in the server's own page. */
export const WAITS_ON_SERVER_NOTE = "Waiting for you on the server";

const ACTION_LABELS: Record<RowAction, string> = {
  start: "Start", pause: "Stop", resume: "Resume", retry: "Retry", remove: "Delete", open: OPEN_IN_APP_LABEL,
};
const ACTION_ICONS: Record<RowAction, string> = { start: "play", pause: "pause", resume: "play", retry: "retry", remove: "trash", open: "monitor" };
const ACTION_TINTS: Record<RowAction, string> = {
  start: "tint-start", pause: "tint-pause", resume: "tint-start", retry: "tint-info", remove: "tint-danger", open: "tint-neutral",
};

/** Seconds left for a download, from the Host's estimate (a TimeSpan text, ISO 8601, seconds or ticks) or its rate. */
export function parseEtaSeconds(job: JobSummary): number | null {
  const value = job.estimatedRemaining;
  if (typeof value === "number" && Number.isFinite(value) && value > 0) {
    // Ticks are far larger than any plausible second count.
    return value > 1_000_000_000 ? value / 10_000_000 : value;
  }

  if (typeof value === "string" && value.trim().length > 0) {
    const text = value.trim();
    const iso = /^P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?)?$/i.exec(text);
    if (iso) {
      const total = Number(iso[1] ?? 0) * 86_400 + Number(iso[2] ?? 0) * 3_600 + Number(iso[3] ?? 0) * 60 + Number(iso[4] ?? 0);
      return total > 0 ? total : null;
    }

    // "hh:mm:ss" or "d.hh:mm:ss.fffffff".
    const span = /^(?:(\d+)\.)?(\d+):(\d+):(\d+)(?:\.\d+)?$/.exec(text);
    if (span) {
      const total = Number(span[1] ?? 0) * 86_400 + Number(span[2]) * 3_600 + Number(span[3]) * 60 + Number(span[4]);
      return total > 0 ? total : null;
    }
  }

  const rate = job.bytesPerSecond ?? 0;
  if (rate > 0 && typeof job.totalBytes === "number" && job.totalBytes > job.receivedBytes) {
    return (job.totalBytes - job.receivedBytes) / rate;
  }
  return null;
}

function isActive(state: string): boolean {
  return state === "connecting" || state === "downloading" || state === "retrying" || state === "verifying";
}

/** The row's words: the status (with percent), and the detail after it (rate and time left, or the failure). */
export function rowText(job: JobSummary): { status: string; detail: string; size: string; tone: string } {
  const status = statusText(job as unknown as Job);
  const parts: string[] = [];
  if (isActive(job.state)) {
    const rate = speed(job.bytesPerSecond);
    if (rate) parts.push(rate);
    const left = duration(parseEtaSeconds(job));
    if (left) parts.push(left);
  } else if (waitsInApp(job)) {
    parts.push(job.target === "server" ? WAITS_ON_SERVER_NOTE : WAITS_IN_APP_NOTE);
  } else if (job.failure?.message && job.state !== "cancelled") {
    // The state already says "Cancelled"; only real errors add detail.
    parts.push(job.failure.message);
  }
  const size = typeof job.totalBytes === "number" && job.totalBytes > 0 ? bytes(job.totalBytes) : "";
  return { status, detail: parts.join(" · "), size, tone: tone(job.state) };
}

/** The bar: a fraction for a download or a pause with a known size; "moving" while downloading an unknown size. */
export function rowBar(job: JobSummary): number | "moving" | null {
  const known = typeof job.totalBytes === "number" && job.totalBytes > 0;
  if (job.state === "downloading" && !known) return "moving";
  if ((job.state === "downloading" || job.state === "paused") && known) {
    const fraction = typeof job.progress === "number" ? job.progress : job.receivedBytes / job.totalBytes!;
    return Math.max(0, Math.min(1, fraction));
  }
  return null;
}

interface RowParts {
  item: HTMLLIElement;
  glyph: HTMLSpanElement;
  name: HTMLSpanElement;
  size: HTMLSpanElement;
  status: HTMLSpanElement;
  detail: HTMLSpanElement;
  bar: HTMLSpanElement;
  fill: HTMLSpanElement;
  actions: HTMLDivElement;
  job: JobSummary;
  signature: string;
  glyphFor: string;
}

const rowsByList = new WeakMap<HTMLElement, Map<string, RowParts | HTMLLIElement>>();

function keyOf(job: JobSummary): string {
  return `${job.target ?? "local"}:${job.id}`;
}

/** EXT.R11: how long after the Menu key or a pointer press the browser's own contextmenu event belongs to it. */
const KEYBOARD_MENU_GRACE_MS = 800;
/** EXT.R18: how long after a click's open the second click of a double-click still belongs to that open. */
const CLICK_OPENS_MS = 800;
let keyboardMenuUntil = 0;
let pointerDownAt = 0;
let swallowInstalled = false;

/**
 * The Menu key's contextmenu can arrive after the row menu has taken focus, on the menu itself: the browser's menu
 * would open over ours. One listener for the page drops it.
 */
function swallowKeyboardContextMenu(): void {
  if (swallowInstalled) return;
  swallowInstalled = true;
  document.addEventListener("contextmenu", (event) => {
    if (Date.now() < keyboardMenuUntil) event.preventDefault();
  }, true);
}

function createRow(handlers: PopupListHandlers): RowParts {
  swallowKeyboardContextMenu();
  const item = document.createElement("li");
  item.className = "job";
  item.tabIndex = 0;
  const glyph = document.createElement("span");
  glyph.className = "file-glyph";
  glyph.setAttribute("aria-hidden", "true");
  const main = document.createElement("div");
  main.className = "job-main";
  const line1 = document.createElement("div");
  line1.className = "job-line1";
  const name = document.createElement("span");
  name.className = "job-name";
  const size = document.createElement("span");
  size.className = "job-size tabular";
  line1.append(name, size);
  const line2 = document.createElement("div");
  line2.className = "job-line2";
  const status = document.createElement("span");
  status.className = "job-status";
  const detail = document.createElement("span");
  detail.className = "job-detail tabular";
  line2.append(status, detail);
  const bar = document.createElement("span");
  bar.className = "progress job-bar";
  const fill = document.createElement("span");
  bar.append(fill);
  main.append(line1, line2, bar);
  const actions = document.createElement("div");
  actions.className = "job-actions";
  item.append(glyph, main, actions);
  const parts: RowParts = { item, glyph, name, size, status, detail, bar, fill, actions, job: {} as JobSummary, signature: "", glyphFor: "" };
  // EXT.R18 (owner, 2026-11-23): a finished download opens with one click, as Edge's downloads panel does; a row whose
  // file cannot be opened keeps the double-click (the app). A click on one of the row's own buttons does neither.
  let openedAt = 0;
  const onControl = (event: Event): boolean => !!(event.target as Element).closest?.("button");
  item.addEventListener("click", (event) => {
    if (onControl(event) || !opensFile(parts.job)) return;
    // The second click of a double-click opens nothing again.
    if (Date.now() - openedAt < CLICK_OPENS_MS) return;
    openedAt = Date.now();
    handlers.onOpen(parts.job);
  });
  item.addEventListener("dblclick", (event) => {
    if (onControl(event)) return;
    // The click above already opened the file: the second click of a double-click opens nothing again.
    if (opensFile(parts.job) && Date.now() - openedAt < CLICK_OPENS_MS) return;
    handlers.onOpen(parts.job);
  });
  item.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && event.target === item) handlers.onOpen(parts.job);
    else if (handlers.onMenu && (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey))) {
      event.preventDefault();
      // The browser still sends its own contextmenu for this key, after the menu has taken focus: it is swallowed.
      keyboardMenuUntil = Date.now() + KEYBOARD_MENU_GRACE_MS;
      handlers.onMenu(parts.job, item);
    }
  });
  item.addEventListener("pointerdown", () => { pointerDownAt = Date.now(); });
  item.addEventListener("contextmenu", (event) => {
    if (!handlers.onMenu) return;
    event.preventDefault();
    if (Date.now() < keyboardMenuUntil) return;
    // No pointer press just before: the Menu key or Shift+F10 without a keydown here, so under the row like it.
    if (Date.now() - pointerDownAt > KEYBOARD_MENU_GRACE_MS) {
      handlers.onMenu(parts.job, item);
      return;
    }
    handlers.onMenu(parts.job, item, { x: event.clientX, y: event.clientY });
  });
  return parts;
}

function updateRow(parts: RowParts, job: JobSummary, handlers: PopupListHandlers): void {
  parts.job = job;
  const name = job.fileName || job.id;
  const text = rowText(job);
  if (parts.glyphFor !== name) {
    parts.glyph.replaceChildren(fileIcon(name, 16));
    parts.glyphFor = name;
  }
  parts.name.textContent = name;
  parts.name.title = name;
  parts.size.textContent = text.size;
  parts.status.textContent = text.status;
  parts.status.className = `job-status tone-${text.tone}`;
  // A no-break space: a flex item drops its leading space.
  parts.detail.textContent = text.detail ? (job.state === "failed" ? ` · ${text.detail}` : text.detail) : "";
  parts.detail.title = text.detail;
  parts.detail.classList.toggle("job-detail-end", isActive(job.state));
  parts.item.setAttribute("aria-label", [name, text.status, text.size].filter(Boolean).join(", "));

  const bar = rowBar(job);
  parts.bar.classList.toggle("slot-empty", bar === null);
  parts.bar.classList.toggle("indeterminate", bar === "moving");
  parts.fill.style.width = typeof bar === "number" ? `${(bar * 100).toFixed(1)}%` : "";

  const actions = actionsFor(job);
  const folder = showsFolderButton(job) && !!handlers.onReveal;
  const drag = folder && showsDragButton(job) && !!handlers.onDrag;
  const signature = (folder ? "reveal," : "") + (drag ? "drag," : "") + actions.join(",") + `|${name}`;
  if (signature !== parts.signature) {
    parts.signature = signature;
    const buttons = actions.map((action) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = `btn-icon ${ACTION_TINTS[action]}`;
      button.dataset.action = action;
      button.title = ACTION_LABELS[action];
      button.setAttribute("aria-label", `${ACTION_LABELS[action]} ${name}`);
      button.append(icon(ACTION_ICONS[action], 16));
      // Open in app is the row's own open (the app's window), not a command to the download.
      button.addEventListener("click", () => action === "open" ? handlers.onOpen(parts.job) : handlers.onAction(parts.job, action));
      return button;
    });
    if (folder) {
      // Left of Delete: a finished download has no other button, so the row keeps two at most.
      const reveal = document.createElement("button");
      reveal.type = "button";
      reveal.className = "btn-icon tint-neutral";
      reveal.dataset.action = "reveal";
      reveal.title = REVEAL_LABEL;
      reveal.setAttribute("aria-label", `${REVEAL_LABEL} of ${name}`);
      reveal.append(icon("folder", 16));
      reveal.addEventListener("click", () => handlers.onReveal?.(parts.job));
      buttons.splice(Math.max(0, buttons.length - 1), 0, reveal);
      if (drag) {
        // Issue #68: next to the folder button. The popup can't drag the file itself, so the app shows a tile to drag from.
        const dragButton = document.createElement("button");
        dragButton.type = "button";
        dragButton.className = "btn-icon tint-neutral";
        dragButton.dataset.action = "drag";
        dragButton.title = DRAG_LABEL;
        dragButton.setAttribute("aria-label", `${DRAG_LABEL} ${name}`);
        dragButton.append(icon("move", 16));
        dragButton.addEventListener("click", (event) => handlers.onDrag?.(parts.job, parts.item, event));
        buttons.splice(buttons.indexOf(reveal), 0, dragButton);
      }
    }
    parts.actions.replaceChildren(...buttons);
  }
}

function groupRow(rows: Map<string, RowParts | HTMLLIElement>, key: string, text: string, className: string): HTMLLIElement {
  let row = rows.get(key) as HTMLLIElement | undefined;
  if (!row) {
    row = document.createElement("li");
    row.className = className;
    row.setAttribute("role", "presentation");
    rows.set(key, row);
  }
  row.textContent = text;
  return row;
}

/**
 * Draws the rows into the list, reusing the ones already there. Returns how many downloads are shown. The newest
 * of each place come first (20 each); with a server paired, this PC's group comes first, then the server's.
 */
export function renderPopupRows(list: HTMLElement, jobs: readonly JobSummary[], view: PopupListView, handlers: PopupListHandlers): number {
  let rows = rowsByList.get(list);
  if (!rows) { rows = new Map(); rowsByList.set(list, rows); }
  const wanted: HTMLLIElement[] = [];
  let shown = 0;
  const addJobs = (group: readonly JobSummary[]) => {
    const ordered = finishedOnTop(latestJobs(withoutCleared(group, view.hiddenIds), POPUP_JOB_LIMIT), view.finishedFirst);
    const recent = new Set(view.finishedFirst ?? []);
    const recentCount = ordered.filter((job) => recent.has(job.id)).length;
    const place = group[0]?.target ?? "local";
    if (recentCount > 0) wanted.push(groupRow(rows!, `finished:${place}`, FINISHED_DIVIDER, "group-row finished-divider"));
    ordered.forEach((job, index) => {
      if (recentCount > 0 && index === recentCount) wanted.push(groupRow(rows!, `after:${place}`, "Earlier", "group-row finished-divider"));
      const key = keyOf(job);
      let parts = rows!.get(key) as RowParts | undefined;
      if (!parts || !(parts as RowParts).item) {
        parts = createRow(handlers);
        rows!.set(key, parts);
      }
      updateRow(parts, job, handlers);
      wanted.push(parts.item);
      shown++;
    });
  };

  if (view.paired) {
    for (const target of ["local", "server"] as const) {
      const group = jobs.filter((job) => (job.target ?? "local") === target);
      wanted.push(groupRow(rows, `group:${target}`, groupLabel(target, view.serverName), "group-row"));
      if (view.groupsOk[target] === false) {
        wanted.push(groupRow(rows, `note:${target}`, "Not answering", "group-note"));
      } else if (group.length === 0) {
        wanted.push(groupRow(rows, `note:${target}`, "No downloads", "group-note"));
      }
      addJobs(group);
    }
  } else {
    addJobs(jobs);
  }

  // Put the rows in order, moving only what is out of place, so a focused row stays where it is.
  const keep = new Set(wanted);
  for (const child of Array.from(list.children)) {
    if (!keep.has(child as HTMLLIElement)) child.remove();
  }
  wanted.forEach((row, index) => {
    if (list.children[index] !== row) list.insertBefore(row, list.children[index] ?? null);
  });
  for (const [key, value] of rows) {
    const node = (value as RowParts).item ?? (value as HTMLLIElement);
    if (!keep.has(node)) rows.delete(key);
  }
  return shown;
}
