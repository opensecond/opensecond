import type { IconName } from "@/ui";
import { groupName, groupStatus, type Destination, type Now } from "./entries";

/** Where a front-door row opens: a group or a screen of Settings, or the Apps page. */
export type FrontDoorTo = Destination | { screen: "Apps" };

export interface FrontDoorRow {
  key: string;
  icon: IconName;
  title: string;
  subtitle: string;
  /** A short value at the right ("4"). */
  meta?: string;
  /** The row carries the sun-and-moon switch instead of a chevron (Appearance). */
  lightSwitch?: boolean;
  /** The phone's own push row, drawn by PushRow. */
  push?: boolean;
  to: FrontDoorTo;
}

export interface FrontDoorSection {
  title: string;
  rows: FrontDoorRow[];
}

/** What the front door shows beyond `Now`: the home computer's name, customized channel count, and optional extension flags. */
export interface FrontDoorExtras {
  homeDeviceName: string | null;
  customRooms: number;
  /** Whether the `memory` extension is enabled; defaults to `true` when omitted. */
  memoryEnabled?: boolean;
  /** Whether the `agents` extension is enabled; defaults to `false` on Minimal Core installs when omitted. */
  agentsEnabled?: boolean;
}

/**
 * Settings' front door in the frames' order: General (your assistant, Appearance with its switch), Where it runs (Apps,
 * the computer and relay, optional agents and approvals, connections, models and providers), Memory & privacy, Notifications (this
 * phone's push, then per chat), and System. Every group and screen the front door opened before is still here.
 */
export function frontDoorSections(
  now: Now,
  { homeDeviceName, customRooms, memoryEnabled = true, agentsEnabled = false }: FrontDoorExtras,
): FrontDoorSection[] {
  const devices = [homeDeviceName ? `Home: ${homeDeviceName}` : null, groupStatus("devices", now) || "Phones, Home, and pairing"]
    .filter(Boolean)
    .join(" · ");
  const perChat =
    customRooms === 0
      ? "Per-channel alerts, sounds, previews, and custom icons"
      : `${customRooms} ${customRooms === 1 ? "channel" : "channels"} customized`;
  return [
    {
      title: "General",
      rows: [
        {
          key: "ember",
          icon: "sparkles-outline",
          title: groupName.ember,
          subtitle: groupStatus("ember", now) || "Name, busy mode, and look",
          to: { group: "ember" },
        },
        {
          key: "appearance",
          icon: "sunny-outline",
          title: groupName.appearance,
          subtitle: groupStatus("appearance", now),
          lightSwitch: true,
          to: { group: "appearance" },
        },
      ],
    },
    {
      title: "Where it runs",
      rows: [
        {
          key: "apps",
          icon: "grid-outline",
          title: "Apps",
          subtitle: "Every app account, Local only, external memory",
          to: { screen: "Apps" },
        },
        { key: "devices", icon: "server-outline", title: groupName.devices, subtitle: devices, to: { group: "devices" } },
        ...(agentsEnabled
          ? [
              {
                key: "agents",
                icon: "shield-outline" as const,
                title: "Agents & Approvals",
                subtitle: "Personas, approvers, and approval policies",
                to: { screen: "Agents" as const },
              },
            ]
          : []),
        {
          key: "extensions",
          icon: "cube-outline",
          title: groupName.extensions,
          subtitle: groupStatus("extensions", now),
          meta:
            now.pluginsEnabled !== undefined && now.pluginsTotal !== undefined ? `${now.pluginsEnabled}/${now.pluginsTotal}` : undefined,
          to: { group: "extensions" },
        },
        {
          key: "connections",
          icon: "git-network-outline",
          title: groupName.connections,
          subtitle: groupStatus("connections", now) || "Data sources, Chrome, tools, and skills",
          to: { group: "connections" },
        },
        {
          key: "credentials",
          icon: "key-outline",
          title: "Model & Credentials",
          subtitle: now.provider ?? "Claude, OpenAI, DeepSeek, Ollama…",
          to: { screen: "Credentials" },
        },
        {
          key: "providers",
          icon: "layers-outline",
          title: "Providers & Pools",
          subtitle: now.pools ?? "Providers, failover pools, and usage across your devices",
          to: { screen: "Providers" },
        },
        {
          key: "failover-history",
          icon: "swap-horizontal-outline",
          title: "Failover history",
          subtitle: "Automatic switches, transcript relinks, and cooldown resets",
          to: { screen: "FailoverHistory" },
        },
        ...(now.hasAccount
          ? [
              {
                key: "account",
                icon: "person-circle-outline" as const,
                title: groupName.account,
                subtitle: "Your opensecond.ai account · optional",
                to: { screen: "Account" as const },
              },
            ]
          : []),
      ],
    },
    {
      title: "Memory & privacy",
      rows: [
        ...(memoryEnabled
          ? [
              {
                key: "about-you",
                icon: "book-outline" as const,
                title: "About You & Memory",
                subtitle:
                  now.facts === undefined
                    ? "Facts, and lessons from your corrections"
                    : `${now.facts} ${now.facts === 1 ? "thing" : "things"} known`,
                to: { screen: "AboutYou" as const },
              },
            ]
          : []),
        {
          key: "privacy",
          icon: "lock-closed-outline",
          title: groupName.privacy,
          subtitle: "Where your data goes",
          to: { group: "privacy" },
        },
        {
          key: "sharing",
          icon: "people-outline",
          title: groupName.sharing,
          subtitle: groupStatus("sharing", now),
          to: { group: "sharing" },
        },
      ],
    },
    {
      title: "Notifications",
      rows: [
        {
          key: "push",
          icon: "notifications-outline",
          title: "Push notifications",
          subtitle: "",
          push: true,
          to: { screen: "Notifications" },
        },
        {
          key: "notifications",
          icon: "people-outline",
          title: "Per chat",
          subtitle: perChat,
          meta: customRooms > 0 ? String(customRooms) : undefined,
          to: { screen: "Notifications" },
        },
      ],
    },
    {
      title: "System",
      rows: [
        {
          key: "advanced",
          icon: "options-outline",
          title: "Diagnostics & Updates",
          subtitle: groupStatus("advanced", now),
          to: { group: "advanced" },
        },
      ],
    },
  ];
}
