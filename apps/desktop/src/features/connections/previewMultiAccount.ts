import { useSyncExternalStore } from "react";
import type { ConnectorRoutingView, GroupPolicy, SpaceView, StarterRulePreset, WhenUnsurePolicy } from "@/api/types.ts";

export interface PreviewAccountRule {
  id: string;
  title: string;
  detail?: string;
  policy: GroupPolicy;
  fixedCore?: boolean;
}

export interface PreviewAccountActivity {
  id: number;
  title: string;
  detail: string;
  when: string;
}

export interface PreviewSpaceAccount {
  id: string;
  connectionId?: string;
  connector: string;
  appTitle: string;
  detail: string;
  statusLabel: string;
  spaceId: number;
  usagePercent?: number;
}

export interface PreviewSpaceItem extends SpaceView {
  projects: string[];
}

export interface PreviewMultiAccountEntry {
  id: string;
  connector: string;
  connectorTitle: string;
  label: string;
  email: string;
  tag?: string;
  spaceIds: number[];
  projects: string[];
  usedBy: string[];
  actionsThisWeek: number;
  sentWithoutAsking: number;
  connectedSince: string;
  lastCheck: string;
  paused: boolean;
  readOnly: boolean;
  summary: string;
  rules: PreviewAccountRule[];
  recentActivity: PreviewAccountActivity[];
}

export interface PreviewMultiAccountSnapshot {
  spaces: PreviewSpaceItem[];
  spaceAccounts: PreviewSpaceAccount[];
  accounts: PreviewMultiAccountEntry[];
  routingByConnector: Record<string, ConnectorRoutingView>;
}

function makeInitialSnapshot(): PreviewMultiAccountSnapshot {
  return {
    spaces: [
      {
        id: 1,
        name: "Personal",
        kind: "personal",
        personal: true,
        slug: "personal",
        description: "Default",
        createdAt: "2026-09-01T00:00:00Z",
        projects: ["Toronto trip", "Kitchen", "Family admin"],
      },
      {
        id: 2,
        name: "Northwind",
        kind: "shared",
        personal: false,
        slug: "northwind",
        description: "Job",
        createdAt: "2026-09-15T00:00:00Z",
        projects: ["Northwind app", "Q1 launch"],
      },
      {
        id: 3,
        name: "Studio North",
        kind: "shared",
        personal: false,
        slug: "studio-north",
        description: "Job",
        createdAt: "2026-10-01T00:00:00Z",
        projects: ["North platform"],
      },
    ],
    spaceAccounts: [
      {
        id: "sp-gmail-personal",
        connectionId: "gmail:personal",
        connector: "gmail",
        appTitle: "Gmail",
        detail: "personal@example.com",
        statusLabel: "Connected",
        spaceId: 1,
      },
      {
        id: "sp-claude-max",
        connector: "claude",
        appTitle: "Claude",
        detail: "Max plan",
        statusLabel: "82% used",
        spaceId: 1,
        usagePercent: 82,
      },
      {
        id: "sp-whatsapp",
        connector: "whatsapp",
        appTitle: "WhatsApp",
        detail: "Pings you",
        statusLabel: "Connected",
        spaceId: 1,
      },
      {
        id: "sp-revolut",
        connector: "revolut",
        appTitle: "Revolut",
        detail: "Read only",
        statusLabel: "Connected",
        spaceId: 1,
      },
      {
        id: "sp-gmail-northwind",
        connectionId: "gmail:personal",
        connector: "gmail",
        appTitle: "Gmail",
        detail: "northwind@example.com · Workspace",
        statusLabel: "Connected",
        spaceId: 2,
      },
      {
        id: "sp-claude-team",
        connector: "claude",
        appTitle: "Claude",
        detail: "Team plan",
        statusLabel: "14% used",
        spaceId: 2,
        usagePercent: 14,
      },
      {
        id: "sp-slack-northwind",
        connector: "slack",
        appTitle: "Slack",
        detail: "northwind workspace",
        statusLabel: "Connected",
        spaceId: 2,
      },
      {
        id: "sp-github-northwind",
        connector: "github",
        appTitle: "GitHub",
        detail: "northwind org",
        statusLabel: "Connected",
        spaceId: 2,
      },
      {
        id: "sp-gmail-work",
        connectionId: "gmail:work",
        connector: "gmail",
        appTitle: "Gmail",
        detail: "work@example.com · Workspace",
        statusLabel: "Connected",
        spaceId: 3,
      },
      {
        id: "sp-chatgpt-team",
        connector: "chatgpt",
        appTitle: "ChatGPT",
        detail: "Team plan",
        statusLabel: "Connected",
        spaceId: 3,
      },
      {
        id: "sp-linear-north",
        connector: "linear",
        appTitle: "Linear",
        detail: "studio-north",
        statusLabel: "Connected",
        spaceId: 3,
      },
    ],
    accounts: [
      {
        id: "gmail:personal",
        connector: "gmail",
        connectorTitle: "Gmail",
        label: "Personal",
        email: "personal@example.com",
        spaceIds: [1],
        projects: ["Family", "Toronto trip"],
        usedBy: ["Toronto trip", "Family admin", "Morning brief", "Watch for bills"],
        actionsThisWeek: 31,
        sentWithoutAsking: 0,
        connectedSince: "connected 3 months ago",
        lastCheck: "2 min ago",
        paused: false,
        readOnly: false,
        summary: "reads, drafts · sending asks you",
        rules: [
          { id: "read", title: "Read your email", detail: "Only the last 90 days, and never Spam", policy: "allow" },
          { id: "draft", title: "Write drafts", detail: "Drafts stay in Gmail until you send them", policy: "allow" },
          { id: "send", title: "Send email", detail: "Shows you the email and who it goes to first", policy: "ask", fixedCore: true },
          { id: "archive", title: "Archive and label", policy: "allow" },
          { id: "delete", title: "Delete email", policy: "never" },
        ],
        recentActivity: [
          {
            id: 1,
            title: "Found the Air Canada booking and the fare hold",
            detail: "Book the Toronto trip · read 2 emails",
            when: "Today",
          },
          { id: 2, title: "Drafted a reply to the kitchen contractor", detail: "Waiting for you to send it", when: "Yesterday" },
          { id: 3, title: "Sent the gym cancellation email", detail: "You approved it in Needs you", when: "Mon" },
        ],
      },
      {
        id: "gmail:work",
        connector: "gmail",
        connectorTitle: "Gmail",
        label: "Work",
        email: "work@example.com",
        tag: "Google Workspace",
        spaceIds: [3],
        projects: ["Kitchen project", "Q1 plan"],
        usedBy: ["Kitchen project", "Q1 plan", "Morning brief"],
        actionsThisWeek: 17,
        sentWithoutAsking: 0,
        connectedSince: "connected 3 weeks ago",
        lastCheck: "4 min ago",
        paused: false,
        readOnly: true,
        summary: "reads only · never sends",
        rules: [
          { id: "read", title: "Read your email", detail: "Only the last 90 days, and never Spam", policy: "allow" },
          { id: "draft", title: "Write drafts", detail: "Drafts stay in Gmail until you send them", policy: "never" },
          { id: "send", title: "Send email", detail: "Shows you the email and who it goes to first", policy: "never", fixedCore: true },
          { id: "archive", title: "Archive and label", policy: "never" },
          { id: "delete", title: "Delete email", policy: "never" },
        ],
        recentActivity: [
          { id: 11, title: "Checked contractor availability thread", detail: "Kitchen project · read 3 emails", when: "Today" },
          { id: 12, title: "Summarized Q1 roadmap feedback", detail: "Q1 plan · read 5 emails", when: "Tue" },
        ],
      },
    ],
    routingByConnector: {
      gmail: {
        connector: "gmail",
        priorityOrder: ["gmail:personal", "gmail:work"],
        replyUsesOriginal: true,
        projectDefaults: {
          "Kitchen project": "gmail:work",
          "Q1 plan": "gmail:work",
          Family: "gmail:personal",
          "Toronto trip": "gmail:personal",
        },
        whenUnsure: "ask",
        updatedAt: "2026-12-20T12:00:00Z",
      },
    },
  };
}

let snapshot: PreviewMultiAccountSnapshot = makeInitialSnapshot();
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

function summarizeRules(rules: readonly PreviewAccountRule[]): { summary: string; readOnly: boolean } {
  const byId = new Map(rules.map((r) => [r.id, r.policy]));
  const canDraft = byId.get("draft") === "allow" || byId.get("draft") === "ask";
  const send = byId.get("send") ?? "never";
  const readOnly = !canDraft && send === "never";
  if (readOnly) return { summary: "reads only · never sends", readOnly: true };
  const parts: string[] = [];
  if (byId.get("read") !== "never") parts.push("reads");
  if (canDraft) parts.push("drafts");
  const sendPhrase = send === "ask" ? "sending asks you" : send === "allow" ? "can send" : "never sends";
  return { summary: `${parts.join(", ")} · ${sendPhrase}`, readOnly: false };
}

export function getPreviewMultiAccountSnapshot(): PreviewMultiAccountSnapshot {
  return snapshot;
}

export function subscribePreviewMultiAccount(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function usePreviewMultiAccount(): PreviewMultiAccountSnapshot {
  return useSyncExternalStore(subscribePreviewMultiAccount, getPreviewMultiAccountSnapshot, getPreviewMultiAccountSnapshot);
}

export function resetPreviewMultiAccount(): void {
  snapshot = makeInitialSnapshot();
  emit();
}

export function reorderPreviewAccounts(connector: string, nextOrder: string[]): void {
  const current = snapshot.routingByConnector[connector] ?? {
    connector,
    priorityOrder: nextOrder,
    replyUsesOriginal: true,
    projectDefaults: {},
    whenUnsure: "ask" as WhenUnsurePolicy,
  };
  snapshot = {
    ...snapshot,
    routingByConnector: {
      ...snapshot.routingByConnector,
      [connector]: {
        ...current,
        priorityOrder: [...nextOrder],
        updatedAt: new Date().toISOString(),
      },
    },
  };
  emit();
}

export function updatePreviewRouting(
  connector: string,
  patch: Partial<{
    priorityOrder: string[];
    replyUsesOriginal: boolean;
    projectDefaults: Record<string, string>;
    whenUnsure: WhenUnsurePolicy;
  }>,
): void {
  const current = snapshot.routingByConnector[connector] ?? {
    connector,
    priorityOrder: snapshot.accounts.filter((a) => a.connector === connector).map((a) => a.id),
    replyUsesOriginal: true,
    projectDefaults: {},
    whenUnsure: "ask" as WhenUnsurePolicy,
  };
  snapshot = {
    ...snapshot,
    routingByConnector: {
      ...snapshot.routingByConnector,
      [connector]: {
        ...current,
        ...patch,
        updatedAt: new Date().toISOString(),
      },
    },
  };
  emit();
}

export function setPreviewProjectDefault(connector: string, projectKey: string, connectionId: string | null): void {
  const current = snapshot.routingByConnector[connector] ?? {
    connector,
    priorityOrder: snapshot.accounts.filter((a) => a.connector === connector).map((a) => a.id),
    replyUsesOriginal: true,
    projectDefaults: {},
    whenUnsure: "ask" as WhenUnsurePolicy,
  };
  const nextDefaults = { ...current.projectDefaults };
  if (connectionId) nextDefaults[projectKey] = connectionId;
  else delete nextDefaults[projectKey];
  updatePreviewRouting(connector, { projectDefaults: nextDefaults });
}

export function updatePreviewAccount(
  accountId: string,
  update: {
    paused?: boolean;
    rule?: { id: string; policy: GroupPolicy };
  },
): void {
  snapshot = {
    ...snapshot,
    accounts: snapshot.accounts.map((acc) => {
      if (acc.id !== accountId) return acc;
      const rules = update.rule ? acc.rules.map((r) => (r.id === update.rule!.id ? { ...r, policy: update.rule!.policy } : r)) : acc.rules;
      const { summary, readOnly } = summarizeRules(rules);
      return {
        ...acc,
        paused: update.paused ?? acc.paused,
        rules,
        summary,
        readOnly,
      };
    }),
    spaceAccounts: snapshot.spaceAccounts.map((sa) =>
      sa.connectionId === accountId && update.paused !== undefined ? { ...sa, statusLabel: update.paused ? "Paused" : "Connected" } : sa,
    ),
  };
  emit();
}

export function disconnectPreviewAccount(accountId: string): void {
  const target = snapshot.accounts.find((a) => a.id === accountId);
  if (!target) return;
  const routing = snapshot.routingByConnector[target.connector];
  const nextRouting = routing
    ? {
        ...routing,
        priorityOrder: routing.priorityOrder.filter((id) => id !== accountId),
        projectDefaults: Object.fromEntries(Object.entries(routing.projectDefaults ?? {}).filter(([, v]) => v !== accountId)),
        updatedAt: new Date().toISOString(),
      }
    : undefined;
  snapshot = {
    ...snapshot,
    accounts: snapshot.accounts.filter((a) => a.id !== accountId),
    spaceAccounts: snapshot.spaceAccounts.filter((sa) => sa.connectionId !== accountId),
    routingByConnector: nextRouting ? { ...snapshot.routingByConnector, [target.connector]: nextRouting } : snapshot.routingByConnector,
  };
  emit();
}

export function addPreviewAccount(input: {
  connector: string;
  connectorTitle: string;
  label: string;
  email: string;
  starterRules: StarterRulePreset;
  copyRulesFrom?: string;
  projects: string[];
  spaceIds: number[];
}): PreviewMultiAccountEntry {
  const slug = input.label
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  let id = `${input.connector}:${slug || "account"}`;
  let suffix = 2;
  while (snapshot.accounts.some((a) => a.id === id)) {
    id = `${input.connector}:${slug || "account"}-${suffix}`;
    suffix += 1;
  }

  const copySource = input.copyRulesFrom ? snapshot.accounts.find((a) => a.id === input.copyRulesFrom) : undefined;
  const rules: PreviewAccountRule[] =
    input.starterRules === "copy_from" && copySource
      ? copySource.rules.map((r) => ({ ...r }))
      : [
          { id: "read", title: "Read your email", detail: "Only the last 90 days, and never Spam", policy: "allow" },
          { id: "draft", title: "Write drafts", detail: "Drafts stay in Gmail until you send them", policy: "never" },
          { id: "send", title: "Send email", detail: "Shows you the email and who it goes to first", policy: "never", fixedCore: true },
          { id: "archive", title: "Archive and label", policy: "never" },
          { id: "delete", title: "Delete email", policy: "never" },
        ];
  const { summary, readOnly } = summarizeRules(rules);

  const entry: PreviewMultiAccountEntry = {
    id,
    connector: input.connector,
    connectorTitle: input.connectorTitle,
    label: input.label,
    email: input.email,
    tag: input.email.includes("work@") || input.email.includes("northwind@") ? "Google Workspace" : undefined,
    spaceIds: input.spaceIds.length > 0 ? input.spaceIds : [1],
    projects: input.projects,
    usedBy: input.projects,
    actionsThisWeek: 0,
    sentWithoutAsking: 0,
    connectedSince: "connected just now",
    lastCheck: "just now",
    paused: false,
    readOnly,
    summary,
    rules,
    recentActivity: [],
  };

  const currentRouting = snapshot.routingByConnector[input.connector] ?? {
    connector: input.connector,
    priorityOrder: snapshot.accounts.filter((a) => a.connector === input.connector).map((a) => a.id),
    replyUsesOriginal: true,
    projectDefaults: {},
    whenUnsure: "ask" as WhenUnsurePolicy,
  };
  const nextDefaults = { ...currentRouting.projectDefaults };
  for (const project of input.projects) {
    nextDefaults[project] = id;
  }

  snapshot = {
    ...snapshot,
    accounts: [...snapshot.accounts, entry],
    spaceAccounts: [
      ...snapshot.spaceAccounts,
      ...entry.spaceIds.map((spaceId) => ({
        id: `sp-${id}-${spaceId}`,
        connectionId: id,
        connector: input.connector,
        appTitle: input.connectorTitle,
        detail: entry.tag ? `${entry.email} · Workspace` : entry.email,
        statusLabel: "Connected",
        spaceId,
      })),
    ],
    routingByConnector: {
      ...snapshot.routingByConnector,
      [input.connector]: {
        ...currentRouting,
        priorityOrder: [...currentRouting.priorityOrder, id],
        projectDefaults: nextDefaults,
        updatedAt: new Date().toISOString(),
      },
    },
  };
  emit();
  return entry;
}

export function addPreviewSpace(input: { name: string; slug?: string; description?: string }): PreviewSpaceItem {
  const nextId = Math.max(1, ...snapshot.spaces.map((s) => s.id)) + 1;
  const created: PreviewSpaceItem = {
    id: nextId,
    name: input.name,
    kind: "shared",
    personal: false,
    slug: input.slug ?? null,
    description: input.description ?? "Job",
    createdAt: new Date().toISOString(),
    projects: [],
  };
  snapshot = { ...snapshot, spaces: [...snapshot.spaces, created] };
  emit();
  return created;
}

export function updatePreviewSpace(id: number, patch: { name?: string; slug?: string | null; description?: string | null }): void {
  snapshot = {
    ...snapshot,
    spaces: snapshot.spaces.map((space) =>
      space.id === id
        ? {
            ...space,
            name: patch.name ?? space.name,
            slug: patch.slug !== undefined ? patch.slug : space.slug,
            description: patch.description !== undefined ? patch.description : space.description,
          }
        : space,
    ),
  };
  emit();
}
