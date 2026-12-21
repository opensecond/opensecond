/**
 * Everything on the Connections screens that the server can't answer yet, in one place. Each export names the shape
 * the server should return; swap the body for a client call when it exists (see the build list, "Connections").
 *
 * Rule for what shows on a real server: listings and suggestions are harmless, so they show everywhere. Numbers and
 * safety claims ("0 sent without your OK", "Read only", what a tool may do) show only in preview, never as live facts.
 */
import type { CategoryId, DirectoryEntry, Mark } from "./directory.ts";
import airbnbLogo from "@/design-system/logos/airbnb.svg";
import discordLogo from "@/design-system/logos/discord.svg";
import dropboxLogo from "@/design-system/logos/dropbox.svg";
import figmaLogo from "@/design-system/logos/figma.svg";
import githubLogo from "@/design-system/logos/github.svg";
import driveLogo from "@/design-system/logos/googledrive.svg";
import homeAssistantLogo from "@/design-system/logos/homeassistant.svg";
import linearLogo from "@/design-system/logos/linear.svg";
import notionLogo from "@/design-system/logos/notion.svg";
import onedriveLogo from "@/design-system/logos/onedrive.svg";
import revolutLogo from "@/design-system/logos/revolut.svg";
import spotifyLogo from "@/design-system/logos/spotify.svg";
import stravaLogo from "@/design-system/logos/strava.svg";
import telegramLogo from "@/design-system/logos/telegram.svg";
import todoistLogo from "@/design-system/logos/todoist.svg";
import trelloLogo from "@/design-system/logos/trello.svg";

/** Server: GET the app directory (id, name, blurb, category, logo), so Browse lists every app it can connect. */
const DIRECTORY_APPS: readonly { id: string; name: string; detail: string; category: CategoryId; mark: Mark }[] = [
  { id: "airbnb", name: "Airbnb", detail: "Trips, check-in times", category: "travel", mark: { logo: airbnbLogo } },
  { id: "discord", name: "Discord", detail: "Servers and DMs", category: "mail", mark: { logo: discordLogo } },
  { id: "dropbox", name: "Dropbox", detail: "Files and shared folders", category: "files", mark: { logo: dropboxLogo } },
  { id: "figma", name: "Figma", detail: "Files and comments", category: "work", mark: { logo: figmaLogo } },
  { id: "googledrive", name: "Google Drive", detail: "Docs, Sheets, files", category: "files", mark: { logo: driveLogo } },
  {
    id: "homeassistant",
    name: "Home Assistant",
    detail: "Lights, heating and the door lock",
    category: "devices",
    mark: { logo: homeAssistantLogo },
  },
  { id: "onedrive", name: "OneDrive", detail: "Files from Microsoft 365", category: "files", mark: { logo: onedriveLogo } },
  { id: "revolut", name: "Revolut", detail: "Reads spending", category: "money", mark: { logo: revolutLogo, mono: true } },
  { id: "spotify", name: "Spotify", detail: "Music and podcasts", category: "devices", mark: { logo: spotifyLogo } },
  { id: "strava", name: "Strava", detail: "Your runs and rides", category: "health", mark: { logo: stravaLogo } },
  { id: "telegram", name: "Telegram", detail: "Chats and bots", category: "mail", mark: { logo: telegramLogo } },
  { id: "todoist", name: "Todoist", detail: "Tasks and projects", category: "work", mark: { logo: todoistLogo } },
  { id: "trello", name: "Trello", detail: "Boards and cards", category: "work", mark: { logo: trelloLogo } },
];

/** Server: suggestions "based on what you ask for most". Until then, a fixed pick. */
const SUGGESTED = ["homeassistant", "slack", "strava"];

/** Preview only: the sample person's connected apps the server can't report yet (accounts, read-only, paused). */
const PREVIEW_STATE: Record<string, Partial<DirectoryEntry>> = {
  gmail: { detail: "2 accounts · Personal and Work" },
  googledrive: { state: "connected", detail: "Reads Documents and Receipts folders" },
  revolut: { state: "connected", readOnly: true, detail: "Reads spending · can never pay" },
  spotify: { state: "paused", detail: "Paused by you on Monday" },
  strava: { requested: true },
};

/** The directory with the apps the server doesn't list yet, suggestions, and (in preview) the sample states. */
export function withStubs(entries: readonly DirectoryEntry[], preview: boolean): DirectoryEntry[] {
  const have = new Set(entries.map((e) => e.id));
  const all: DirectoryEntry[] = [
    ...entries,
    ...DIRECTORY_APPS.filter((a) => !have.has(a.id)).map((a) => ({ ...a, state: "available" as const, action: { kind: "ask" as const } })),
  ];
  return all.map((e) => ({
    ...e,
    ...(SUGGESTED.includes(e.id) ? { suggested: true } : {}),
    ...(preview ? PREVIEW_STATE[e.id] : {}),
  }));
}

/** Server: counts from the action log for the last 7 days. `null` on a real server until it reports them. */
export function weeklyStats(preview: boolean): { actions: number; sentWithoutOk: number } | null {
  return preview ? { actions: 214, sentWithoutOk: 0 } : null;
}

export type ToolPermission = "allow" | "ask" | "never";
export interface ToolGroup {
  title: string;
  tools: readonly string[];
  /** Reads are allowed; anything that changes data starts on Ask me. */
  permission: ToolPermission;
}
export interface KnownServer {
  name: string;
  mark: Mark;
  /** The server signs in with OAuth ("Sign in on Linear"). */
  oauth: boolean;
  tools: readonly ToolGroup[];
}

/**
 * Server: recognise an MCP address and list its tools (connect, `tools/list`), and sign in with OAuth. Until then, the
 * few remote servers we know by host.
 */
const KNOWN_SERVERS: Record<string, KnownServer> = {
  linear: {
    name: "Linear",
    mark: { logo: linearLogo, mono: true },
    oauth: true,
    tools: [
      {
        title: "Search and read issues",
        tools: [
          "search_issues",
          "get_issue",
          "list_projects",
          "list_teams",
          "list_cycles",
          "get_project",
          "list_labels",
          "list_users",
          "get_user",
        ],
        permission: "allow",
      },
      { title: "Create and update issues", tools: ["create_issue", "update_issue", "add_comment"], permission: "ask" },
      { title: "Delete issues", tools: ["delete_issue", "archive_project"], permission: "never" },
    ],
  },
  githubcopilot: {
    name: "GitHub",
    mark: { logo: githubLogo, mono: true },
    oauth: true,
    tools: [
      {
        title: "Read code, issues and pull requests",
        tools: ["get_file_contents", "search_code", "list_issues", "get_pull_request"],
        permission: "allow",
      },
      { title: "Open issues and pull requests", tools: ["create_issue", "create_pull_request", "add_issue_comment"], permission: "ask" },
      { title: "Merge and delete", tools: ["merge_pull_request", "delete_file"], permission: "never" },
    ],
  },
  notion: {
    name: "Notion",
    mark: { logo: notionLogo, mono: true },
    oauth: true,
    tools: [
      { title: "Search and read pages", tools: ["search", "fetch", "get_comments"], permission: "allow" },
      { title: "Create and edit pages", tools: ["create_pages", "update_page", "create_comment"], permission: "ask" },
    ],
  },
};

export function knownServer(key: string | undefined): KnownServer | null {
  return (key && KNOWN_SERVERS[key]) || null;
}

/** One thing the assistant may do in an app, with its starting choice. */
export interface Ability {
  title: string;
  detail?: string;
  permission: ToolPermission;
}

/**
 * Server: per app, what the assistant can do there (grouped from its tools), where it signs in, and what it found once
 * connected. Until then, Home Assistant as drawn, and a safe default for every other app.
 */
export interface ConnectPlan {
  abilities: readonly Ability[];
  signInHost: string;
  found: string;
  tryAsking: readonly string[];
}

const CONNECT_PLANS: Record<string, ConnectPlan> = {
  homeassistant: {
    abilities: [
      { title: "See devices and their state", detail: "Lights, heating, sensors, the door", permission: "allow" },
      { title: "Turn lights and heating on or off", detail: "For example, heating on before you get home", permission: "allow" },
      { title: "Lock or unlock the front door", permission: "ask" },
      { title: "Change automations", permission: "never" },
    ],
    signInHost: "homeassistant.local:8123",
    found: "Your assistant found 12 devices in 5 rooms. It can see them and switch lights and heating. The door always asks you first.",
    tryAsking: ["Turn the heating on 30 minutes before I get home", "Are any windows open?", "Turn everything off when I leave"],
  },
};

export function connectPlan(entry: Pick<DirectoryEntry, "id" | "name">): ConnectPlan {
  return (
    CONNECT_PLANS[entry.id] ?? {
      abilities: [
        { title: `Search and read ${entry.name}`, permission: "allow" },
        { title: "Create and change things", permission: "ask" },
        { title: "Delete things", permission: "never" },
      ],
      signInHost: `${entry.id}.com`,
      found: `Your assistant can now search and read ${entry.name}. Anything that changes data asks you first.`,
      tryAsking: [`What's new in ${entry.name} this week?`, `Find the last thing I saved in ${entry.name}`],
    }
  );
}

/**
 * Server: for a connection that needs you, what is waiting on it and its recent health. Preview only, since the
 * numbers would be made up on a real server.
 */
export function attentionDetails(preview: boolean): {
  waiting: readonly { title: string; detail: string; trail: string }[];
  abilities: readonly Ability[];
  status: readonly [string, string][];
} | null {
  if (!preview) return null;
  return {
    waiting: [
      { title: "Book the Toronto trip", detail: "Paused at step 5: add the trip to your calendar", trail: "Paused" },
      { title: "Morning brief", detail: "Tomorrow's brief will skip this", trail: "Tomorrow 7:30" },
    ],
    abilities: [
      { title: "See what's there", permission: "allow" },
      { title: "Create or change things", permission: "ask" },
    ],
    status: [
      ["Last worked", "Today 06:40"],
      ["Tried again", "3 times"],
      ["Tasks paused", "2"],
    ],
  };
}

/** Server: which space each Chrome profile and computer belongs to. Preview only (it's an isolation promise). */
export function spaceOf(preview: boolean, label: string | null | undefined): string | null {
  return preview ? (label ?? "Personal") : null;
}
