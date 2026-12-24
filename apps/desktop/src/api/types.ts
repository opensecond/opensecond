export * from "@opensecond/api-types";
export * from "./w13Info.ts";

/** Desktop-only response wrapper carrying a browser Blob. */
export interface WorkspaceExportResult {
  blob: Blob;
  fingerprint: string | null;
}

/** Account directory machine record used by Desktop account/relay views. */
export interface LinkedMachine {
  id: string;
  publicKey: string;
  name: string;
  relayUrl: string;
  connected: boolean;
  lastSeen: number | null;
  linkedAt: number;
  role?: string;
  homeMachineId?: string | null;
  gatewayUrl?: string | null;
  region?: string | null;
}

/** Desktop usage context passed to account quota helpers. */
export type AssistantUsageContext = {
  assistantAccount?: import("@opensecond/api-types").AssistantAccount;
  usage?: import("@opensecond/api-types").UsageRow[];
};
