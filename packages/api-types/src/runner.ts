import type { components } from "./generated.js";

type ChatFile = components["schemas"]["ChatFile"];
type Timestamp = components["schemas"]["Timestamp"];

/** A runner machine's id, as `GET /api/machines` lists it (`Machine.id`). */
export type RunnerMachine = string;

/** A model's reasoning effort choice. */
export type Effort = "low" | "medium" | "high" | "xhigh" | "max" | (string & {});

/** Runner passthrough wire types (opaque `object` schemas in OpenAPI `Listing` / `Transcript`). */
export interface TodoItem {
  id?: string;
  content: string;
  status: "pending" | "in_progress" | "completed";
  activeForm?: string;
}

export interface LiveAgent {
  id: string;
  description?: string;
  tokens?: number;
  tools?: number;
  last?: string | null;
  running?: boolean;
  started?: Timestamp;
}

export interface SessionQuestion {
  question: string;
  header?: string | null;
  multiSelect?: boolean;
  options: { label: string; description?: string | null }[];
}

export interface SessionStep {
  seq: number;
  turn: string | null;
  at: Timestamp | null;
  kind: string;
  text?: string;
  by?: string;
  name?: string;
  summary?: string;
  doing?: string;
  input?: string;
  error?: boolean;
  outcome?: string;
  n?: number;
  parent?: string;
  id?: string;
  diff?: string;
  files?: Omit<ChatFile, "path">[];
  questions?: SessionQuestion[];
  ms?: number;
  lines?: number;
  todos?: TodoItem[];
}

export interface SessionHead {
  id: string;
  title: string;
  status: string;
  running?: boolean;
  cwd?: string | null;
  project?: string | null;
  account?: string | null;
  accountName?: string | null;
  branch?: string | null;
  worktree?: string | null;
  meta?: { direct?: boolean } | null;
  model?: string | null;
  effort?: string | null;
  created?: Timestamp;
  updated?: Timestamp;
  place?: string;
  tasks?: number[];
  doing?: string | null;
  since?: Timestamp | null;
  turn?: string | null;
  tokens?: number | null;
  agents?: LiveAgent[];
  queued?: number;
  threadRoom?: number | null;
}

export interface SessionTranscript {
  session: SessionHead;
  events: SessionStep[];
  earlier?: boolean;
}

/** One data payload of `/api/runner/sessions/{id}/live`. Workers (`w-`) send only `head` and `step`. */
export type SessionLiveEvent =
  | { type: "head"; session: SessionHead }
  | { type: "step"; step: SessionStep }
  | { type: "delta"; turn: string; text: string; start?: true }
  | { type: "think"; turn: string; text: string; start?: true; since?: Timestamp }
  | { type: "tokens"; turn: string; tokens: number };

export interface SessionSettings {
  model?: string;
  effort?: Effort | null;
  title?: string;
}

export interface FolderEntry {
  path: string;
  name: string;
  git: boolean;
}

export interface FolderRoots {
  machine: string;
  home: string;
  recent: (FolderEntry & { used: Timestamp })[];
  documents: string;
  projects: { name: string; path: string }[];
}

export interface FolderListing {
  machine: string;
  home: string;
  path: string;
  git: boolean;
  folders: FolderEntry[];
}

export interface Branches {
  repo: string;
  current: string;
  branches: string[];
}
