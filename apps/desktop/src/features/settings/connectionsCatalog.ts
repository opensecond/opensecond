import type {
  ChromeProfile,
  EnvironmentsPage,
  MacStatus,
  RunnerRow,
  SetupItem,
  SetupPage,
  SwitchPage,
  WhatsAppState,
} from "@/api/types.ts";
import type { BadgeTone, IconName } from "@/design-system/index.ts";

export type ConnectionId = "gmail" | "slack" | "whatsapp" | "calendar" | "chrome" | "mac" | "runners" | "mcp";

export type ConnectionStatus = "connected" | "needs_setup" | "not_configured";

export type ConnectionGroup = "messaging" | "tools";

export interface ConnectionHubItem {
  id: ConnectionId;
  group: ConnectionGroup;
  name: string;
  icon: IconName;
  unlocks: string;
  status: ConnectionStatus;
  statusLabel: "Connected" | "Needs setup" | "Not configured";
  badgeTone: BadgeTone;
  detail: string;
  errorText?: string | null;
  actionLabel: "Connect" | "Manage";
}

export interface ConnectionsHubInput {
  setupPage?: SetupPage | null;
  envPage?: EnvironmentsPage | null;
  switches?: SwitchPage | null;
  runners?: readonly RunnerRow[];
  chromeProfiles?: readonly ChromeProfile[];
  whatsapp?: WhatsAppState | null;
  macStatus?: MacStatus | null;
  calendarCount?: number | null;
  calendarNote?: string | null;
}

function statusMeta(
  status: ConnectionStatus,
  hasError = false,
): Pick<ConnectionHubItem, "status" | "statusLabel" | "badgeTone" | "actionLabel"> {
  if (status === "connected") {
    return { status, statusLabel: "Connected", badgeTone: "success", actionLabel: "Manage" };
  }
  if (status === "needs_setup") {
    return { status, statusLabel: "Needs setup", badgeTone: hasError ? "danger" : "warn", actionLabel: "Connect" };
  }
  return { status, statusLabel: "Not configured", badgeTone: "neutral", actionLabel: "Connect" };
}

function findSetupItem(setupPage: SetupPage | null | undefined, id: string): SetupItem | undefined {
  return setupPage?.items.find((item) => item.id === id);
}

function mapSetupState(item: SetupItem | undefined): { status: ConnectionStatus; hasError: boolean } {
  if (!item) return { status: "not_configured", hasError: false };
  if (item.state === "ready") return { status: "connected", hasError: false };
  if (item.state === "error") return { status: "needs_setup", hasError: true };
  if (item.state === "missing") return { status: "needs_setup", hasError: false };
  return { status: "not_configured", hasError: false };
}

/** Normalizes a lowercase slug for Gmail account labels (`allowDash=false`) or Slack workspace keys (`allowDash=true`). */
export function sanitizeSlug(raw: string, allowDash: boolean): string {
  const pattern = allowDash ? /[^a-z0-9-]+/g : /[^a-z0-9]+/g;
  return raw
    .trim()
    .toLowerCase()
    .replace(pattern, allowDash ? "-" : "")
    .replace(/^-+|-+$/g, "");
}

/** Builds the secret names expected by the Central Hut for a Slack workspace. */
export function buildSlackSecretNames(workspaceSlug: string, includeSocketMode: boolean): string[] {
  const ws = sanitizeSlug(workspaceSlug, true) || "workspace";
  const names = [`slack-${ws}-user`];
  if (includeSocketMode) {
    names.push(`slack-${ws}-app`);
  }
  return names;
}

/** Formats the Room 1 instruction that creates a one-time `/s/<token>` secret form for Slack tokens. */
export function buildSlackSecretPrompt(workspaceSlug: string, includeSocketMode: boolean): string {
  const names = buildSlackSecretNames(workspaceSlug, includeSocketMode);
  return `Please create a one-time secret_link for ${names.join(" and ")} so I can paste my Slack token(s) privately without putting secrets in chat.`;
}

/** Formats the Room 1 instruction that creates a one-time `/s/<token>` secret form for Google OAuth client credentials. */
export function buildGmailOAuthClientPrompt(): string {
  return "Please create a one-time secret_link for gmail-client-id and gmail-client-secret so I can save my Google OAuth client credentials securely.";
}

/** Formats the Room 1 instruction that calls `gmail_connect` to issue a one-time Google OAuth link. */
export function buildGmailConnectPrompt(accountSlug: string, email?: string): string {
  const account = sanitizeSlug(accountSlug, false) || "personal";
  const trimmedEmail = email?.trim();
  if (trimmedEmail) {
    return `Please run gmail_connect for account "${account}" and email "${trimmedEmail}" so I can sign in with Google (read-only).`;
  }
  return `Please run gmail_connect for account "${account}" so I can sign in with Google (read-only).`;
}

/** Returns true when `GET /api/setup` indicates the server lacks its Google OAuth client ID/secret. */
export function gmailNeedsOAuthClient(setupDetail?: string | null): boolean {
  if (!setupDetail) return false;
  return /gmail-client-id|oauth client/i.test(setupDetail);
}

/** Builds the ordered list of Connections Hub cards from `GET /api/setup` and companion live endpoint state. */
export function buildConnectionsHubItems(input: ConnectionsHubInput): ConnectionHubItem[] {
  const gmailSetup = findSetupItem(input.setupPage, "gmail");
  const slackSetup = findSetupItem(input.setupPage, "slack");
  const waSetup = findSetupItem(input.setupPage, "whatsapp");
  const chromeSetup = findSetupItem(input.setupPage, "chrome");
  const macSetup = findSetupItem(input.setupPage, "mac");
  const accountsSetup = findSetupItem(input.setupPage, "accounts");

  const envItems = (input.envPage?.groups ?? []).flatMap((g) => g.items);
  const calendarEnv = envItems.find((e) => e.id === "calendar");
  const gmailEnv = envItems.find((e) => e.id === "gmail");
  const slackEnv = envItems.find((e) => e.id === "slack");

  const gmailMapped = gmailSetup
    ? mapSetupState(gmailSetup)
    : gmailEnv
      ? { status: (gmailEnv.state === "ok" ? "connected" : "needs_setup") as ConnectionStatus, hasError: gmailEnv.state === "down" }
      : { status: "needs_setup" as ConnectionStatus, hasError: false };
  const gmailDetail = gmailSetup?.detail ?? gmailEnv?.detail ?? "Sign in with Google OAuth (read-only) to connect your inbox.";

  const slackMapped = slackSetup
    ? mapSetupState(slackSetup)
    : slackEnv
      ? { status: (slackEnv.state === "ok" ? "connected" : "needs_setup") as ConnectionStatus, hasError: slackEnv.state === "down" }
      : { status: "needs_setup" as ConnectionStatus, hasError: false };
  const slackDetail = slackSetup?.detail ?? slackEnv?.detail ?? "Save a Slack workspace token on a one-time secret page.";

  const waState = input.whatsapp;
  let waStatus: ConnectionStatus = "not_configured";
  let waHasError = false;
  let waDetail = "WhatsApp daemon is not configured on this Home yet (OPENSECOND_WHATSAPP_URL).";
  if (waState) {
    if (waState.state === "open") {
      waStatus = "connected";
      waDetail = waState.number
        ? `Linked as ${waState.number}${waState.on ? " · replies enabled" : " · replies paused"}.`
        : "WhatsApp number linked.";
    } else if (waState.error) {
      waStatus = "needs_setup";
      waHasError = true;
      waDetail = waState.error;
    } else if (waSetup?.state === "off") {
      waStatus = "not_configured";
      waDetail = waSetup.detail ?? waDetail;
    } else {
      waStatus = "needs_setup";
      waDetail = waSetup?.detail ?? `Assistant number status: ${waState.state}. Link with QR or phone code.`;
    }
  } else if (waSetup) {
    const mapped = mapSetupState(waSetup);
    waStatus = mapped.status;
    waHasError = mapped.hasError;
    waDetail = waSetup.detail ?? waDetail;
  }

  let calStatus: ConnectionStatus = "not_configured";
  let calHasError = false;
  let calDetail = "Connect Mac Helper (Hands) to sync macOS Calendars and Reminders.";
  if (calendarEnv?.state === "ok") {
    calStatus = "connected";
    calDetail = calendarEnv.detail || "Calendars synced.";
  } else if (input.calendarCount != null && input.calendarCount > 0 && !input.calendarNote) {
    calStatus = "connected";
    calDetail = `${input.calendarCount} upcoming calendar event${input.calendarCount === 1 ? "" : "s"} synced.`;
  } else if (macSetup?.state === "ready" || input.macStatus?.online) {
    calStatus = "connected";
    calDetail = "Mac Helper online; open Calendar to view events and deadlines.";
  } else if (macSetup?.state === "error") {
    calStatus = "needs_setup";
    calHasError = true;
    calDetail = macSetup.detail ?? "Mac Helper is offline; restart Hands to refresh calendar events.";
  } else if (calendarEnv?.state === "warn" || calendarEnv?.state === "down") {
    calStatus = "needs_setup";
    calHasError = calendarEnv.state === "down";
    calDetail = calendarEnv.detail;
  }

  const profiles = input.chromeProfiles ?? [];
  const onlineProfiles = profiles.filter((p) => p.connected).length;
  let chromeStatus: ConnectionStatus = "needs_setup";
  let chromeDetail = chromeSetup?.detail ?? "No Chrome profile is paired yet.";
  if (chromeSetup?.state === "ready" || profiles.length > 0) {
    chromeStatus = "connected";
    chromeDetail = chromeSetup?.detail ?? `${profiles.length} profile${profiles.length === 1 ? "" : "s"} paired, ${onlineProfiles} online.`;
  }

  let macStatusMapped: ConnectionStatus = "not_configured";
  let macHasError = false;
  let macDetail = macSetup?.detail ?? "No Mac helper configured (OPENSECOND_MAC_HELPER_URL).";
  if (input.macStatus?.online) {
    macStatusMapped = "connected";
    macDetail = input.macStatus.locked ? "Online; Mac screen is locked." : "Online and ready for app & screen actions.";
  } else if (macSetup) {
    const mapped = mapSetupState(macSetup);
    macStatusMapped = mapped.status;
    macHasError = mapped.hasError;
    macDetail = macSetup.detail ?? macDetail;
  }

  const runners = input.runners ?? [];
  const connectedRunners = runners.filter((r) => r.connected).length;
  let runnersStatus: ConnectionStatus = "not_configured";
  let runnersDetail = "No Runner/Worker machines paired yet. Pair another Mac, Linux, or Windows PC anytime.";
  if (runners.length > 0) {
    runnersStatus = "connected";
    runnersDetail = `${runners.length} runner${runners.length === 1 ? "" : "s"} paired (${connectedRunners} online).`;
  } else if (accountsSetup?.state === "missing") {
    runnersStatus = "needs_setup";
    runnersDetail = accountsSetup.detail ?? "Runner configured, waiting for account login or first check-in.";
  } else if (accountsSetup?.state === "error") {
    runnersStatus = "needs_setup";
    runnersDetail = accountsSetup.detail ?? "Runner check failed.";
  }

  const mcpList = input.switches?.mcp ?? [];
  const connectedMcp = mcpList.filter((m) => m.state === "connected").length;
  const failingMcp = mcpList.filter((m) => m.state === "failed" || m.state === "needs-auth");
  let mcpStatus: ConnectionStatus = "not_configured";
  let mcpHasError = false;
  let mcpDetail = "No MCP servers configured yet.";
  if (failingMcp.length > 0) {
    mcpStatus = "needs_setup";
    mcpHasError = failingMcp.some((m) => m.state === "failed");
    mcpDetail = `${connectedMcp} of ${mcpList.length} connected · ${failingMcp.map((m) => m.name).join(", ")} needs attention.`;
  } else if (connectedMcp > 0) {
    mcpStatus = "connected";
    mcpDetail = `${connectedMcp} of ${mcpList.length} MCP server${mcpList.length === 1 ? "" : "s"} connected.`;
  } else if (mcpList.length > 0) {
    mcpStatus = "needs_setup";
    mcpDetail = `${mcpList.length} MCP server${mcpList.length === 1 ? "" : "s"} disabled or pending.`;
  }

  return [
    {
      id: "gmail",
      group: "messaging",
      name: "Gmail",
      icon: "mail",
      unlocks: "Read and search your inbox (read-only) to find threads, summarize mail, and track follow-ups — never sends email.",
      ...statusMeta(gmailMapped.status, gmailMapped.hasError),
      detail: gmailDetail,
      errorText: gmailMapped.hasError ? gmailDetail : null,
    },
    {
      id: "slack",
      group: "messaging",
      name: "Slack",
      icon: "message",
      unlocks: "Read DMs, mentions, and channel history, and draft replies — only posts a message after your explicit OK.",
      ...statusMeta(slackMapped.status, slackMapped.hasError),
      detail: slackDetail,
      errorText: slackMapped.hasError ? slackDetail : null,
    },
    {
      id: "whatsapp",
      group: "messaging",
      name: "WhatsApp",
      icon: "message-text",
      unlocks: "Give your assistant its own WhatsApp number for allow-listed groups and DMs with a live reply kill switch.",
      ...statusMeta(waStatus, waHasError),
      detail: waDetail,
      errorText: waHasError ? waDetail : null,
    },
    {
      id: "calendar",
      group: "messaging",
      name: "Calendar & Reminders",
      icon: "calendar",
      unlocks: "See upcoming meetings, spot schedule conflicts, prepare meeting briefs, and plan tasks around your day.",
      ...statusMeta(calStatus, calHasError),
      detail: calDetail,
      errorText: calHasError ? calDetail : null,
    },
    {
      id: "chrome",
      group: "tools",
      name: "Chrome Extension",
      icon: "globe",
      unlocks:
        "Let your assistant browse using your real Chrome profiles inside its own tab group — never touches passwords and pauses on final steps.",
      ...statusMeta(chromeStatus, false),
      detail: chromeDetail,
    },
    {
      id: "mac",
      group: "tools",
      name: "Mac Helper (Hands)",
      icon: "hand",
      unlocks: "Control native macOS apps in the background, capture call recordings, read Mac notifications, and lock your screen.",
      ...statusMeta(macStatusMapped, macHasError),
      detail: macDetail,
      errorText: macHasError ? macDetail : null,
    },
    {
      id: "runners",
      group: "tools",
      name: "Runner / Worker Machines",
      icon: "server",
      unlocks: "Run coding sessions, builds, tests, and background jobs on your other Macs, Linux boxes, or workstations.",
      ...statusMeta(runnersStatus, false),
      detail: runnersDetail,
    },
    {
      id: "mcp",
      group: "tools",
      name: "MCP Tool Servers",
      icon: "plug",
      unlocks:
        "Connect external Model Context Protocol tool servers (databases, issue trackers, docs, custom APIs) and toggleable agent skills.",
      ...statusMeta(mcpStatus, mcpHasError),
      detail: mcpDetail,
      errorText: mcpHasError ? mcpDetail : null,
    },
  ];
}
