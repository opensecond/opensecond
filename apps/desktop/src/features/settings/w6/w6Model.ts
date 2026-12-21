import type { TeammateRole } from "@/design-system/index.ts";

/** What the W6 Settings pages draw. The live adapters fill what the server already says; `?demo=1` fills it all. */

export interface W6RunningJob {
  id: string;
  role: TeammateRole;
  title: string;
  detail: string;
  /** 0–1, with its words ("3 of 5 sites"); left out when the job does not report progress. */
  progress?: { value: number; label: string };
  canStop: boolean;
}

export interface W6FinishedJob {
  id: string;
  role: TeammateRole;
  title: string;
  detail: string;
  at: string;
}

export interface W6ScheduledJob {
  id: string;
  role: TeammateRole;
  title: string;
  detail: string;
  next: string;
  /** Whether it runs; left out when the schedule cannot be paused from here. */
  on?: boolean;
}

export interface W6Activity {
  greeting: string;
  /** The serif line ("Two jobs are running, four are on a schedule."). */
  summary: string;
  running: W6RunningJob[];
  finished: W6FinishedJob[];
  scheduled: W6ScheduledJob[];
}

export interface W6DeviceFact {
  k: string;
  v: string;
}

export interface W6Device {
  id: string;
  icon: "monitor" | "smartphone" | "laptop" | "chrome";
  name: string;
  detail: string;
  status: "running" | "online" | "offline";
  facts: W6DeviceFact[];
  /** An offline device: remind you to open it, or remove it. */
  offlineActions?: boolean;
}

export interface W6Devices {
  home: { name: string; detail: string; running: boolean };
  devices: W6Device[];
  pairing: { code: string | null; address: string | null };
}

export interface W6ModelRow {
  id: string;
  logo: "claude" | "openai" | "ollama" | "gemini";
  title: string;
  detail: string;
  choice: string;
  choices: readonly string[];
}

export interface W6SpaceUse {
  id: string;
  name: string;
  detail: string;
  share: string;
  most?: boolean;
}

export interface W6ChromeProfile {
  id: string;
  name: string;
  detail: string;
  state: "paired" | "update" | "offline";
}

export interface W6ModelsChrome {
  models: W6ModelRow[];
  spaces: W6SpaceUse[];
  updateNotice?: { title: string; detail: string };
  profiles: W6ChromeProfile[];
  sitesFor: string;
  sites: string[];
}

export type W6Decision = "ask" | "allow" | "never";

export interface W6DecisionRow {
  id: string;
  title: string;
  detail?: string;
  value: W6Decision;
}

export interface W6CastMember {
  id: string;
  role: TeammateRole;
  name: string;
  what: string;
}
