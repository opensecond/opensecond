import type { IconName } from "@/ui";
import type { RootStackParamList, TabParamList } from "./types";

/** Where a drawer row goes: one of the tabs, or a screen of the root stack that takes no params. */
export type DrawerTarget =
  | { kind: "tab"; tab: keyof TabParamList }
  | {
      kind: "screen";
      screen: Extract<keyof RootStackParamList, "Chat" | "Rooms" | "Waiting" | "Apps" | "Diary" | "Browser" | "Settings">;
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

/**
 * The navigation drawer's rows, grouped as the desktop sidebar is: a flat primary group (Home, Chat, Waiting, Channels,
 * Apps), then the quieter Tools; Settings sits on its own at the foot (`footer`) and holds what you remember, agents and
 * approvals, and devices.
 */
export function navDrawerGroups(): { groups: DrawerGroup[]; footer: DrawerItem } {
  return {
    groups: [
      {
        id: "primary",
        items: [
          { id: "home", label: "Home", icon: "people-outline", target: { kind: "tab", tab: "Home" } },
          { id: "chat", label: "Chat", icon: "chatbubble-outline", target: { kind: "screen", screen: "Chat" } },
          { id: "waiting", label: "Waiting", icon: "hand-left-outline", target: { kind: "screen", screen: "Waiting" } },
          { id: "rooms", label: "Channels", icon: "chatbubbles-outline", target: { kind: "screen", screen: "Rooms" } },
          { id: "apps", label: "Apps", icon: "grid-outline", target: { kind: "screen", screen: "Apps" } },
        ],
      },
      {
        id: "tools",
        title: "Tools",
        items: [
          { id: "diary", label: "Diary", icon: "book-outline", target: { kind: "screen", screen: "Diary" } },
          { id: "browser", label: "Browser", icon: "browsers-outline", target: { kind: "screen", screen: "Browser" } },
        ],
      },
    ],
    footer: { id: "settings", label: "Settings", icon: "settings-outline", target: { kind: "screen", screen: "Settings" } },
  };
}
