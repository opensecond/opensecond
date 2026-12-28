import type { BrowserInfo, BrowserSession, BrowserTab } from "@opensecond/api-types";
import type { ClientLiveEvent } from "@opensecond/client-kernel";

/** Wire value reported in `BrowserInfo.control` when the workspace owner drives the browser. */
export const BROWSER_OWNER_CONTROL = "owner";

/** Wire value reported in `BrowserSession.mode` when this device holds interactive control. */
export const BROWSER_CONTROL_MODE = "control";

/** Wire value reported in `BrowserSession.mode` when this device is viewing read-only. */
export const BROWSER_VIEW_MODE = "view";

/** Semantic display tone for the live Browser status badge. */
export type BrowserSessionTone = "waiting" | "you" | "agent" | "idle";

/** Text and semantic tone descriptor for displaying Browser control status. */
export interface BrowserStatusDisplay {
  readonly text: string;
  readonly tone: BrowserSessionTone;
}

/** Returns `true` when this device holds owner control (or control has not yet been claimed by a specific device). */
export function isBrowserControlledByDevice(info: Pick<BrowserInfo, "control" | "device">, device: string | null): boolean {
  return info.control === BROWSER_OWNER_CONTROL && (info.device === null || info.device === undefined || info.device === device);
}

/** Returns `true` when the assistant handed control to the owner and no device has claimed it yet. */
export function isBrowserHandoffUnclaimed(info: Pick<BrowserInfo, "control" | "device">): boolean {
  return info.control === BROWSER_OWNER_CONTROL && info.device === "";
}

/** Returns `true` when the browser is paused waiting on the owner on this device. */
export function isBrowserWaitingOnOwner(info: Pick<BrowserInfo, "control" | "device" | "handoff">, device: string | null): boolean {
  return isBrowserHandoffUnclaimed(info) || (isBrowserControlledByDevice(info, device) && Boolean(info.handoff));
}

/** Returns `true` when the session advertises a non-empty live-view stream URL. */
export function isBrowserSessionAvailable(session: Pick<BrowserSession, "url"> | null | undefined): boolean {
  return Boolean(session?.url && session.url.trim().length > 0);
}

/** Returns `true` when the session has an available URL and interactive control mode. */
export function isBrowserSessionInteractive(session: Pick<BrowserSession, "mode" | "url"> | null | undefined): boolean {
  return isBrowserSessionAvailable(session) && session?.mode === BROWSER_CONTROL_MODE;
}

/** Formats the current live-view session access level into a concise label. */
export function formatBrowserSessionMode(session: Pick<BrowserSession, "mode" | "url"> | null | undefined): string {
  if (!isBrowserSessionAvailable(session)) return "Unavailable";
  if (session?.mode === BROWSER_CONTROL_MODE) return "Interactive control";
  if (session?.mode === BROWSER_VIEW_MODE) return "View only";
  const trimmed = session?.mode.trim() ?? "";
  return trimmed.length > 0 ? trimmed : "View only";
}

/** Computes the status pill label and tone for the remote browser relative to `device`. */
export function formatBrowserStatus(
  info: Pick<BrowserInfo, "control" | "device" | "driver" | "handoff">,
  device: string | null,
): BrowserStatusDisplay {
  if (isBrowserWaitingOnOwner(info, device)) {
    return { text: "Paused · waiting on you", tone: "waiting" };
  }
  if (info.control === BROWSER_OWNER_CONTROL) {
    return {
      text: isBrowserControlledByDevice(info, device) ? "You're driving" : "Driving on your other device",
      tone: "you",
    };
  }
  if (!info.driver) {
    return { text: "Watching", tone: "idle" };
  }
  const text = info.driver === "OpenSecond" ? "OpenSecond is driving" : `${info.driver} is driving`;
  return { text, tone: "agent" };
}

/** Returns the currently active tab from `BrowserInfo`, if reported. */
export function getActiveBrowserTab(info: Pick<BrowserInfo, "tabs">): BrowserTab | undefined {
  return info.tabs?.find((tab) => tab.active);
}

/** Extracts a concise site hostname or page title label for the active tab. */
export function extractBrowserSiteLabel(info: Pick<BrowserInfo, "tabs" | "url">): string {
  const tab = getActiveBrowserTab(info);
  const url = tab?.url ?? info.url ?? "";
  if (url === "" || url === "about:blank") return "New tab";
  const match = /^https?:\/\/([^/?#:]+)/.exec(url);
  if (match?.[1]) {
    return match[1].replace(/^www\./, "");
  }
  return tab?.title || url;
}

/** Extracts a non-empty trimmed `device` string from a live Browser event payload when present. */
export function extractBrowserEventDevice(event: ClientLiveEvent): string | undefined {
  const payload = event.payload;
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
    return undefined;
  }
  const device = (payload as Record<string, unknown>).device;
  if (typeof device !== "string") {
    return undefined;
  }
  const trimmed = device.trim();
  return trimmed.length > 0 ? trimmed : undefined;
}
