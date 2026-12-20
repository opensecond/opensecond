/** Sealed workspace export, atomic restore, primary handover, and streaming migration DTOs (`/api/workspace/*`). */

export interface TransferCodeRequest {
  ttlSeconds?: number;
  includeMachineKey?: boolean;
  sourceUrl?: string;
}

export interface TransferCodeResponse {
  code: string;
  expiresAt: string;
  sourceUrl: string;
  sourceMachineId?: string | null;
  fingerprint: string;
  includeMachineKey: boolean;
}

export interface WorkspaceExportRequest {
  redeemToken?: string;
  code?: string;
  transferKey?: string;
  includeMachineKey?: boolean;
}

export interface WorkspaceExportResult {
  blob: Blob;
  fingerprint: string | null;
}

export interface WorkspaceManifestEntry {
  path: string;
  size: number;
  sha256: string;
}

export interface WorkspaceManifest {
  formatVersion: number;
  createdAt: string;
  sourceMachineId?: string | null;
  includesMachineKey: boolean;
  entries: WorkspaceManifestEntry[];
  totalBytes: number;
  sha256: string;
}

export interface WorkspaceRestoreResponse {
  restored: boolean;
  manifest: WorkspaceManifest;
  machineKeyRestored: boolean;
  restartRequired: boolean;
}

export type HandoverAction = "sign" | "demote";

export interface WorkspaceHandoverRequest {
  action?: HandoverAction;
  token: string;
  targetPublicKey: string;
  relayDomain?: string | null;
  time: number;
}

export interface WorkspaceHandoverResponse {
  oldMachineId: string;
  oldPublicKey: string;
  newMachineId: string;
  newPublicKey: string;
  time: number;
  oldSignature: string;
  demoted?: boolean;
}

export type MigrationPhase =
  | "preparing"
  | "exporting"
  | "transferring"
  | "verifying"
  | "restoring"
  | "promoting"
  | "demoting_source"
  | "completed"
  | "failed"
  | "rolled_back";

export interface StartMigrationRequest {
  code: string;
  sourceUrl: string;
  promotePrimary: boolean;
  restoreMachineKey?: boolean;
  directoryUrl?: string;
  relayDomain?: string;
  accountToken?: string;
}

export interface WorkspaceMigrationJob {
  id: string;
  phase: MigrationPhase;
  bytesTransferred: number;
  totalBytes?: number | null;
  message: string;
  sourceUrl: string;
  sourceMachineId?: string | null;
  targetMachineId?: string | null;
  promotePrimary: boolean;
  startedAt: string;
  updatedAt: string;
  finishedAt?: string | null;
  error?: string | null;
  manifest?: WorkspaceManifest | null;
}

export interface WorkspaceMigrationEvent {
  id: string;
  seq: number;
  phase: MigrationPhase;
  bytesTransferred: number;
  totalBytes?: number | null;
  message: string;
  timestamp: string;
  error?: string | null;
}

export function isTerminalMigrationPhase(phase: MigrationPhase): boolean {
  return phase === "completed" || phase === "failed" || phase === "rolled_back";
}
