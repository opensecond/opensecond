/**
 * W7 in the browser preview (`?demo=1`): Alex's Apps › Browse, an app's setup, Accounts and the Calico space, exactly
 * as the frames draw them. Live mode never reads these; it shows the server's own apps, accounts and spaces.
 */

export type W7AppState = "connected" | "paused" | "available";

export interface W7RailItem {
  id: string;
  label: string;
  n: number;
}

export interface W7AiCard {
  id: string;
  name: string;
  detail: string;
  /** Connected, running on this computer, or not yet. */
  state: "connected" | "local" | "available";
}

export interface W7AppRow {
  id: string;
  name: string;
  detail: string;
  state: W7AppState;
}

/** W7.1: Browse 312, its categories and the first of the A to Z list. */
export const W7_BROWSE = {
  total: 312,
  yours: 9,
  suggested: 12,
  categories: [
    { id: "ai", label: "AI assistants & agents", n: 18 },
    { id: "mail", label: "Mail & chat", n: 34 },
    { id: "calendar", label: "Calendar & notes", n: 27 },
    { id: "files", label: "Files & docs", n: 22 },
    { id: "money", label: "Money & shopping", n: 41 },
    { id: "devices", label: "Home & devices", n: 29 },
    { id: "travel", label: "Travel & maps", n: 24 },
    { id: "work", label: "Work & projects", n: 63 },
    { id: "code", label: "Code & dev", n: 35 },
  ] satisfies W7RailItem[],
  added: 2,
  ai: [
    { id: "claude", name: "Claude", detail: "Max plan", state: "connected" },
    { id: "chatgpt", name: "ChatGPT", detail: "Plus plan", state: "connected" },
    { id: "ollama", name: "Ollama", detail: "On this computer", state: "local" },
    { id: "gemini", name: "Gemini", detail: "Google AI plan", state: "available" },
  ] satisfies W7AiCard[],
  apps: [
    { id: "airbnb", name: "Airbnb", detail: "Trips, check-in times", state: "available" },
    { id: "github", name: "GitHub", detail: "Repos and PRs", state: "connected" },
    { id: "discord", name: "Discord", detail: "Servers and DMs", state: "available" },
    { id: "gmail", name: "Gmail", detail: "2 accounts", state: "connected" },
    { id: "dropbox", name: "Dropbox", detail: "Files and shared folders", state: "available" },
    { id: "google-drive", name: "Google Drive", detail: "Docs, Sheets, files", state: "connected" },
    { id: "figma", name: "Figma", detail: "Files and comments", state: "available" },
    { id: "slack", name: "Slack", detail: "Channels, mentions", state: "connected" },
    { id: "notion", name: "Notion", detail: "Pages and databases", state: "available" },
    { id: "spotify", name: "Spotify", detail: "Paused by you", state: "paused" },
  ] satisfies W7AppRow[],
} as const;

export type W7Permission = "allow" | "ask" | "never";

export interface W7Ability {
  title: string;
  detail?: string;
  value: W7Permission;
}

/** W7.2: the sign-in that expired, shown over any app's setup until it is fixed. */
export const W7_EXPIRED = {
  connector: "google-calendar",
  app: "Google Calendar",
  at: "6:40 AM",
  detail:
    "Google asks you to sign in again every few months. 2 things are paused until you do: your morning brief and “Book the plumber for Thursday”. Nothing was lost.",
} as const;

/** W7.2: connecting Home Assistant, step 2 of 3. */
export const W7_CONNECT = {
  category: "Home & devices",
  space: "Personal space",
  computer: "Studio Mac",
  teammate: "Everyday",
  abilities: [
    { title: "See devices and their state", detail: "Lights, heating, sensors, the door", value: "allow" },
    { title: "Turn lights and heating on or off", detail: "Like heating on before you get home", value: "allow" },
    { title: "Lock or unlock the front door", detail: "Always waits for your yes", value: "ask" },
    { title: "Change automations", value: "never" },
  ] satisfies W7Ability[],
  consent: [
    { icon: "eye", text: "See devices, rooms and their state" },
    { icon: "zap", text: "Turn lights and heating on or off" },
    { icon: "lock", text: "Ask before it locks or unlocks a door" },
  ],
} as const;

export interface W7MailAccount {
  id: string;
  initials: string;
  name: string;
  tag: string;
  email: string;
  reach: string;
  projects: string;
  actions: number;
}

export interface W7PlanAccount {
  id: string;
  name: string;
  plan: string;
  where: string;
  on: boolean;
  fiveHours: number;
  week: number;
  note: string;
  near?: boolean;
}

/** W7.3: Gmail from two accounts and Claude from two plans. */
export const W7_ACCOUNTS = {
  gmail: [
    {
      id: "personal",
      initials: "P",
      name: "Personal",
      tag: "Default",
      email: "alex@example.com",
      reach: "reads, drafts",
      projects: "Family, Toronto trip",
      actions: 31,
    },
    {
      id: "northstar",
      initials: "N",
      name: "Northstar",
      tag: "Workspace",
      email: "alex@northstar.example.com",
      reach: "reads only",
      projects: "Roadmap, Q1 plan",
      actions: 17,
    },
  ] satisfies W7MailAccount[],
  claude: [
    {
      id: "personal",
      name: "Personal",
      plan: "Max plan",
      where: "Signed in · Personal space",
      on: true,
      fiveHours: 82,
      week: 41,
      note: "Close to the 5-hour limit · resets at 3:40 PM",
      near: true,
    },
    {
      id: "calico",
      name: "Calico",
      plan: "Team plan",
      where: "Signed in · Calico space only",
      on: true,
      fiveHours: 14,
      week: 22,
      note: "Plenty left this week",
    },
  ] satisfies W7PlanAccount[],
  ask: {
    at: "1:58 PM",
    text: "Your Personal Claude is full until 3:40 PM. Start the Seattle hotel search then?",
    yes: "Yes, at 3:40 PM",
    other: "Use Calico this once",
  },
} as const;

export interface W7SpaceAccount {
  connector: string;
  name: string;
  detail: string;
}

export interface W7Space {
  id: number;
  name: string;
  summary: string;
  accounts: W7SpaceAccount[];
  belongs: string[];
  hours: "weekdays" | "always";
  reach: W7SpaceAccount[];
}

/** W7.4: the Calico space, and the other two for the switcher. */
export const W7_SPACES: readonly W7Space[] = [
  {
    id: 2,
    name: "Calico",
    summary: "Your day job · 4 accounts · 2 projects · the #design channel",
    accounts: [
      { connector: "gmail", name: "Gmail", detail: "alex@calico.example.com · Google Workspace" },
      { connector: "claude", name: "Claude", detail: "Team plan · 14% of the last 5 hours" },
      { connector: "slack", name: "Slack", detail: "Calico workspace · reads channels, answers mentions" },
      { connector: "github", name: "GitHub", detail: "calico org · reads code, opens pull requests" },
    ],
    belongs: ["Project · Billing app", "Project · Q1 launch", "#design", "Emails from @calico.example.com"],
    hours: "weekdays",
    reach: [
      { connector: "gmail", name: "Gmail · alex@calico.example.com", detail: "Only the emails a task needs" },
      { connector: "slack", name: "Slack · Calico", detail: "Only the channels you pick" },
    ],
  },
  {
    id: 3,
    name: "Northstar",
    summary: "Client work with Maya Patel · 3 accounts · 1 project",
    accounts: [
      { connector: "gmail", name: "Gmail", detail: "alex@northstar.example.com · reads only" },
      { connector: "linear", name: "Linear", detail: "Roadmap · reads and comments" },
      { connector: "google-drive", name: "Google Drive", detail: "Shared folder · reads files" },
    ],
    belongs: ["Project · Roadmap", "Emails from @northstar.example.com"],
    hours: "weekdays",
    reach: [{ connector: "gmail", name: "Gmail · alex@northstar.example.com", detail: "Only the emails a task needs" }],
  },
  {
    id: 1,
    name: "Personal",
    summary: "Home, family and the everyday · 4 accounts · 2 projects",
    accounts: [
      { connector: "gmail", name: "Gmail", detail: "alex@example.com · reads, drafts" },
      { connector: "claude", name: "Claude", detail: "Max plan · 82% of the last 5 hours" },
      { connector: "google-calendar", name: "Google Calendar", detail: "Home and family" },
    ],
    belongs: ["Project · Toronto trip", "Project · Family"],
    hours: "always",
    reach: [{ connector: "gmail", name: "Gmail · alex@example.com", detail: "Only the emails a task needs" }],
  },
];

/** What never leaves the computer, whatever a space connects. */
export const W7_LOCAL_ONLY: readonly W7SpaceAccount[] = [
  { connector: "whatsapp", name: "Personal WhatsApp", detail: "Never copied to the cloud" },
  { connector: "imessage", name: "iMessage", detail: "Never copied to the cloud" },
];
