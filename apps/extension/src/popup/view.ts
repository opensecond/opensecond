// The popup's words and its one primary action for a status: pure, so the tests can read them.

import { clock } from "../pause";
import type { Status } from "../status";

/** What a popup button asks the worker for. */
export type Action = "pause" | "share" | "handback";

/** The popup's state, in the order it is decided. */
export type Mode = "handoff" | "paused" | "offline" | "driving" | "idle";

/** The hero: the halo's look, the state, what is going on, and the actions under it. */
export interface Hero {
  mode: Mode;
  /** The halo around the eclipse: breathing while it works, dim while it can't, the focal colour when it needs you. */
  halo: "" | "live" | "dim" | "focal";
  title: string;
  sub: string;
  /** The one full-width action. */
  primary: { action: Action; text: string; icon: string; tone: "pri" | "cta" };
  /** The quiet link under it, if any. */
  secondary: { action: Action; text: string } | null;
  /** The settings sheet's compact line. */
  mini: [string, string];
}

const PAUSE = "Pause for 10 minutes";
const SHARE = "Share this tab";

/** "1 tab", "3 tabs". */
export function count(n: number, one: string, many: string = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** What the popup shows for a paired profile. */
export function hero(s: Status): Hero {
  if (s.handoff !== null) {
    return {
      mode: "handoff",
      halo: "focal",
      title: "Your turn",
      sub: s.handoff,
      primary: { action: "handback", text: "Hand back to OpenSecond", icon: "i-hand", tone: "cta" },
      secondary: { action: "pause", text: PAUSE },
      mini: ["Your turn", s.handoff],
    };
  }
  if (s.paused !== null) {
    return {
      mode: "paused",
      halo: "dim",
      title: `Paused until ${pauseEnds(s)}`,
      sub: `It let go of every tab (${s.paused.why}). It comes back by itself, or as soon as you hand back.`,
      primary: { action: "handback", text: "Hand back now", icon: "i-hand", tone: "pri" },
      secondary: null,
      mini: ["Paused", `Back at ${pauseEnds(s)}`],
    };
  }
  if (!s.connected) {
    return {
      mode: "offline",
      halo: "dim",
      title: s.error ? "Offline" : "Connecting…",
      sub: s.error || "Reaching your OpenSecond server.",
      primary: { action: "share", text: SHARE, icon: "i-share", tone: "pri" },
      secondary: { action: "pause", text: PAUSE },
      mini: [s.error ? "Offline" : "Connecting…", "Not connected to your server"],
    };
  }
  if (s.driving) {
    const now = s.steps[0]?.text;
    const tabs = `${count(s.tabs.length, "tab")} in its group`;
    return {
      mode: "driving",
      halo: "live",
      title: "Driving",
      sub: now ? `${tabs} · ${now}` : `${tabs}. ${driving(s)}`,
      primary: { action: "pause", text: PAUSE, icon: "i-pause", tone: "pri" },
      secondary: { action: "share", text: SHARE },
      mini: ["Driving", count(s.tabs.length, "tab")],
    };
  }
  return {
    mode: "idle",
    halo: "",
    title: "Ready",
    sub: driving(s),
    primary: { action: "share", text: SHARE, icon: "i-share", tone: "pri" },
    secondary: { action: "pause", text: PAUSE },
    mini: ["Ready", s.tabs.length ? count(s.tabs.length, "tab") : "No tabs yet"],
  };
}

/** The top line: the profile's name and its server's host, or that it isn't paired. */
export function who(s: Status): string {
  if (!s.paired) return "Not paired";
  const name = s.label || s.name || "This profile";
  const host = hostname(s.server);
  return host ? `${name} · ${host}` : name;
}

/** A server address's host name, or "" when it has none. */
export function hostname(server: string | null): string {
  if (!server) return "";
  try {
    return new URL(server).hostname;
  } catch {
    return "";
  }
}

/** The tab group drawer's count. */
export function tabCount(s: Status): string {
  if (s.paused !== null && s.tabs.length === 0) return "Released";
  return s.tabs.length ? count(s.tabs.length, "tab") : "Empty";
}

/** The activity drawer's count. */
export function stepCount(s: Status): string {
  return s.steps.length ? count(s.steps.length, "step") : "None yet";
}

/** The line under the settings: the profile, the link and the version. */
export function headline(s: Status): string {
  if (!s.paired) return "Not paired yet";
  const name = s.label || s.name || "this profile";
  return `Paired as “${name}” · ${s.connected ? "connected" : "not connected"} · v${s.version}`;
}

/** What OpenSecond is doing here, while not paused. */
export function driving(s: Status): string {
  return s.driving ? "OpenSecond is driving in this Chrome now." : "OpenSecond may work in this Chrome whenever it needs to.";
}

/** When the pause ends, as a time of day. */
export function pauseEnds(s: Status): string {
  return s.paused ? clock(s.paused.until) : "";
}

/** The built-in blocked sites, said once. */
export function builtIn(s: Status): string {
  return `Always blocked: ${s.defaults.join(", ")}, and chrome:// pages.`;
}

/** The owner's blocked sites with `site` added (trimmed, once), or as they were when it is empty or already there. */
export function withSite(blocked: readonly string[], site: string): string[] {
  const added = site.trim().toLowerCase();
  if (!added || blocked.some((b) => b.toLowerCase() === added)) return [...blocked];
  return [...blocked, added];
}

/** The owner's blocked sites without `site`. */
export function withoutSite(blocked: readonly string[], site: string): string[] {
  return blocked.filter((b) => b !== site);
}

/** The letter a tab's row starts with: its site's first letter. */
export function initial(title: string, url: string): string {
  const host = hostname(url).replace(/^www\./, "");
  return (host || title || "?").charAt(0).toUpperCase();
}
