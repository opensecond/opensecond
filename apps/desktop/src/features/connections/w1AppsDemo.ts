import type { W1AccountRow, W1SpaceCardModel } from "./AppsW1Board.tsx";

/** W1.6's demo: what Alex's teammates can reach in each Space. */
export const W1_DEMO_SPACES: readonly W1SpaceCardModel[] = [
  {
    id: 1,
    name: "Personal",
    subtitle: "Home, family and the everyday",
    apps: [
      { key: "gmail-personal", connector: "gmail", title: "Gmail", detail: "alex@example.com" },
      { key: "calendar", connector: "google-calendar", title: "Google Calendar", detail: "Home and family" },
      { key: "whatsapp", connector: "whatsapp", title: "WhatsApp", detail: "Local only" },
      { key: "imessage", connector: "imessage", title: "iMessage", detail: "Local only" },
    ],
  },
  {
    id: 2,
    name: "Calico",
    subtitle: "Work, the product team",
    apps: [
      { key: "slack", connector: "slack", title: "Slack", detail: "Calico workspace" },
      { key: "github", connector: "github", title: "GitHub", detail: "billing-app and 3 more" },
      { key: "notion", connector: "notion", title: "Notion", detail: "Team wiki" },
    ],
  },
  {
    id: 3,
    name: "Northstar",
    subtitle: "Client work with Maya Patel",
    apps: [
      { key: "gmail-northstar", connector: "gmail", title: "Gmail", detail: "alex@northstar.example.com" },
      { key: "linear", connector: "linear", title: "Linear", detail: "Roadmap" },
      { key: "drive", connector: "google-drive", title: "Google Drive", detail: "Shared folder" },
    ],
  },
];

/** Gmail from two accounts, in the order teammates try them. */
export const W1_DEMO_GMAIL_ACCOUNTS: readonly W1AccountRow[] = [
  { key: "gmail-personal", account: "alex@example.com", space: "Personal", note: "Used first" },
  { key: "gmail-northstar", account: "alex@northstar.example.com", space: "Northstar", note: "Only for Northstar" },
];

/** How many apps Alex's teammates can reach in the demo: each app once, however many accounts it has. */
export function w1DemoAppsCount(): number {
  return new Set(W1_DEMO_SPACES.flatMap((s) => s.apps.map((a) => a.connector))).size;
}
