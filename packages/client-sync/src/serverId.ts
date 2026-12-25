import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, utf8ToBytes } from "@noble/hashes/utils.js";

/** Default storage-slot prefixes matching client server address slots. */
export const DEFAULT_SLOT_PREFIXES = {
  server: "opensecond.",
  fallback: "opensecond.fallback.",
} as const;

export type MirrorSlot = keyof typeof DEFAULT_SLOT_PREFIXES;

export interface DeriveServerIdInput {
  machineId?: string | null;
  serverUrl?: string | null;
  slot?: MirrorSlot | null;
  /** Optional host/URL normalizer supplied by the platform shell. */
  normalizeUrl?: (url: string) => string | null;
  /** Optional slot prefix overrides supplied by the platform shell. */
  slotPrefixes?: Readonly<Record<MirrorSlot, string>>;
}

function defaultNormalizeUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed === "") return null;
  const match = /^(https?):\/\/([a-z0-9.-]+|\[[0-9a-f:]+\])(:\d{1,5})?(\/[^?#\s]*)?$/i.exec(trimmed);
  if (!match) return null;
  const scheme = match[1]!.toLowerCase();
  const host = match[2]!.toLowerCase();
  const port = match[3] ?? "";
  const path = (match[4] ?? "").replace(/\/+$/, "");
  return `${scheme}://${host}${port}${path}`;
}

/**
 * Derives the canonical SQLite tenant partition key (`server_id`).
 * Uses the pinned machine identity when available, otherwise falls back to the normalized server URL
 * prefixed with its storage slot (`opensecond.` or `opensecond.fallback.`).
 */
export function deriveServerId(input: DeriveServerIdInput): string | null {
  const machineId = input.machineId?.trim();
  if (machineId) {
    return `machine:${machineId}`;
  }
  const normalize = input.normalizeUrl ?? defaultNormalizeUrl;
  const normalizedUrl = input.serverUrl ? normalize(input.serverUrl) : null;
  if (normalizedUrl) {
    const prefixes = input.slotPrefixes ?? DEFAULT_SLOT_PREFIXES;
    const prefix = prefixes[input.slot ?? "server"];
    return `${prefix}${normalizedUrl}`;
  }
  return null;
}

/** Fail-closed guard ensuring every mirror operation is scoped to a non-empty `server_id`. */
export function assertServerId(serverId: string): string {
  const trimmed = serverId.trim();
  if (trimmed.length === 0) {
    throw new Error("Mirror storage requires a non-empty server_id");
  }
  return trimmed;
}

/** Deterministic 32-hex SHA-256 prefix safe for `<cache>/media/<server_id_hash>/` directory names. */
export function serverIdHash(serverId: string): string {
  const scoped = assertServerId(serverId);
  return bytesToHex(sha256(utf8ToBytes(scoped))).slice(0, 32);
}

/** Deterministic 32-hex SHA-256 prefix for cache filenames derived from arbitrary media keys. */
export function mediaKeyHash(mediaKey: string): string {
  return bytesToHex(sha256(utf8ToBytes(mediaKey))).slice(0, 32);
}

/** Sensitive credential fields that must remain exclusively in secure OS storage, never in SQLite. */
export const FORBIDDEN_SECRET_KEYS = new Set<string>([
  "access",
  "accesstoken",
  "access_token",
  "authorization",
  "bearer",
  "bearertoken",
  "bearer_token",
  "deviceprivatekey",
  "device_private_key",
  "litetoken",
  "lite_token",
  "privatekey",
  "private_key",
  "refresh",
  "refreshtoken",
  "refresh_token",
  "x-opensecond-lite-token",
]);

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) && Object.getPrototypeOf(value) === Object.prototype;
}

/** Recursively removes any forbidden credential properties before JSON serialization into SQLite. */
export function stripForbiddenSecrets<T>(value: T): T {
  if (Array.isArray(value)) {
    return value.map((item): unknown => stripForbiddenSecrets(item)) as unknown as T;
  }
  if (!isPlainObject(value)) {
    return value;
  }
  const out: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value)) {
    if (FORBIDDEN_SECRET_KEYS.has(key.toLowerCase())) continue;
    out[key] = stripForbiddenSecrets(entry);
  }
  return out as T;
}

/** Serializes JSON for SQLite after stripping any forbidden secret keys. */
export function safeMirrorJson(value: unknown): string {
  return JSON.stringify(stripForbiddenSecrets(value));
}
