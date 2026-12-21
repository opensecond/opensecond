import type { ConnectionKind } from "@/api";
import type { IconName } from "@/ui";
import type { BrandId } from "./logos/brandMarks";

/** What stands for an app in its tile: its own logo, or an icon when it has none. */
export type AppMark = { logo: BrandId; icon?: undefined } | { logo?: undefined; icon: IconName };

interface KnownApp {
  /** Its name, as Desktop writes it. */
  name: string;
  mark: AppMark;
}

const logo = (name: string, brand: BrandId): KnownApp => ({ name, mark: { logo: brand } });
const icon = (name: string, glyph: IconName): KnownApp => ({ name, mark: { icon: glyph } });

/** Every app, AI and device OpenSecond knows by name, under the id the server gives it. */
const KNOWN_APPS: Readonly<Record<string, KnownApp>> = {
  gmail: logo("Gmail", "gmail"),
  "google-calendar": logo("Google Calendar", "googlecalendar"),
  "google-drive": logo("Google Drive", "googledrive"),
  outlook: icon("Outlook", "mail-outline"),
  imap: icon("IMAP Mail", "mail-outline"),
  slack: logo("Slack", "slack"),
  whatsapp: logo("WhatsApp", "whatsapp"),
  imessage: logo("iMessage", "imessage"),
  telegram: logo("Telegram", "telegram"),
  discord: logo("Discord", "discord"),
  signal: icon("Signal", "chatbubble-outline"),
  sms: icon("SMS", "chatbubble-outline"),
  github: logo("GitHub", "github"),
  gitlab: icon("GitLab", "git-branch-outline"),
  linear: logo("Linear", "linear"),
  notion: logo("Notion", "notion"),
  figma: logo("Figma", "figma"),
  airbnb: logo("Airbnb", "airbnb"),
  dropbox: logo("Dropbox", "dropbox"),
  onedrive: logo("OneDrive", "onedrive"),
  spotify: logo("Spotify", "spotify"),
  strava: logo("Strava", "strava"),
  revolut: logo("Revolut", "revolut"),
  todoist: logo("Todoist", "todoist"),
  trello: logo("Trello", "trello"),
  "home-assistant": logo("Home Assistant", "homeassistant"),
  postgres: logo("Postgres", "postgres"),
  posthog: icon("PostHog", "pulse-outline"),
  stripe: icon("Stripe", "card-outline"),
  sentry: icon("Sentry", "warning-outline"),
  supabase: icon("Supabase", "server-outline"),
  cloudflare: icon("Cloudflare", "cloud-outline"),
  vercel: icon("Vercel", "flash-outline"),
  "hugging-face": icon("Hugging Face", "sparkles-outline"),
  claude: logo("Claude", "claude"),
  chatgpt: logo("ChatGPT", "openai"),
  openai: logo("OpenAI", "openai"),
  "openai-compatible": icon("OpenAI-compatible API", "link-outline"),
  antigravity: logo("Antigravity", "antigravity"),
  gemini: logo("Gemini", "gemini"),
  cursor: logo("Cursor", "cursor"),
  openrouter: logo("OpenRouter", "openrouter"),
  mistral: logo("Mistral", "mistral"),
  ollama: logo("Ollama", "ollama"),
  pool: icon("Model Pool", "layers-outline"),
  chrome: logo("Chrome", "chrome"),
  brave: logo("Brave", "brave"),
  hands: icon("Mac Hands", "laptop-outline"),
  runners: icon("Your computers", "server-outline"),
  mcp: icon("MCP", "git-network-outline"),
};

/** The other names a connector goes by, and the id above each one is. */
const ALIASES: Readonly<Record<string, string>> = {
  gcal: "google-calendar",
  calendar: "google-calendar",
  googlecalendar: "google-calendar",
  gdrive: "google-drive",
  googledrive: "google-drive",
  acp: "antigravity",
  agy: "antigravity",
  codex: "chatgpt",
  http: "openai-compatible",
  homeassistant: "home-assistant",
  "brave-search": "brave",
  postgresql: "postgres",
  huggingface: "hugging-face",
  "claude-code": "claude",
  mac: "hands",
};

/** A connector's app: one id however it is written (`gcal`, `google_calendar` and `Google Calendar` are one app). */
export function appId(connector: string): string {
  const id = connector
    .trim()
    .toLowerCase()
    .replace(/[\s_]+/g, "-");
  return Object.hasOwn(ALIASES, id) ? ALIASES[id]! : id;
}

/** The app of that connector, when it is one we know. Own keys only: a server may name a connector anything. */
function knownApp(connector: string): KnownApp | undefined {
  const id = appId(connector);
  return Object.hasOwn(KNOWN_APPS, id) ? KNOWN_APPS[id] : undefined;
}

/** Whether we know this app by name (and so how to write it and what it looks like). */
export function isKnownApp(connector: string): boolean {
  return knownApp(connector) !== undefined;
}

/** An app's name from its connector (`github` → GitHub, `acp` → Antigravity); an unknown one's words, capitalized. */
export function appName(connector: string): string {
  const known = knownApp(connector);
  if (known) return known.name;
  const words = appId(connector).split("-").filter(Boolean);
  return words.length === 0 ? "Other" : words.map((w) => w.charAt(0).toUpperCase() + w.slice(1)).join(" ");
}

/** What an app's tile shows: its logo, the icon we know it by, or its kind's icon. */
export function appMark(connector: string, kind?: ConnectionKind): AppMark {
  const known = knownApp(connector);
  if (known) return known.mark;
  if (kind === "ai") return { icon: "sparkles-outline" };
  if (kind === "device") return { icon: "desktop-outline" };
  if (kind === "mcp") return { icon: "git-network-outline" };
  return { icon: "grid-outline" };
}
