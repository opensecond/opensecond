/**
 * Every setting, described once, as the desktop's list describes it (`apps/desktop/src/features/settings/`): its id,
 * title, one line (fixed, or worked out from how things stand), its group and where in it, the other words people call it
 * by, whether it is for every day or technical, and where opening it goes. Settings' search and its suggestions both read
 * this list. The ids and groups are checked against `apps/fixtures/settings-entries.json`, which the desktop's are
 * checked against too, so the two lists can't drift.
 */

import type { BusySendMode } from "@/api";
import type { IconName } from "@/ui";

/** Desktop-aligned top-level Settings sections shown on the Settings home screen. */
export const SETTINGS_SECTIONS = ["General", "Runtime", "Safety & Memory", "System"] as const;

export type SettingsSectionId = (typeof SETTINGS_SECTIONS)[number];

/** Settings' groups, in the order expected by Settings tests. Account shows only in builds with the opensecond.ai account. */
export const groups = ["ember", "appearance", "devices", "extensions", "connections", "sharing", "privacy", "advanced", "account"] as const;

export type GroupId = (typeof groups)[number];

/** Which Desktop-aligned Settings section each group belongs to. */
export const settingsSectionOf: Record<GroupId, SettingsSectionId> = {
  ember: "General",
  appearance: "General",
  devices: "Runtime",
  extensions: "Runtime",
  connections: "Runtime",
  account: "Runtime",
  privacy: "Safety & Memory",
  sharing: "Safety & Memory",
  advanced: "System",
};

/** Each group's name, as its section row and its screen's title say it. */
export const groupName: Record<GroupId, string> = {
  ember: "Assistant",
  appearance: "Appearance",
  devices: "Devices",
  extensions: "Extensions",
  connections: "Connections",
  sharing: "Sharing",
  privacy: "Privacy",
  advanced: "System",
  account: "Account",
};

/** Each group's icon, on its row. */
export const groupIcon: Record<GroupId, IconName> = {
  ember: "flame-outline",
  appearance: "sunny-outline",
  devices: "phone-portrait-outline",
  extensions: "cube-outline",
  connections: "git-network-outline",
  sharing: "people-outline",
  privacy: "shield-outline",
  advanced: "options-outline",
  account: "person-circle-outline",
};

/** How the things Settings speaks of stand now: what the live lines, the suggestions and the status lines read. */
export interface Now {
  onDuty: boolean;
  /** Your own name for Ember; undefined while it is "Ember". */
  emberName?: string;
  /** Whether it is at work on something now. */
  working: boolean;
  /** How many background jobs it is running. */
  jobs: number;
  /** What the agent thinks with (`DeepSeek · key ending 0000`), once read. */
  provider?: string;
  /** Summary of configured failover pools, once read. */
  pools?: string;
  /** The model every room answers with unless it has its own (`Claude Opus 5.5 · personal`), once read. */
  model?: string;
  /** How many facts it keeps about you, once read. */
  facts?: number;
  /** How many lessons it is trying out, waiting on you. */
  lessons: number;
  /** Whether the app shows dark now. */
  dark: boolean;
  /** The appearance chosen. */
  appearance: "system" | "light" | "dark";
  /** How many devices are signed in, when the server says. */
  devices?: number;
  /** Whether a device other than this phone is signed in. */
  otherDevices: boolean;
  signedIn: boolean;
  /** The tool servers that can't connect. */
  failingTools: string[];
  /** The data sources that need a look. */
  sourcesToFix: string[];
  /** How many data sources are working. */
  sourcesOn: number;
  /** How many official extensions are currently enabled, when loaded. */
  pluginsEnabled?: number;
  /** Total official extensions available on the server, when loaded. */
  pluginsTotal?: number;
  /** Whether this build has the opensecond.ai account. */
  hasAccount: boolean;
  /** Whether the rooms list shows the agents' rooms (this device's choice). */
  showAgents: boolean;
  /** Where the agents' rooms sit in the rooms list: after the paused fold, or before it. */
  agentsPlace: "below" | "above";
  /** A session's screen shows every step, thinking, timers and tokens (this device's choice). */
  sessionDetails: boolean;
  /** What sending a message does while a room is working (`queue` vs `interrupt`). */
  busySendMode: BusySendMode;
  /** Whether chat rooms show the conversation context window occupancy pill. */
  showContextIndicator: boolean;
}

/** Nothing known yet. */
export const nothingKnown: Now = {
  onDuty: false,
  working: false,
  jobs: 0,
  lessons: 0,
  dark: false,
  appearance: "system",
  otherDevices: false,
  signedIn: false,
  failingTools: [],
  sourcesToFix: [],
  sourcesOn: 0,
  hasAccount: false,
  showAgents: true,
  agentsPlace: "below",
  sessionDetails: false,
  busySendMode: "queue",
  showContextIndicator: true,
};

/** A setting on its group's screen to open at once: Your ember's name, or Privacy's Built-in AI section. */
export type SettingsFocus = "ember-name" | "builtin-ai";

/** Where opening a setting goes: its group's screen, or a screen of its own. */
export type Destination =
  | { group: GroupId; focus?: SettingsFocus }
  | {
      screen:
        "Credentials" | "EmberModel" | "Agents" | "Providers" | "FailoverHistory" | "AboutYou" | "Machines" | "Account" | "Notifications";
    };

export interface Entry {
  /** Its id: the desktop's list uses the same. */
  id: string;
  title: string;
  line: string | ((now: Now) => string);
  group: GroupId;
  /** Where in its group, after the group's name, if not at its top. */
  place?: string;
  /** Other words people use for it. */
  synonyms: readonly string[];
  technical?: boolean;
  to: Destination;
  icon: IconName;
}

/** Its line now. */
export function lineOf(entry: Entry, now: Now): string {
  return typeof entry.line === "string" ? entry.line : entry.line(now);
}

/** Where it lives, as a result says it: `Connections › Tools`. */
export function pathOf(entry: Entry): string {
  return entry.place ? `${groupName[entry.group]} › ${entry.place}` : groupName[entry.group];
}

/** The appearance chosen, in a word: `Light`, `Dark`, `As your phone is`. */
export function appearanceWord(now: Now): string {
  return now.appearance === "light" ? "Light" : now.appearance === "dark" ? "Dark" : "As your phone is";
}

const counted = (count: number, one: string) => `${count} ${one}${count === 1 ? "" : "s"}`;

/** Every setting, in the order a tie in search keeps (the desktop's order). */
export const entries: readonly Entry[] = [
  {
    id: "on-duty",
    title: "On duty",
    line: (now) => (now.onDuty ? "On duty · works on its own" : "Off duty · still answers when you message it"),
    group: "ember",
    synonyms: ["pause", "resume", "off duty", "stop", "sleep", "wake", "status", "connection"],
    to: { group: "ember" },
    icon: "power-outline",
  },
  {
    id: "ember-name",
    title: "Name",
    line: (now) => (now.emberName ? `Called ${now.emberName} · rename it` : "Give your assistant a name of your own"),
    group: "ember",
    synonyms: ["name", "rename", "call it", "nickname", "what to call", "assistant name", "change name"],
    // Its group's card, its name open to type a new one.
    to: { group: "ember", focus: "ember-name" },
    icon: "pencil-outline",
  },
  {
    id: "busy-send-mode",
    title: "Sending while working",
    line: (now) => (now.busySendMode === "interrupt" ? "Interrupt and send right away" : "Queue behind the current reply"),
    group: "ember",
    synonyms: ["queue", "interrupt", "busy", "send", "while working", "steer"],
    to: { group: "ember" },
    icon: "chatbubbles-outline",
  },
  {
    id: "context-indicator",
    title: "Context usage indicator",
    line: (now) => (now.showContextIndicator ? "Shown in channels" : "Hidden in channels"),
    group: "ember",
    synonyms: ["context", "tokens", "window", "context usage", "indicator", "meter", "ring", "compaction"],
    to: { group: "ember" },
    icon: "speedometer-outline",
  },
  {
    id: "thinks-with",
    title: "What your assistant thinks with",
    line: (now) => now.provider ?? "Claude, OpenAI, DeepSeek, OpenRouter, Ollama…",
    group: "ember",
    place: "What it thinks with",
    synonyms: ["model", "provider", "api key", "key", "llm", "claude", "openai", "deepseek", "openrouter", "ollama"],
    to: { screen: "Credentials" },
    icon: "key-outline",
  },
  {
    id: "ember-model",
    title: "Assistant's model",
    line: (now) => now.model ?? "Claude or Gemini, for every channel; a channel can have its own",
    group: "ember",
    place: "What it thinks with",
    synonyms: ["model", "opus", "sonnet", "neon", "room model", "per room", "switch model", "default model", "answers with"],
    to: { screen: "EmberModel" },
    icon: "sparkles-outline",
  },
  {
    id: "providers",
    title: "Providers",
    line: "Every agent runtime on each device: its version, sign-in, colour and whether it may be picked",
    group: "ember",
    place: "What it thinks with",
    synonyms: ["instances", "claude", "gemini", "acp", "agy", "enable", "disable", "accent", "badge", "failover", "version"],
    to: { screen: "Providers" },
    icon: "hardware-chip-outline",
  },
  {
    id: "pools",
    title: "Failover pools",
    line: (now) => now.pools ?? "Ordered failover across accounts, transcript relinking, and history",
    group: "ember",
    place: "What it thinks with",
    synonyms: ["failover", "pool", "pools", "quota", "limits", "usage", "cooldown", "relink", "rotation", "history", "model"],
    to: { screen: "Providers" },
    icon: "swap-horizontal-outline",
  },
  {
    id: "about-you",
    title: "What your assistant knows about you",
    line: (now) => (now.facts === undefined ? "Fix or forget any of it" : `${counted(now.facts, "thing")} · fix or forget any`),
    group: "ember",
    place: "What it knows",
    synonyms: ["memory", "forget", "facts", "remember", "about me", "fix a fact", "edit"],
    to: { screen: "AboutYou" },
    icon: "book-outline",
  },
  {
    id: "lessons",
    title: "Learning from you",
    line: (now) => (now.lessons === 0 ? "Lessons from your corrections: keep or drop each" : `${counted(now.lessons, "lesson")} to review`),
    group: "ember",
    place: "What it knows",
    synonyms: ["trial", "corrections", "keep", "drop", "trying out"],
    to: { screen: "AboutYou" },
    icon: "school-outline",
  },
  {
    id: "agents",
    title: "Agents",
    line: "Personas, approvers, approval policies and trusted requesters",
    group: "ember",
    synonyms: ["personas", "approvers", "policies", "trusted requesters", "delegation", "external approvers"],
    to: { screen: "Agents" },
    icon: "people-outline",
  },
  {
    id: "ember-look",
    title: "Look",
    line: "Your assistant's theme, picked by how it looks",
    group: "ember",
    synonyms: ["theme", "colour", "color", "look", "style", "dark", "tint"],
    to: { group: "ember" },
    icon: "color-palette-outline",
  },
  {
    id: "models",
    title: "Technical details",
    line: "The model and threads' fast model",
    group: "ember",
    synonyms: ["fast model", "side room", "session"],
    technical: true,
    to: { group: "ember" },
    icon: "hardware-chip-outline",
  },
  {
    id: "appearance-mode",
    title: "Dark appearance",
    line: "Light · Dark · As your phone is",
    group: "appearance",
    synonyms: ["theme", "dark mode", "light", "light mode", "night", "system", "mode"],
    to: { group: "appearance" },
    icon: "moon-outline",
  },
  {
    id: "colour",
    title: "Colour",
    line: "Linear, Raycast, Arc, Obsidian and more, in light and dark",
    group: "appearance",
    synonyms: [
      "color",
      "accent",
      "preset",
      "linear",
      "raycast",
      "arc",
      "obsidian",
      "nord",
      "emerald",
      "paper",
      "theme",
      "density",
      "corners",
      "font",
      "typography",
      "contrast",
      "chat layout",
      "bubbles",
    ],
    to: { group: "appearance" },
    icon: "color-palette-outline",
  },
  {
    id: "custom-colour",
    title: "Custom colour",
    line: "Your own accent colour, with a preview",
    group: "appearance",
    place: "Colour",
    synonyms: ["hex", "color", "accent", "preview"],
    technical: true,
    to: { group: "appearance" },
    icon: "eyedrop-outline",
  },
  {
    id: "show-agents",
    title: "Show agents",
    line: (now) => (now.showAgents ? "Your agents, in the channels list" : "Hidden · open them from here"),
    group: "appearance",
    place: "Channels list",
    synonyms: ["hide agents", "hide", "agents", "agent rooms", "sidebar", "rooms list", "channels list"],
    to: { group: "appearance" },
    icon: "people-circle-outline",
  },
  {
    id: "agents-place",
    title: "Where agents sit",
    line: (now) => (now.agentsPlace === "below" ? "Below channels, after paused ones" : "Before paused channels"),
    group: "appearance",
    place: "Channels list",
    synonyms: ["agents below rooms", "agents above rooms", "below", "above", "move agents", "order", "sidebar order", "agents"],
    to: { group: "appearance" },
    icon: "swap-vertical-outline",
  },
  {
    id: "session-details",
    title: "Session details",
    line: (now) => (now.sessionDetails ? "Every step, thinking, timers and tokens" : "Calm: the agent's words, its work folded"),
    group: "appearance",
    place: "Sessions",
    synonyms: ["technical details", "show details", "tool calls", "thinking", "tokens", "verbose", "session view", "steps"],
    to: { group: "appearance" },
    icon: "code-slash-outline",
  },
  {
    id: "devices",
    title: "Devices",
    line: (now) =>
      now.devices === undefined ? "Each device, when it was last seen, Sign out" : `${now.devices} can reach Ember · sign one out`,
    group: "devices",
    synonyms: ["phone", "computer", "sign out", "signed in", "iphone", "android", "mac", "home"],
    to: { group: "devices" },
    icon: "phone-portrait-outline",
  },
  {
    id: "pair",
    title: "Add a phone or computer",
    line: "One code (and QR), works once for 10 minutes",
    group: "devices",
    synonyms: ["pair", "qr", "code", "link", "new device", "pair another", "add a hut", "add a computer", "add a machine", "add a device"],
    to: { group: "devices" },
    icon: "qr-code-outline",
  },
  {
    id: "sign-in-here",
    title: "Sign this phone in",
    line: "It pairs with a code from a signed-in device, from the sign-in screen",
    group: "devices",
    synonyms: ["pairing code", "pairing link", "pair this computer", "log in"],
    to: { group: "devices" },
    icon: "log-in-outline",
  },
  {
    id: "machines",
    title: "Devices & Home",
    line: "Your Home computer and other devices: online or asleep, how much each account has used",
    group: "devices",
    place: "Devices your assistant works on",
    synonyms: [
      "huts",
      "machines",
      "computers",
      "home",
      "add a hut",
      "add a device",
      "runner",
      "helpers",
      "accounts",
      "cpu",
      "gpu",
      "memory",
    ],
    to: { screen: "Machines" },
    icon: "hardware-chip-outline",
  },
  {
    id: "extensions",
    title: "Extensions",
    line: (now) =>
      now.pluginsEnabled !== undefined && now.pluginsTotal !== undefined
        ? `${now.pluginsEnabled} of ${now.pluginsTotal} enabled`
        : "Enable or disable built-in extensions like Tasks, Calendar, Diary, and Focus",
    group: "extensions",
    synonyms: [
      "extensions",
      "plugins",
      "modules",
      "tasks",
      "calendar",
      "diary",
      "notes",
      "health",
      "briefings",
      "routines",
      "browser",
      "voice",
      "calls",
      "enable",
      "disable",
    ],
    to: { group: "extensions" },
    icon: "cube-outline",
  },
  {
    id: "sources",
    title: "Data sources",
    line: "Gmail, Slack, Chrome… each does only what it says",
    group: "connections",
    synonyms: ["gmail", "slack", "mail", "email", "connect", "unlink", "reconnect", "connections"],
    to: { group: "connections" },
    icon: "git-network-outline",
  },
  {
    id: "chrome",
    title: "Chrome profiles",
    line: "OpenSecond reads and clicks only in its own tab group",
    group: "connections",
    place: "Chrome",
    synonyms: ["chrome", "browser", "profile", "tab group", "pair a profile"],
    to: { group: "connections" },
    icon: "globe-outline",
  },
  {
    id: "tools",
    title: "Tool servers (MCP)",
    line: "Switch each on or off; reconnect one that can't connect",
    group: "connections",
    place: "Tools",
    synonyms: ["mcp", "tools", "servers", "reconnect", "plugins", "integrations"],
    technical: true,
    to: { group: "connections" },
    icon: "construct-outline",
  },
  {
    id: "skills",
    title: "Skills",
    line: "What your assistant knows how to do, each with a switch",
    group: "connections",
    place: "Skills",
    synonyms: ["abilities", "know how"],
    technical: true,
    to: { group: "connections" },
    icon: "sparkles-outline",
  },
  {
    id: "sharing",
    title: "Sharing",
    line: "Only you can talk to your assistant · early preview",
    group: "sharing",
    synonyms: ["share", "invite", "others", "people", "team", "access"],
    to: { group: "sharing" },
    icon: "people-outline",
  },
  {
    id: "archived-rooms",
    title: "Archived channels",
    line: "Open or bring back a channel you archived",
    group: "privacy",
    synonyms: ["archive", "unarchive", "old rooms", "restore", "rooms"],
    to: { group: "privacy" },
    icon: "archive-outline",
  },
  {
    id: "data-flow",
    title: "Where your data goes",
    line: "What goes to the model you picked, and what stays with you",
    group: "privacy",
    synonyms: ["data", "privacy", "push", "apple", "sent"],
    to: { group: "privacy" },
    icon: "shield-outline",
  },
  {
    id: "builtin-ai",
    title: "Built-in AI & Privacy",
    line: "Choose how OpenSecond's built-in services (Focus, Memory, Guided Setup) run.",
    group: "privacy",
    place: "Built-in AI",
    synonyms: ["focus", "ember lite", "perceive", "privacy", "built-in ai", "local model", "own model", "manual only"],
    // Its group's screen, the section ringed.
    to: { group: "privacy", focus: "builtin-ai" },
    icon: "sparkles-outline",
  },
  {
    id: "updates",
    title: "Updates",
    line: "This app's version",
    group: "advanced",
    synonyms: ["version", "update", "upgrade", "restart", "check for updates", "about"],
    to: { group: "advanced" },
    icon: "refresh-outline",
  },
  {
    id: "server",
    title: "OpenSecond Home",
    line: "The Home computer's address",
    group: "advanced",
    synonyms: ["server", "address", "url", "host", "port", "home"],
    technical: true,
    to: { group: "advanced" },
    icon: "server-outline",
  },
  {
    id: "phone-push",
    title: "Notifications",
    line: "Phone alerts and per-channel mode, urgency, sound, preview, and icon",
    group: "devices",
    synonyms: ["notifications", "push", "alerts", "apns", "room notifications", "mute", "sound", "preview", "room icon"],
    to: { screen: "Notifications" },
    icon: "notifications-outline",
  },
  {
    id: "diagnostics",
    title: "Diagnostics",
    line: "Sign-in mode, the device id this phone pairs with, the connection",
    group: "advanced",
    place: "Diagnostics",
    synonyms: ["sign-in mode", "metrics", "poll", "debug", "machine id", "hut id", "device id", "logs"],
    technical: true,
    to: { group: "advanced" },
    icon: "pulse-outline",
  },
  {
    id: "workplaces",
    title: "Where your assistant works",
    line: "Runners, workers, its browser, coding apps",
    group: "advanced",
    synonyms: ["runner", "worker", "browser", "coding app", "environment", "repair", "start"],
    technical: true,
    to: { group: "advanced" },
    icon: "hammer-outline",
  },
  {
    id: "account",
    title: "Account",
    line: "Your opensecond.ai account · optional",
    group: "account",
    synonyms: ["sign in", "opensecond.ai", "relay", "login", "log in"],
    to: { screen: "Account" },
    icon: "person-circle-outline",
  },
];

/**
 * What the agent is doing, as Ember's card says it under its name and the front door under the group: `Ready`,
 * `Working…`, `Ready · 2 jobs`, `Off duty`. The same words as the chat's header.
 */
export function doingWord(now: Now): string {
  if (!now.onDuty) return "Off duty";
  const jobs = now.jobs > 0 ? ` · ${counted(now.jobs, "job")}` : "";
  return `${now.working ? "Working…" : "Ready"}${jobs}`;
}

/** What Ember is called mid-sentence: your name for it, or "Ember". */
export function calledIn(now: Pick<Now, "emberName">): string {
  return now.emberName ?? "Ember";
}

/** Whether a group shows now: Account only in builds with the account. */
export function groupShown(group: GroupId, now: Now): boolean {
  return group !== "account" || now.hasAccount;
}

/** The line under a group's title: how it stands, in a few words. */
export function groupStatus(group: GroupId, now: Now): string {
  switch (group) {
    case "ember":
      return doingWord(now);
    case "appearance":
      return appearanceWord(now);
    case "devices":
      return now.devices === undefined ? "" : `${now.devices} can reach ${calledIn(now)}`;
    case "extensions":
      return now.pluginsEnabled !== undefined && now.pluginsTotal !== undefined
        ? `${now.pluginsEnabled} of ${now.pluginsTotal} enabled`
        : "Turn official extensions on or off live";
    case "connections": {
      const look = now.failingTools.length + now.sourcesToFix.length;
      return [now.sourcesOn > 0 ? `${now.sourcesOn} on` : null, look === 0 ? null : look === 1 ? "1 needs a look" : `${look} need a look`]
        .filter(Boolean)
        .join(" · ");
    }
    case "sharing":
      return "Only you";
    case "privacy":
      return now.facts === undefined ? "" : `${counted(now.facts, "thing")} known`;
    case "advanced":
      return "Nothing here is needed day to day";
    case "account":
      return "Optional";
  }
}
