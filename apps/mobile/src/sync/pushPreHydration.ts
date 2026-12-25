import type { MirrorChatMsg } from "@/mirror";

export const PREHYDRATION_SCHEMA_VERSION = 1;
export const PREHYDRATION_RELATIVE_PATH = "prehydration/pending-messages.jsonl";
export const DEFAULT_APP_GROUP_ID = "group.ai.opensecond.mobile";
export const PREHYDRATION_MAX_FILE_BYTES = 512 * 1024;
export const PREHYDRATION_MAX_LINE_BYTES = 32 * 1024;
export const PREHYDRATION_MAX_RECORDS = 200;
export const PREHYDRATION_MAX_TEXT_CHARS = 16_384;
export const PREHYDRATION_MAX_ID_CHARS = 256;

export type PreHydrationSenderKind = "assistant" | "owner" | "event";

export interface PreHydrationMessageRecord {
  schemaVersion: number;
  serverId: string;
  roomId: number;
  messageId: number;
  text: string;
  createdAt: string;
  senderKind: PreHydrationSenderKind;
  authorAgentId?: string;
  authorName?: string;
  clientId?: string;
  roomName?: string;
  isGuestAuthored?: boolean;
}

export interface PreHydrationParseOptions {
  defaultServerId?: string;
  nowIso?: string;
  maxFileBytes?: number;
  maxLineBytes?: number;
  maxRecords?: number;
  maxTextChars?: number;
}

export interface PreHydrationParseResult {
  records: PreHydrationMessageRecord[];
  invalidCount: number;
  deduplicatedCount: number;
  droppedOversizedCount: number;
  droppedByCapCount: number;
}

export interface PreHydrationStorageAdapter {
  read(): Promise<string | null>;
  write?(contents: string): Promise<void>;
  clear(): Promise<void>;
}

export interface PreHydrationMirrorTarget {
  upsertMessages(serverId: string, roomId: number, messages: readonly MirrorChatMsg[]): void;
}

export interface IngestPreHydrationOptions extends PreHydrationParseOptions {
  serverId?: string;
}

export interface IngestPreHydrationResult {
  ingestedCount: number;
  roomsUpdated: number;
  updatedRoomIds: number[];
  invalidCount: number;
  deduplicatedCount: number;
  droppedOversizedCount: number;
  droppedByCapCount: number;
  remainingRecords: PreHydrationMessageRecord[];
}

export interface DrainPushPreHydrationOptions extends IngestPreHydrationOptions {
  storage: PreHydrationStorageAdapter;
  mirror: PreHydrationMirrorTarget;
  onError?: (error: unknown) => void;
}

export interface DrainPushPreHydrationResult extends IngestPreHydrationResult {
  cleared: boolean;
}

const ALLOWED_SENDER_KINDS = new Set<string>(["assistant", "owner", "event"]);

/** Computes UTF-8 byte length in pure JS without relying on Node `Buffer` or `TextEncoder`. */
export function utf8ByteLength(value: string): number {
  let bytes = 0;
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x7f) {
      bytes += 1;
    } else if (code <= 0x7ff) {
      bytes += 2;
    } else if (code >= 0xd800 && code <= 0xdbff && i + 1 < value.length) {
      const next = value.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i += 1;
      } else {
        bytes += 3;
      }
    } else {
      bytes += 3;
    }
  }
  return bytes;
}

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

function readPositiveSafeInt(value: unknown): number | null {
  if (typeof value === "number") {
    if (Number.isFinite(value) && Number.isInteger(value) && Number.isSafeInteger(value) && value > 0) {
      return value;
    }
    return null;
  }
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (!/^[1-9]\d*$/.test(trimmed)) return null;
    const parsed = Number(trimmed);
    return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : null;
  }
  return null;
}

function readBoundedId(value: unknown, maxChars = PREHYDRATION_MAX_ID_CHARS): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > maxChars || hasControlChar(trimmed)) {
    return null;
  }
  return trimmed;
}

function readIsoTimestamp(value: unknown, fallbackIso: string): string | null {
  if (value === undefined || value === null) return fallbackIso;
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > 64 || hasControlChar(trimmed)) return null;
  const parsed = Date.parse(trimmed);
  if (!Number.isFinite(parsed)) return null;
  return trimmed;
}

function readSenderKind(value: unknown): PreHydrationSenderKind | null {
  if (value === undefined || value === null) return "assistant";
  if (typeof value !== "string") return null;
  const normalized = value.trim().toLowerCase();
  if (!ALLOWED_SENDER_KINDS.has(normalized)) return null;
  return normalized as PreHydrationSenderKind;
}

function recordKey(record: Pick<PreHydrationMessageRecord, "serverId" | "roomId" | "messageId">): string {
  return `${record.serverId}\u0000${record.roomId}\u0000${record.messageId}`;
}

/**
 * Strictly validates and normalizes a single staged push pre-hydration object, dropping unknown
 * or secret-bearing fields. Returns `null` when required fields are missing or invalid.
 */
export function parsePreHydrationRecord(
  raw: unknown,
  options: Pick<PreHydrationParseOptions, "defaultServerId" | "nowIso" | "maxTextChars"> = {},
): PreHydrationMessageRecord | null {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) {
    return null;
  }
  const obj = raw as Record<string, unknown>;
  if (obj.schemaVersion !== undefined && obj.schemaVersion !== PREHYDRATION_SCHEMA_VERSION) {
    return null;
  }

  const serverId = readBoundedId(obj.serverId ?? options.defaultServerId);
  const roomId = readPositiveSafeInt(obj.roomId);
  const messageId = readPositiveSafeInt(obj.messageId);
  if (serverId === null || roomId === null || messageId === null) {
    return null;
  }

  if (typeof obj.text !== "string") {
    return null;
  }
  const maxTextChars = options.maxTextChars ?? PREHYDRATION_MAX_TEXT_CHARS;
  const text = obj.text.length <= maxTextChars ? obj.text : obj.text.slice(0, maxTextChars);

  const fallbackIso = options.nowIso ?? new Date().toISOString();
  const createdAt = readIsoTimestamp(obj.createdAt, fallbackIso);
  const senderKind = readSenderKind(obj.senderKind);
  if (createdAt === null || senderKind === null) {
    return null;
  }

  const record: PreHydrationMessageRecord = {
    schemaVersion: PREHYDRATION_SCHEMA_VERSION,
    serverId,
    roomId,
    messageId,
    text,
    createdAt,
    senderKind,
  };

  const authorAgentId = readBoundedId(obj.authorAgentId);
  if (authorAgentId !== null) record.authorAgentId = authorAgentId;
  const authorName = readBoundedId(obj.authorName);
  if (authorName !== null) record.authorName = authorName;
  const clientId = readBoundedId(obj.clientId);
  if (clientId !== null) record.clientId = clientId;
  const roomName = readBoundedId(obj.roomName);
  if (roomName !== null) record.roomName = roomName;
  if (obj.isGuestAuthored === true) {
    record.isGuestAuthored = true;
  }

  return record;
}

/**
 * Parses a bounded JSONL pre-hydration queue, ignoring corrupt lines, deduplicating by
 * `(serverId, roomId, messageId)` (last write wins), and retaining the newest unique records.
 */
export function parsePreHydrationJsonl(rawJsonl: string, options: PreHydrationParseOptions = {}): PreHydrationParseResult {
  const maxFileBytes = options.maxFileBytes ?? PREHYDRATION_MAX_FILE_BYTES;
  const maxLineBytes = options.maxLineBytes ?? PREHYDRATION_MAX_LINE_BYTES;
  const maxRecords = Math.max(0, options.maxRecords ?? PREHYDRATION_MAX_RECORDS);

  const deduped = new Map<string, PreHydrationMessageRecord>();
  let invalidCount = 0;
  let deduplicatedCount = 0;
  let droppedOversizedCount = 0;

  let lines = rawJsonl.split(/\r?\n/);
  // Enforce the file byte budget by keeping the newest complete lines.
  if (utf8ByteLength(rawJsonl) > maxFileBytes) {
    const kept: string[] = [];
    let bytes = 0;
    for (let i = lines.length - 1; i >= 0; i -= 1) {
      const line = lines[i] ?? "";
      if (line.trim().length === 0) continue;
      const lineBytes = utf8ByteLength(line) + 1;
      if (bytes + lineBytes > maxFileBytes) {
        droppedOversizedCount += 1;
        continue;
      }
      kept.push(line);
      bytes += lineBytes;
    }
    lines = kept.reverse();
  }

  for (const line of lines) {
    const trimmed = line.trim();
    if (trimmed.length === 0) continue;
    if (utf8ByteLength(trimmed) > maxLineBytes) {
      droppedOversizedCount += 1;
      continue;
    }
    let decoded: unknown;
    try {
      decoded = JSON.parse(trimmed);
    } catch {
      invalidCount += 1;
      continue;
    }
    const record = parsePreHydrationRecord(decoded, options);
    if (record === null) {
      invalidCount += 1;
      continue;
    }
    const key = recordKey(record);
    if (deduped.has(key)) {
      deduplicatedCount += 1;
      deduped.delete(key);
    }
    deduped.set(key, record);
  }

  const allUnique = Array.from(deduped.values());
  let droppedByCapCount = 0;
  let records = allUnique;
  if (allUnique.length > maxRecords) {
    droppedByCapCount = allUnique.length - maxRecords;
    records = allUnique.slice(allUnique.length - maxRecords);
  }

  return {
    records,
    invalidCount,
    deduplicatedCount,
    droppedOversizedCount,
    droppedByCapCount,
  };
}

/** Serializes normalized pre-hydration records back to JSONL (trailing newline when non-empty). */
export function serializePreHydrationJsonl(records: readonly PreHydrationMessageRecord[]): string {
  if (records.length === 0) return "";
  return `${records.map((record) => JSON.stringify(record)).join("\n")}\n`;
}

/** Converts a validated pre-hydration record into the mirror's canonical `MirrorChatMsg` shape. */
export function toMirrorChatMsg(record: PreHydrationMessageRecord): MirrorChatMsg {
  const isOwner = record.senderKind === "owner";
  const isEvent = record.senderKind === "event";
  return {
    id: record.messageId,
    text: record.text,
    at: record.createdAt,
    time: "",
    mine: isOwner,
    senderKind: record.senderKind,
    ...(isEvent ? { event: true } : {}),
    ...(record.authorAgentId !== undefined ? { authorAgentId: record.authorAgentId } : {}),
    ...(record.authorName !== undefined ? { authorName: record.authorName } : {}),
    ...(record.clientId !== undefined ? { clientId: record.clientId } : {}),
    ...(record.isGuestAuthored ? { isGuestAuthored: true } : {}),
  };
}

/**
 * Synchronously parses and ingests staged JSONL push records into `mirror.upsertMessages(...)`
 * grouped by `(serverId, roomId)` and sorted by ascending `messageId` for frame-0 rendering.
 */
export function ingestPreHydrationJsonlSync(
  rawJsonl: string,
  mirror: PreHydrationMirrorTarget,
  options: IngestPreHydrationOptions = {},
): IngestPreHydrationResult {
  const parsed = parsePreHydrationJsonl(rawJsonl, options);
  const toIngest: PreHydrationMessageRecord[] = [];
  const remainingRecords: PreHydrationMessageRecord[] = [];

  for (const record of parsed.records) {
    if (options.serverId !== undefined && record.serverId !== options.serverId) {
      remainingRecords.push(record);
    } else {
      toIngest.push(record);
    }
  }

  const grouped = new Map<string, { serverId: string; roomId: number; records: PreHydrationMessageRecord[] }>();
  for (const record of toIngest) {
    const key = `${record.serverId}\u0000${record.roomId}`;
    let bucket = grouped.get(key);
    if (!bucket) {
      bucket = { serverId: record.serverId, roomId: record.roomId, records: [] };
      grouped.set(key, bucket);
    }
    bucket.records.push(record);
  }

  let ingestedCount = 0;
  const updatedRoomIds: number[] = [];
  for (const bucket of grouped.values()) {
    bucket.records.sort((a, b) => a.messageId - b.messageId);
    const messages = bucket.records.map(toMirrorChatMsg);
    mirror.upsertMessages(bucket.serverId, bucket.roomId, messages);
    ingestedCount += messages.length;
    if (!updatedRoomIds.includes(bucket.roomId)) {
      updatedRoomIds.push(bucket.roomId);
    }
  }
  updatedRoomIds.sort((a, b) => a - b);

  return {
    ingestedCount,
    roomsUpdated: grouped.size,
    updatedRoomIds,
    invalidCount: parsed.invalidCount,
    deduplicatedCount: parsed.deduplicatedCount,
    droppedOversizedCount: parsed.droppedOversizedCount,
    droppedByCapCount: parsed.droppedByCapCount,
    remainingRecords,
  };
}

/**
 * Reads staged pre-hydration JSONL from `storage`, ingests matching records synchronously into
 * `mirror.upsertMessages(...)`, and safely clears or rewrites the queue only after upsert succeeds.
 */
export async function drainPushPreHydration(options: DrainPushPreHydrationOptions): Promise<DrainPushPreHydrationResult> {
  const empty: DrainPushPreHydrationResult = {
    ingestedCount: 0,
    roomsUpdated: 0,
    updatedRoomIds: [],
    invalidCount: 0,
    deduplicatedCount: 0,
    droppedOversizedCount: 0,
    droppedByCapCount: 0,
    remainingRecords: [],
    cleared: false,
  };

  let raw: string | null;
  try {
    raw = await options.storage.read();
  } catch (error) {
    options.onError?.(error);
    return empty;
  }

  if (raw === null || raw.trim().length === 0) {
    return empty;
  }

  // Propagate mirror upsert failures before touching storage so staged messages are never lost.
  const ingested = ingestPreHydrationJsonlSync(raw, options.mirror, options);

  let cleared = false;
  try {
    if (ingested.remainingRecords.length > 0) {
      if (options.storage.write) {
        await options.storage.write(serializePreHydrationJsonl(ingested.remainingRecords));
        cleared = true;
      }
    } else {
      await options.storage.clear();
      cleared = true;
    }
  } catch (error) {
    options.onError?.(error);
  }

  return {
    ...ingested,
    cleared,
  };
}
