import type { SpaceChoice } from "./connectParts.tsx";

/**
 * The connect flows as the approved W8 frames draw them, for the browser preview (`?demo=1`): Alex's Spaces (Personal,
 * Calico, Northstar), the home computer "Studio Mac", and the Northstar Chrome profile pairing now.
 */
export const DEMO_COMPUTER = "Studio Mac";

export const DEMO_SPACES: readonly SpaceChoice[] = [
  { id: 1, label: "Personal" },
  { id: 2, label: "Calico" },
  { id: 3, label: "Northstar" },
];

/** Which Spaces already have an account of that AI (the chip reads "Personal · has Claude"). */
export const DEMO_AI_IN_SPACE: Readonly<Record<string, readonly number[]>> = { claude: [1], chatgpt: [], ollama: [] };

export const DEMO_OLLAMA = {
  version: "0.15",
  models: ["qwen3:32b", "gpt-oss:20b", "llama3.2:3b"],
} as const;

export interface DemoChromeProfile {
  id: number;
  label: string;
  detail: string;
  state: "paired" | "pairing" | "unpaired";
}

export const DEMO_CHROME_PROFILES: readonly DemoChromeProfile[] = [
  { id: 1, label: "Personal", detail: "alex@example.com", state: "paired" },
  { id: 2, label: "Northstar", detail: "alex@northstar.example.com · Northstar space", state: "pairing" },
  { id: 3, label: "Family", detail: "no account", state: "unpaired" },
];

export const DEMO_CHROME_PAIRING = { server: "studio-mac.local:7240", code: "CHRM-4821" } as const;

export interface DemoWhatsAppChat {
  id: string;
  name: string;
  detail: string;
  /** Waiting for your OK, or already allowed. */
  pending: boolean;
}

export const DEMO_WHATSAPP_NUMBER = "+1 (206) ••• 0192";

export const DEMO_WHATSAPP_CHATS: readonly DemoWhatsAppChat[] = [
  { id: "northstar-team", name: "Northstar team", detail: "Dana added me 2 minutes ago · 8 people", pending: true },
  { id: "home-family", name: "Home & family", detail: "Allowed · 4 people", pending: false },
  { id: "maya-patel", name: "Maya Patel", detail: "Direct messages · allowed", pending: false },
];
