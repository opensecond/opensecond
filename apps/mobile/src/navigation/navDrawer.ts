import type { IconName } from "@/ui";
import type { RootStackParamList, TabParamList } from "./types";

/** Where a drawer row goes: one of the tabs, or a screen of the root stack that takes no params. */
export type DrawerTarget =
  | { kind: "tab"; tab: keyof TabParamList }
  | {
      kind: "screen";
      screen: Extract<keyof RootStackParamList, "Chat" | "Rooms" | "Apps" | "Diary" | "Browser" | "Settings">;
    };

export interface DrawerItem {
  id: string;
  label: string;
  icon: IconName;
  target: DrawerTarget;
}

export interface DrawerGroup {
  id: string;
  /** No title: the flat primary group at the top. */
  title?: string;
  items: DrawerItem[];
}

export interface NavDrawerOptions {
  /**
   * Optional plugin enablement check (e.g. `(id) => kernel.isPluginEnabled(id)`).
   * When omitted, only static Core drawer rows are returned (no hardcoded extension rows like Diary or Browser).
   */
  readonly isPluginEnabled?: (pluginId: string) => boolean;
}

/**
 * The navigation drawer's rows, grouped as the desktop sidebar is: a flat primary group (Home, Chat, Channels, Apps),
 * then the quieter Tools group (containing extension-provided tools like Diary and Browser only when their plugin is
 * enabled, and omitted completely when none are enabled); Settings sits on its own at the foot (`footer`) and holds
 * what you remember, agents and approvals, and devices.
 */
export function navDrawerGroups(options?: NavDrawerOptions): { groups: DrawerGroup[]; footer: DrawerItem } {
  const tools: DrawerItem[] = [
    ...(options?.isPluginEnabled?.("diary")
      ? [{ id: "diary", label: "Diary", icon: "book-outline" as const, target: { kind: "screen" as const, screen: "Diary" as const } }]
      : []),
    ...(options?.isPluginEnabled?.("browser")
      ? [
          {
            id: "browser",
            label: "Browser",
            icon: "browsers-outline" as const,
            target: { kind: "screen" as const, screen: "Browser" as const },
          },
        ]
      : []),
  ];

  return {
    groups: [
      {
        id: "primary",
        items: [
          { id: "home", label: "Home", icon: "people-outline", target: { kind: "tab", tab: "Home" } },
          { id: "chat", label: "Chat", icon: "chatbubble-outline", target: { kind: "screen", screen: "Chat" } },
          { id: "rooms", label: "Channels", icon: "chatbubbles-outline", target: { kind: "screen", screen: "Rooms" } },
          { id: "apps", label: "Apps", icon: "grid-outline", target: { kind: "screen", screen: "Apps" } },
        ],
      },
      ...(tools.length > 0
        ? [
            {
              id: "tools",
              title: "Tools",
              items: tools,
            },
          ]
        : []),
    ],
    footer: { id: "settings", label: "Settings", icon: "settings-outline", target: { kind: "screen", screen: "Settings" } },
  };
}
