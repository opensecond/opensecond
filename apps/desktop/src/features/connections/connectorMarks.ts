import type { Mark } from "./directory.ts";
import airbnbLogo from "@/design-system/logos/airbnb.svg";
import antigravityLogo from "@/design-system/logos/antigravity.svg";
import braveLogo from "@/design-system/logos/brave.svg";
import chromeLogo from "@/design-system/logos/chrome.svg";
import claudeLogo from "@/design-system/logos/claude.svg";
import cursorLogo from "@/design-system/logos/cursor.svg";
import discordLogo from "@/design-system/logos/discord.svg";
import dropboxLogo from "@/design-system/logos/dropbox.svg";
import figmaLogo from "@/design-system/logos/figma.svg";
import geminiLogo from "@/design-system/logos/gemini.svg";
import githubLogo from "@/design-system/logos/github.svg";
import gmailLogo from "@/design-system/logos/gmail.svg";
import calendarLogo from "@/design-system/logos/googlecalendar.svg";
import driveLogo from "@/design-system/logos/googledrive.svg";
import homeAssistantLogo from "@/design-system/logos/homeassistant.svg";
import linearLogo from "@/design-system/logos/linear.svg";
import mistralLogo from "@/design-system/logos/mistral.svg";
import notionLogo from "@/design-system/logos/notion.svg";
import ollamaLogo from "@/design-system/logos/ollama.svg";
import onedriveLogo from "@/design-system/logos/onedrive.svg";
import openaiLogo from "@/design-system/logos/openai.svg";
import openrouterLogo from "@/design-system/logos/openrouter.svg";
import postgresLogo from "@/design-system/logos/postgres.svg";
import slackLogo from "@/design-system/logos/slack.svg";
import spotifyLogo from "@/design-system/logos/spotify.svg";
import whatsappLogo from "@/design-system/logos/whatsapp.svg";
import imessageLogo from "./logos/imessage.svg";

const CONNECTOR_MARKS: Record<string, Mark> = {
  gmail: { logo: gmailLogo },
  "google-calendar": { logo: calendarLogo },
  calendar: { logo: calendarLogo },
  "google-drive": { logo: driveLogo },
  googledrive: { logo: driveLogo },
  outlook: { icon: "mail" },
  imap: { icon: "mail" },
  slack: { logo: slackLogo },
  whatsapp: { logo: whatsappLogo },
  imessage: { logo: imessageLogo },
  github: { logo: githubLogo, mono: true },
  linear: { logo: linearLogo, mono: true },
  notion: { logo: notionLogo, mono: true },
  figma: { logo: figmaLogo },
  airbnb: { logo: airbnbLogo },
  discord: { logo: discordLogo },
  dropbox: { logo: dropboxLogo },
  spotify: { logo: spotifyLogo },
  homeassistant: { logo: homeAssistantLogo },
  "home-assistant": { logo: homeAssistantLogo },
  claude: { logo: claudeLogo },
  codex: { logo: openaiLogo, mono: true },
  chatgpt: { logo: openaiLogo, mono: true },
  openai: { logo: openaiLogo, mono: true },
  "openai-compatible": { icon: "link" },
  acp: { logo: antigravityLogo },
  antigravity: { logo: antigravityLogo },
  gemini: { logo: geminiLogo },
  cursor: { logo: cursorLogo, mono: true },
  openrouter: { logo: openrouterLogo, mono: true },
  mistral: { logo: mistralLogo, mono: true },
  ollama: { logo: ollamaLogo, mono: true },
  chrome: { logo: chromeLogo },
  brave: { logo: braveLogo },
  hands: { icon: "laptop" },
  mac: { icon: "laptop" },
  runners: { icon: "server" },
  postgres: { logo: postgresLogo },
  onedrive: { logo: onedriveLogo },
  mcp: { icon: "plug" },
  posthog: { icon: "activity" },
  stripe: { icon: "credit-card" },
  sentry: { icon: "alert-triangle" },
  supabase: { icon: "hard-drive" },
  cloudflare: { icon: "globe" },
  vercel: { icon: "zap" },
};

/** Resolves a monochrome/brand mark for a backend connector, catalog entry, or kind. */
export function markForConnector(connector: string, kind?: string): Mark {
  const key = connector.toLowerCase();
  if (CONNECTOR_MARKS[key]) return CONNECTOR_MARKS[key];
  if (kind === "ai") return { icon: "sparkles" };
  if (kind === "device") return { icon: "laptop" };
  if (kind === "mcp") return { icon: "plug" };
  return { icon: "plug" };
}

/** Human label for a backend catalog category id. */
export const BACKEND_CATEGORY_ORDER = [
  "mail_calendar",
  "messaging",
  "code_dev",
  "docs_storage",
  "analytics_ops",
  "ai_models",
  "devices",
  "mcp",
] as const;

export function formatDecisionLabel(decision: string): string {
  switch (decision) {
    case "allow":
    case "allowed":
      return "Allowed";
    case "ask":
    case "asked":
    case "approved":
      return "Approved";
    case "deny":
    case "denied":
    case "blocked":
    case "refused":
      return "Blocked";
    default:
      return decision;
  }
}

export function formatAuthLabel(auth: string): string {
  switch (auth) {
    case "connected":
      return "Signed in";
    case "expired":
      return "Sign-in expired";
    case "needs_setup":
      return "Needs setup";
    case "unknown":
      return "Unknown";
    default:
      return auth;
  }
}

export function formatHealthLabel(status?: string | null): string {
  switch (status) {
    case "ok":
      return "Working";
    case "degraded":
      return "Slow or retrying";
    case "down":
      return "Not answering";
    default:
      return "Unknown";
  }
}
